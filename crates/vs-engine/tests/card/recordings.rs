//! The way of the program and of a camera into files, and of pictures to NDI, as `vswitcher-media` makes them.

use std::num::NonZeroU32;
use std::path::Path;
use std::process::Command as Program;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use tokio::net::TcpListener;
use vs_api::{
    CameraRecordingArgs, Command, NdiArgs, Outcome, RecordingArgs, Signal, SourceId, State, Switch,
};
use vs_engine::{Engine, Sharing};
use vs_gpu::Choice;
use vs_grid::Ticks;
use vs_media::{Air, CardFeeds, Deaf, GraphicsCard, Media, NdiSender, Packed, Setup, SoundSender};
use vs_server::Identity;

use crate::common::*;

const LONG: Duration = Duration::from_secs(20);
/// Both colours of the camera.
const COLOUR: u8 = 90;

/// The pictures of a file: the brightness and a colour, in the middle of each.
fn seen(file: &Path) -> Vec<(u8, u8)> {
    let made = Program::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(file)
        .args("-map 0:v -fps_mode passthrough -pix_fmt yuv444p -f rawvideo -".split(' '))
        .output()
        .expect("ffmpeg is needed");
    let errors = String::from_utf8_lossy(&made.stderr);
    assert!(made.status.success() && errors.is_empty(), "{errors}");
    let plane = (WIDTH * HEIGHT) as usize;
    let middle = (HEIGHT / 2 * WIDTH + WIDTH / 2) as usize;
    let pictures = made.stdout.chunks_exact(3 * plane);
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

impl vs_media::Network for Network {
    fn sender(&self, name: &str, _: NonZeroU32) -> anyhow::Result<Box<dyn NdiSender>> {
        Ok(Box::new(Sends(self.clone(), name.into())))
    }
}

struct Sends(Network, String);

impl NdiSender for Sends {
    fn receivers(&mut self) -> anyhow::Result<u32> {
        Ok(1)
    }

    fn picture(&mut self, picture: &Packed) -> anyhow::Result<()> {
        let (width, height) = (picture.width as usize, picture.height as usize);
        let middle = (height / 2 * width + width / 2) / 2;
        let (pixels, _) = picture.pixels.as_chunks::<4>();
        assert_eq!(pixels.len(), width * height / 2);
        let size = (picture.width, picture.height);
        let sent = (self.1.clone(), size, picture.grid_ns, pixels[middle]);
        self.0.0.lock().unwrap().push(sent);
        Ok(())
    }

    fn voice(&self) -> Box<dyn SoundSender> {
        Box::new(Mute)
    }
}

struct Mute;

impl SoundSender for Mute {
    fn sound(&mut self, _: i64, _: &[f32]) -> anyhow::Result<()> {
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

#[test]
fn every_picture_of_the_program_and_of_a_camera_gets_into_the_file() {
    let share = tempfile::tempdir().unwrap();
    let (camera, target) = (free_port(), free_port());
    let mut config = config(&[camera], target, Choice::Best);
    config.sharing = Some(Sharing::under(share.path()));
    let engine = Engine::start(config).unwrap();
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

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let identity = Identity {
        version: "0.0.0".into(),
        box_name: "test".into(),
    };
    let router = vs_server::router(identity, engine.link.clone());
    let listener = runtime.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let address = listener.local_addr().unwrap();
    runtime.spawn(async move { axum::serve(listener, router).await });

    let folder = tempfile::tempdir().unwrap();
    let setup = Setup {
        vswitcher: address.to_string(),
        folder: folder.path().into(),
        rate: 30.try_into().unwrap(),
    };
    let card = Arc::new(GraphicsCard::new(None, share.path().into()));
    let network = Network::default();
    let air = Air {
        feeds: Arc::new(CardFeeds::new(None, share.path().into())),
        network: Arc::new(network.clone()),
    };
    let media = Media::start(setup, card, air, Arc::default(), Deaf).unwrap();

    let wait = |what: &str, is_so: &dyn Fn(&State) -> bool| {
        let start = Instant::now();
        loop {
            let state = runtime.block_on(engine.link.watch()).unwrap().state;
            if is_so(&state) {
                return state;
            }
            assert!(start.elapsed() < LONG, "{what} does not come: {state:?}");
            thread::sleep(Duration::from_millis(20));
        }
    };
    let ask = |command| {
        let outcome = runtime.block_on(engine.link.command(command));
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    };
    let source = || SourceId::from("cam1");
    wait("the recorder", &|state| state.recorder.disk.is_some());
    wait("the camera", &|state| {
        let mut sources = state.sources.iter();
        sources.any(|it| it.id == source() && it.signal == Signal::Ok)
    });
    // Its first picture is in the program only after the delay.
    thread::sleep(Duration::from_secs(1));
    ask(Command::Recording(RecordingArgs { active: true }));
    for output in ["program", "multiview"] {
        ask(Command::Ndi(NdiArgs {
            output: output.into(),
            on: Switch::Set(true),
        }));
    }
    ask(Command::CameraRecording(CameraRecordingArgs {
        source: source(),
        active: true,
    }));
    let state = wait("the files", &|state| {
        let camera = state.camera_recordings.get(&source());
        state.recording.file.is_some() && camera.is_some_and(|it| it.file.is_some())
    });
    thread::sleep(Duration::from_secs(3));
    media.stop();
    // The driver does not like a program that ends while it draws.
    ends.store(true, Ordering::Relaxed);
    sending.join().unwrap();
    drop(engine);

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
