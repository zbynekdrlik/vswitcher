//! The whole way: cameras send real JPEG XS, the engine mixes, and the program is received again.

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};
use vs_api::{AlertCode, Command, Outcome, Signal, State, TakeArgs, TransitionKind};
use vs_engine::{Config, Engine, Slot, Ticks};
use vs_gpu::{Choice, Size};

use common::*;

const DELAY: u64 = 3;
/// The colours of the two cameras.
const FIRST: u8 = 100;
const SECOND: u8 = 160;
const LONG: Duration = Duration::from_secs(20);

/// Two cameras that send a picture in every slot until this is dropped.
struct Cameras {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Cameras {
    fn start(ports: [SocketAddr; 2]) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let senders = [sender(ports[0], 1), sender(ports[1], 2)];
            let mut ticks = Ticks::new(grid());
            while !stopped.load(Ordering::Relaxed) {
                let slot = ticks.wait().slot;
                send(&senders[0], slot, FIRST);
                send(&senders[1], slot, SECOND);
            }
        });
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Cameras {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap();
    }
}

/// The box that takes the program.
struct Viewer(JxsReceiver);

/// A program picture: its stamp, how much older than wanted it is (None for black), and its colour.
#[derive(Debug)]
struct Seen {
    slot: Slot,
    age: Option<u64>,
    colour: u8,
}

impl Viewer {
    fn next(&mut self) -> Seen {
        let frame = self.0.poll(LONG).unwrap().expect("no program");
        let slot = grid().slot_of_stamp(frame.timecode_100ns);
        Seen {
            slot,
            age: age(frame.planes.y()[0], slot.back(DELAY)),
            colour: frame.planes.u()[0],
        }
    }

    /// Looks until a picture is as wanted.
    fn until(&mut self, what: &str, wanted: impl Fn(&Seen) -> bool) -> Seen {
        let end = Instant::now() + LONG;
        loop {
            let seen = self.next();
            if wanted(&seen) {
                return seen;
            }
            assert!(Instant::now() < end, "never {what}, the last was {seen:?}");
        }
    }
}

fn near(got: u8, wanted: u8) -> bool {
    got.abs_diff(wanted) <= 2
}

fn start(patience: Duration, card: Choice) -> (Engine, Cameras, Viewer) {
    let ports = [free_port(), free_port()];
    let target = free_port();
    let viewer = Viewer(JxsReceiver::bind(ReceiverConfig::new(target)).unwrap());
    let camera = |n: usize| (format!("cam{}", n + 1).as_str().into(), ports[n]);
    let engine = Engine::start(Config {
        setup: vs_desk::strih("test", "0.0.0"),
        cameras: [camera(0), camera(1)]
            .map(|(id, port)| (id, ReceiverConfig::new(port)))
            .into(),
        size: Size {
            width: WIDTH,
            height: HEIGHT,
        },
        card,
        patience,
        delay: DELAY,
        program: link(target, 100),
        store: None,
    })
    .unwrap();
    (engine, Cameras::start(ports), viewer)
}

fn block_on<T>(future: impl Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(future)
}

fn state(engine: &Engine) -> State {
    block_on(engine.link.watch()).unwrap().state
}

fn take(engine: &Engine, kind: TransitionKind, duration_ms: Option<u32>) {
    let command = Command::Take(TakeArgs { kind, duration_ms });
    let outcome = block_on(engine.link.command(command));
    assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
}

#[test]
fn the_program_is_what_all_cameras_captured_in_one_slot() {
    let (engine, _cameras, mut viewer) = start(LONG, Choice::Software);
    viewer.until("the first camera in time", |s| {
        s.age == Some(0) && near(s.colour, FIRST)
    });

    take(&engine, TransitionKind::Cut, None);
    let cut = viewer.until("the second camera", |s| !near(s.colour, FIRST));
    assert!(
        near(cut.colour, SECOND),
        "a cut has nothing between: {cut:?}"
    );

    // Half a second is 15 slots. Both cameras have the grey of the same slot, so the grey stays exact
    // through the whole fade when both come from the same slot.
    take(&engine, TransitionKind::Fade, Some(500));
    let first = viewer.until("a fade", |s| !near(s.colour, SECOND));
    let mut seen = vec![first];
    while !near(seen.last().unwrap().colour, FIRST) {
        seen.push(viewer.next());
        assert!(seen.len() < 40, "the fade does not end: {seen:?}");
    }
    let frames = seen.last().unwrap().slot.0 - seen[0].slot.0;
    assert!((12..=15).contains(&frames), "{frames} slots: {seen:?}");
    for pair in seen.windows(2) {
        assert!(pair[0].slot < pair[1].slot, "{seen:?}");
        assert!(pair[0].colour >= pair[1].colour, "{seen:?}");
    }
    let exact = seen.iter().filter(|s| s.age == Some(0)).count();
    assert!(
        exact * 2 > seen.len(),
        "the cameras are not together: {seen:?}"
    );

    let state = state(&engine);
    assert_eq!(state.program.as_str(), "cam1");
    let signals: Vec<_> = state.sources.iter().map(|s| s.signal).collect();
    assert_ne!(signals[0], Signal::Off);
    assert_ne!(signals[1], Signal::Off);
    assert_eq!(signals[2], Signal::Off, "nobody sends camera 3");
    assert!(state.alerts.iter().all(|a| a.code != AlertCode::CardFailed));
}

#[test]
fn a_source_without_a_camera_is_black() {
    let (engine, _cameras, mut viewer) = start(LONG, Choice::Software);
    viewer.until("the first camera", |s| near(s.colour, FIRST));
    let command = Command::Program(vs_api::ProgramArgs {
        source: "bible".into(),
        kind: TransitionKind::Cut,
        duration_ms: None,
    });
    block_on(engine.link.command(command));
    viewer.until("black", |s| near(s.colour, 128));
    let frame = viewer.0.poll(LONG).unwrap().expect("no program");
    assert!(near(frame.planes.y()[0], 16), "{}", frame.planes.y()[0]);
}

#[test]
fn a_lost_camera_keeps_its_last_picture_and_is_told() {
    let (engine, cameras, mut viewer) = start(LONG, Choice::Software);
    viewer.until("the first camera", |s| near(s.colour, FIRST));
    drop(cameras);
    let end = Instant::now() + LONG;
    while state(&engine).sources[0].signal != Signal::Lost {
        assert!(Instant::now() < end, "nobody noticed");
        thread::sleep(Duration::from_millis(50));
    }
    assert!(near(viewer.next().colour, FIRST));
    let alerts = state(&engine).alerts;
    assert!(alerts.iter().any(|a| a.code == AlertCode::SourceLost));
}

#[test]
fn without_a_card_the_program_goes_on_and_the_operator_knows() {
    let (engine, _cameras, mut viewer) = start(LONG, Choice::Named("no such card".into()));
    viewer.until("the first camera in time", |s| {
        s.age == Some(0) && near(s.colour, FIRST)
    });
    take(&engine, TransitionKind::Cut, None);
    viewer.until("the second camera", |s| near(s.colour, SECOND));
    let alerts = state(&engine).alerts;
    assert_eq!(alerts[0].code, AlertCode::CardFailed, "{alerts:?}");
}
