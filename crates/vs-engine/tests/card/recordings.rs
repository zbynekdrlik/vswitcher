//! The way of the program and of a camera into files, and of pictures to NDI, as `vswitcher-media` makes them.

use std::fs;
use std::num::NonZeroU32;
use std::path::Path;
use std::process::Command as Program;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use burn_geom::code::Payload;
use burn_geom::code_read::decode_qr_luma_all;
use image::GrayImage;
use ndi_output::{Sender, SentPicture, SentSound, SoundSender};
use rig_core::slots::Ticks;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::runtime::Runtime;
use vs_api::{
    CameraRecordingArgs, Command, MeasurementCodeArgs, NdiArgs, Outcome, RecordingArgs, Signal,
    SourceId, State, Switch,
};
use vs_engine::{Config, Engine, RUN, Sharing};
use vs_gpu::{Choice, Size};
use vs_media::{Air, CardFeeds, Deaf, GraphicsCard, Media, Setup};
use vs_server::About;

use crate::common::*;

const LONG: Duration = Duration::from_secs(20);
/// Both colours of the camera.
const COLOUR: u8 = 90;

/// All pictures of a file, one after another.
fn decoded(file: &Path, form: &str) -> Vec<u8> {
    let made = Program::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(file)
        .args("-map 0:v -fps_mode passthrough -f rawvideo -pix_fmt".split(' '))
        .args([form, "-"])
        .output()
        .expect("ffmpeg is needed");
    let errors = String::from_utf8_lossy(&made.stderr);
    assert!(made.status.success() && errors.is_empty(), "{errors}");
    made.stdout
}

/// The pictures of a file: the brightness and a colour, in the middle of each.
fn seen(file: &Path) -> Vec<(u8, u8)> {
    let bytes = decoded(file, "yuv444p");
    let plane = (WIDTH * HEIGHT) as usize;
    let middle = (HEIGHT / 2 * WIDTH + WIDTH / 2) as usize;
    let pictures = bytes.chunks_exact(3 * plane);
    let colours = pictures.map(|picture| (picture[middle], picture[plane + middle]));
    colours.collect()
}

/// The next slot is brighter by 4, and after 50 of them it begins anew.
fn is_next(before: u8, after: u8) -> bool {
    let step = (i16::from(after) - i16::from(before)).rem_euclid(200);
    (2..=6).contains(&step)
}

/// Takes the place of NDI, which is not on every computer.
#[derive(Clone, Default)]
struct Network(Arc<Mutex<Vec<Sent>>>);

/// A picture that went out: under which name, its size, and U, Y, V and Y in the middle.
type Sent = (String, (u32, u32), i64, [u8; 4]);

impl ndi_output::Network for Network {
    fn sender(&self, name: &str, _: NonZeroU32) -> anyhow::Result<Box<dyn Sender>> {
        Ok(Box::new(Sends(self.clone(), name.into())))
    }
}

struct Sends(Network, String);

impl Sender for Sends {
    fn follow_network(&mut self) -> anyhow::Result<()> {
        Ok(())
    }

    fn receivers(&self) -> u32 {
        1
    }

    fn port(&self) -> Option<u16> {
        None
    }

    fn picture(&mut self, picture: &SentPicture) -> anyhow::Result<()> {
        let (width, height) = (picture.width as usize, picture.height as usize);
        let middle = (height / 2 * width + width / 2) / 2;
        let (pixels, _) = picture.pixels.as_chunks::<4>();
        assert_eq!(pixels.len(), width * height / 2);
        let size = (picture.width, picture.height);
        let sent = (
            self.1.clone(),
            size,
            picture.timecode_100ns * 100,
            pixels[middle],
        );
        self.0.0.lock().unwrap().push(sent);
        Ok(())
    }

    fn voice(&mut self) -> Box<dyn SoundSender> {
        Box::new(Mute)
    }
}

struct Mute;

impl SoundSender for Mute {
    fn sound(&mut self, _: &SentSound) -> anyhow::Result<()> {
        Ok(())
    }
}

