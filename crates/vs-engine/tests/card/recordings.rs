//! The way of the program and of a camera into files, as `vswitcher-media` makes them.

use std::path::Path;
use std::process::Command as Program;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use tokio::net::TcpListener;
use vs_api::{CameraRecordingArgs, Command, Outcome, RecordingArgs, Signal, SourceId, State};
use vs_engine::{Engine, Sharing};
use vs_gpu::Choice;
use vs_grid::Ticks;
use vs_media::{Deaf, GraphicsCard, Media, Setup, Tape};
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
    let media = Media::start(setup, card, Arc::new(Tape::default()), Deaf).unwrap();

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

    let program = state.recording.file.unwrap();
    let camera = state.camera_recordings[&source()].file.clone().unwrap();
    for name in [program, camera] {
        let pictures = seen(&folder.path().join(&name));
        assert!(pictures.len() > 60, "{name}: {} pictures", pictures.len());
        for (n, two) in pictures.windows(2).enumerate() {
            let [(before, _), (after, colour)] = two else {
                unreachable!()
            };
            // The next slot is brighter by 4, and after 50 of them it begins anew.
            let step = (i16::from(*after) - i16::from(*before)).rem_euclid(200);
            assert!(
                (2..=6).contains(&step),
                "{name}: {before} and {after} at {n}"
            );
            assert!(colour.abs_diff(COLOUR) <= 3, "{name}: the colour {colour}");
        }
    }
}