impl Network {
    fn check(&self) {
        let sent = self.0.lock().unwrap();
        let of = |name: &str| -> Vec<_> { sent.iter().filter(|it| it.0 == name).collect() };
        let program = of("2ME PGM");
        // It is only as late as the driver lets it be, and one or another may be left out.
        let next = program
            .windows(2)
            .filter(|two| two[1].2 - two[0].2 < 40_000_000 && is_next(two[0].3[1], two[1].3[1]));
        let (all, next) = (program.len(), next.count());
        assert!(next > 60 && next * 10 > all * 9, "{next} of {all}");
        for (_, size, _, [u, one, v, other]) in &program {
            assert_eq!((*size, one), ((WIDTH, HEIGHT), other));
            let is_colour = |it: &u8| it.abs_diff(COLOUR) <= 3;
            assert!(is_colour(u) && is_colour(v), "{u} {v}");
        }
        let views = of("MULTIVIEW");
        assert!(views.len() > 60, "{} views", views.len());
        assert!(views.iter().all(|it| it.1 == (2560, 1440)));
    }
}

/// The engine, the server and the recorder, as they run on a strih.
struct Rig {
    runtime: Runtime,
    network: Network,
    folder: TempDir,
    // The recorder ends before the engine. The driver does not like a program that ends while it draws.
    media: Media,
    engine: Engine,
    _share: TempDir,
}

impl Rig {
    fn start(mut config: Config) -> Self {
        let share = tempfile::tempdir().unwrap();
        config.sharing = Some(Sharing::under(share.path()));
        let engine = Engine::start(config).unwrap();

        let runtime = Runtime::new().unwrap();
        let about = About::new("0.0.0", "test");
        let inside = runtime.enter();
        let router = vs_server::router(about, engine.link.clone());
        drop(inside);
        let listener = runtime.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
        let address = listener.local_addr().unwrap();
        runtime.spawn(async move { axum::serve(listener, router).await });

        let folder = tempfile::tempdir().unwrap();
        let setup = Setup {
            vswitcher: address.to_string(),
            folder: folder.path().into(),
            program_hours: 0,
            keep_free_gb: 0,
            rate: 30.try_into().unwrap(),
            memory: None,
            sound: None,
        };
        let card = Arc::new(GraphicsCard::new(None, share.path().into()));
        let network = Network::default();
        let air = Air {
            feeds: Arc::new(CardFeeds::new(None, share.path().into())),
            network: Arc::new(network.clone()),
        };
        let media = Media::start(setup, card, air, Arc::default(), Deaf).unwrap();
        let rig = Self {
            runtime,
            network,
            folder,
            media,
            engine,
            _share: share,
        };
        rig.wait("the recorder", &|state| state.recorder.disk.is_some());
        rig
    }

    fn wait(&self, what: &str, is_so: &dyn Fn(&State) -> bool) -> State {
        let start = Instant::now();
        loop {
            let state = self.runtime.block_on(self.engine.link.watch());
            let state = state.unwrap().state;
            if is_so(&state) {
                return state;
            }
            assert!(start.elapsed() < LONG, "{what} does not come: {state:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn ask(&self, command: Command) {
        let outcome = self.runtime.block_on(self.engine.link.command(command));
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    }

    /// Ends the recordings and gives the folder with them.
    fn stop(self) -> (Network, TempDir) {
        self.media.stop();
        drop(self.engine);
        (self.network, self.folder)
    }
}

#[test]
fn every_picture_of_the_program_and_of_a_camera_gets_into_the_file() {
    let (camera, target) = (free_port(), free_port());
    let rig = Rig::start(config(&[camera], target, Choice::Best));
    let ends = Arc::new(AtomicBool::new(false));
    let sending = thread::spawn({
        let ends = Arc::clone(&ends);
        move || {
            let sender = sender(camera, 1);
            let mut ticks = Ticks::new(grid());
            while !ends.load(Ordering::Relaxed) {
                send(&sender, ticks.wait().slot, COLOUR);
            }
        }
    });
    let source = || SourceId::from("cam1");
    rig.wait("the camera", &|state| {
        let mut sources = state.sources.iter();
        sources.any(|it| it.id == source() && it.signal == Signal::Ok)
    });
    // Its first picture is in the program only after the delay.
    thread::sleep(Duration::from_secs(1));
    rig.ask(Command::Recording(RecordingArgs { active: true }));
    for output in ["program", "multiview"] {
        rig.ask(Command::Ndi(NdiArgs {
            output: output.into(),
            on: Switch::Set(true),
        }));
    }
    rig.ask(Command::CameraRecording(CameraRecordingArgs {
        source: source(),
        active: true,
    }));
    let state = rig.wait("the files", &|state| {
        let camera = state.camera_recordings.get(&source());
        state.recording.file.is_some() && camera.is_some_and(|it| it.file.is_some())
    });
    thread::sleep(Duration::from_secs(3));
    let (network, folder) = rig.stop();
    ends.store(true, Ordering::Relaxed);
    sending.join().unwrap();

    network.check();

    let program = state.recording.file.unwrap();
    let camera = state.camera_recordings[&source()].file.clone().unwrap();
    for name in [program, camera] {
        let pictures = seen(&folder.path().join(&name));
        assert!(pictures.len() > 60, "{name}: {} pictures", pictures.len());
        for (n, two) in pictures.windows(2).enumerate() {
            let [(before, _), (after, colour)] = two else {
                unreachable!()
            };
            assert!(
                is_next(*before, *after),
                "{name}: {before} and {after} at {n}"
            );
            assert!(colour.abs_diff(COLOUR) <= 3, "{name}: the colour {colour}");
        }
    }
}

/// As the release test reads it. Every picture has a code of its own.
#[test]
fn the_measurement_code_is_read_from_the_recording() {
    let mut config = config(&[], free_port(), Choice::Best);
    let (width, height) = (1920, 1080);
    config.size = Size { width, height };
    let rig = Rig::start(config);
    rig.ask(Command::MeasurementCode(MeasurementCodeArgs {
        active: true,
    }));
    rig.ask(Command::Recording(RecordingArgs { active: true }));
    let state = rig.wait("the file", &|state| state.recording.file.is_some());
    thread::sleep(Duration::from_secs(1));
    let (_, folder) = rig.stop();
    let file = folder.path().join(state.recording.file.unwrap());
    let bytes = decoded(&file, "gray");
    let codes: Vec<Payload> = bytes
        .chunks_exact((width * height) as usize)
        .map(|luma| {
            // The lower left corner is enough, and much quicker.
            let lines = luma.chunks_exact(width as usize).skip(720);
            let corner: Vec<u8> = lines.flat_map(|line| &line[..360]).copied().collect();
            let luma = GrayImage::from_raw(360, 360, corner);
            let read = decode_qr_luma_all(luma.unwrap());
            assert_eq!(read.len(), 1, "{read:?}");
            read[0]
        })
        .collect();
    assert!(codes.len() > 20, "{} pictures", codes.len());
    for (n, two) in codes.windows(2).enumerate() {
        assert_eq!(two[0].run_id, RUN);
        assert_eq!(two[1].frame_id, two[0].frame_id + 1, "at {n}");
        let slot = two[1].gen_ts_ns - two[0].gen_ts_ns;
        assert!((33_333_300..=33_333_400).contains(&slot), "{slot} ns");
    }
}

/// A recorder runs for weeks, and a process may have 1024 files open.
#[test]
fn a_recording_leaves_no_file_of_the_card_open() {
    let rig = Rig::start(config(&[], free_port(), Choice::Best));
    let open = || {
        let files = fs::read_dir("/proc/self/fd").unwrap().flatten();
        let names = files.filter_map(|file| fs::read_link(file.path()).ok());
        let of_card = |name: &Path| name.to_string_lossy().starts_with("/dev/nvidia");
        names.filter(|name| of_card(name)).count()
    };
    let after = [(); 5].map(|()| {
        rig.ask(Command::Recording(RecordingArgs { active: true }));
        rig.wait("the file", &|state| state.recording.file.is_some());
        rig.ask(Command::Recording(RecordingArgs { active: false }));
        rig.wait("its end", &|state| state.recording.file.is_none());
        // Its threads end a little later.
        thread::sleep(Duration::from_secs(1));
        open()
    });
    rig.stop();
    // The first one also opens what stays, and now and then the driver has one more for a moment.
    assert!(after[0] > 0, "it is no card of NVIDIA");
    assert!(after[4] <= after[1] + 1, "{after:?}");
}
