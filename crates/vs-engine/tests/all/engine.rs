//! The whole way: cameras send real JPEG XS, the engine mixes, and the program is received again.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use burn_geom::code_read::decode_qr_luma_all;
use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};
use image::GrayImage;
use rig_core::slots::{Slot, Ticks};
use vs_api::{
    AlertCode, Area, CgArgs, Command, DeleteSourceArgs, Field, Layout, MeasurementCodeArgs,
    Outcome, PreviewArgs, ProgramArgs, Quality, SceneArgs, SceneItem, SceneItemArgs, Signal,
    SourceAddress, SourceArgs, SourceChange, SourceId, SourceKind, State, StreamSetting, Switch,
    TakeArgs, TransitionKind, ViewId,
};
use vs_engine::{Engine, Fed, Feed, RUN, Subject};
use vs_gpu::{Choice, Form, Layers, Size};
use vs_link::Questions;

use crate::common::*;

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

fn start(card: Choice) -> (Engine, Cameras, Viewer) {
    let ports = [free_port(), free_port()];
    let target = free_port();
    let viewer = Viewer(JxsReceiver::bind(ReceiverConfig::new(target)).unwrap());
    let engine = Engine::start(config(&ports, target, card)).unwrap();
    (engine, Cameras::start(ports), viewer)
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
fn the_operator_cuts_and_fades_between_cameras() {
    let (engine, _cameras, mut viewer) = start(Choice::Software);
    viewer.until("the first camera in time", |s| {
        s.age == Some(0) && near(s.colour, FIRST)
    });

    take(&engine, TransitionKind::Cut, None);
    let cut = viewer.until("the second camera", |s| !near(s.colour, FIRST));
    assert!(
        near(cut.colour, SECOND),
        "a cut has nothing between: {cut:?}"
    );

    // Two seconds are 60 slots, and the colour moves by one in each. A busy computer leaves slots out,
    // but every program that comes is right for its slot.
    take(&engine, TransitionKind::Fade, Some(2000));
    let first = viewer.until("a fade", |s| !near(s.colour, SECOND));
    viewer.until("the end of the fade", |s| {
        let end = near(s.colour, FIRST);
        let slots = s.slot.0 - first.slot.0;
        let colours = u64::from(first.colour.saturating_sub(s.colour));
        assert!(end || slots.abs_diff(colours) <= 4, "{first:?} to {s:?}");
        end
    });

    let state = state(&engine);
    assert_eq!(state.program.as_str(), "cam1");
    let signals: Vec<_> = state.sources.iter().map(|s| s.signal).collect();
    assert_ne!(signals[0], Signal::Off);
    assert_ne!(signals[1], Signal::Off);
    assert_eq!(signals[2], Signal::Off, "nobody sends camera 3");
    assert!(state.alerts.iter().all(|a| a.code != AlertCode::CardFailed));
}

/// Three fields of 100x60 beside each other.
fn show(engine: &Engine, fields: [&str; 3]) {
    let row = Area {
        x: 0,
        y: 0,
        width: 300,
        height: 60,
        cols: 3,
        rows: 1,
        fields: fields.map(Field::of).into(),
    };
    let layout = Layout {
        width: 300,
        height: 60,
        areas: vec![row],
    };
    let set = engine.link.set_view(ViewId::Multiview, layout);
    assert!(matches!(block_on(set), Outcome::Done(_)));
}

#[test]
fn the_multiview_shows_the_cameras_of_the_slot_that_is_in_program() {
    let (engine, _cameras, mut viewer) = start(Choice::Software);
    show(&engine, ["program", "cam1", "cam2"]);
    viewer.until("the first camera in time", |s| {
        s.age == Some(0) && near(s.colour, FIRST)
    });

    let mut taker = engine.wall.take(ViewId::Multiview);
    let mut last = 0;
    let mut greys = Vec::new();
    // The middle of a field in all three colours. The cameras tell their slot by the grey, and who they
    // are by the colour.
    let mut look = |same: usize| {
        let drawing = taker.next(LONG).expect("no multiview");
        assert!(drawing.frame > last);
        last = drawing.frame;
        let field = |n: usize| {
            let at = (30 * 300 + n * 100 + 20) * 4;
            <[u8; 3]>::try_from(&drawing.pixels[at..at + 3]).unwrap()
        };
        let [program, first, second] = [0, 1, 2].map(field);
        assert_ne!(first, second);
        greys.push(first);
        [first, second][same - 1] == program
    };
    for _ in 0..5 {
        assert!(look(1), "camera 1 is in program");
    }
    take(&engine, TransitionKind::Cut, None);
    // What was drawn before the cut may still come.
    let end = Instant::now() + LONG;
    while !look(2) {
        assert!(Instant::now() < end, "the cut is never seen");
    }
    for _ in 0..5 {
        assert!(look(2), "camera 2 is in program");
    }
    greys.dedup();
    assert!(greys.len() > 5, "the pictures move: {greys:?}");
}

#[test]
fn a_source_without_a_camera_is_black() {
    let (engine, _cameras, mut viewer) = start(Choice::Software);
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

/// Some cameras send bars above and below.
#[test]
fn a_camera_is_made_larger_while_it_is_on_air() {
    let (port, target) = (free_port(), free_port());
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let engine = Engine::start(config(&[port], target, Choice::Software)).unwrap();
    let is_over = AtomicBool::new(false);
    thread::scope(|threads| {
        threads.spawn(|| {
            let camera = sender(port, 1);
            let row = |y| {
                [if (4..HEIGHT - 4).contains(&y) {
                    200
                } else {
                    20
                }; WIDTH as usize]
            };
            let light: Vec<u8> = (0..HEIGHT).flat_map(row).collect();
            let colour = vec![128; light.len() / 2];
            let mut ticks = Ticks::new(grid());
            while !is_over.load(Ordering::Relaxed) {
                let planes = [&light[..], &colour, &colour];
                send_planes(&camera, ticks.wait().slot, WIDTH, HEIGHT, planes);
            }
        });
        // The upper row and the middle of the program.
        let mut until = |wanted: [u8; 2]| {
            let end = Instant::now() + LONG;
            loop {
                let frame = viewer.poll(LONG).unwrap().expect("no program");
                let seen = [0, HEIGHT / 2].map(|y| frame.planes.y()[(y * WIDTH) as usize]);
                if near(seen[0], wanted[0]) && near(seen[1], wanted[1]) {
                    return;
                }
                assert!(Instant::now() < end, "the last was {seen:?}");
            }
        };
        until([20, 200]);
        // For whoever measures in it, it stays as it comes, also in the slots in which the size changes.
        let mut previews = engine.wall.take(Subject::Previews);
        let is_over = &is_over;
        let watching = threads.spawn(move || {
            let mut seen = Vec::new();
            while !is_over.load(Ordering::Relaxed) {
                let Some(small) = previews.next(Duration::from_millis(500)) else {
                    continue;
                };
                let level = |y: u32| small.pixels[(y * small.width + 480) as usize * 4];
                seen.push([5, 270].map(level));
            }
            seen
        });
        for (zoom, upper) in [
            (120, 200),
            (100, 20),
            (120, 200),
            (100, 20),
            (120, 200),
            (100, 20),
        ] {
            let mut settings = block_on(engine.link.settings()).unwrap();
            settings
                .cameras
                .retain(|camera| camera.id.as_str() == "cam1");
            settings.cameras[0].zoom = zoom;
            let outcome = block_on(engine.link.set_settings(settings));
            assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
            until([upper, 200]);
            thread::sleep(Duration::from_millis(500));
        }
        is_over.store(true, Ordering::Relaxed);
        let seen = watching.join().unwrap();
        assert!(seen.len() > 5, "{seen:?}");
        let is_whole = |seen: &[u8; 2]| seen[0] < 10 && seen[1] > 200;
        assert!(seen.iter().all(is_whole), "{seen:?}");
    });
}

/// Six cameras in full size, whose columns tell how much of them was decoded.
#[test]
fn a_camera_that_is_seen_small_comes_in_half_when_there_are_many() {
    let ports = [(); 6].map(|()| free_port());
    let mut config = config(&ports, free_port(), Choice::Software);
    config.size = Size::FULL_HD;
    let engine = Engine::start(config).unwrap();
    let (sending, is_over) = (AtomicUsize::new(5), AtomicBool::new(false));
    thread::scope(|threads| {
        threads.spawn(|| {
            let cameras = ports.map(|port| sender(port, 1));
            // One light column and three dark ones.
            let row = (0..1920).map(|x| if x % 4 == 0 { 200 } else { 40 });
            let columns = row.collect::<Vec<u8>>().repeat(1080);
            let colour = vec![128; columns.len() / 2];
            let mut ticks = Ticks::new(grid());
            while !is_over.load(Ordering::Relaxed) {
                let slot = ticks.wait().slot;
                // Each of them a few times in a second.
                let now = (slot.0 % 6) as usize;
                if now < sending.load(Ordering::Relaxed) {
                    let planes = [&columns[..], &colour, &colour];
                    send_planes(&cameras[now], slot, 1920, 1080, planes);
                }
            }
        });
        let mut previews = engine.wall.take(Subject::Previews);
        // Which cameras are not whole. Every field has half of the width: two columns of a camera are one of its.
        // The codec leaves other levels in the half that it decodes than two columns have together.
        let mut until = |wanted: &[usize]| {
            let end = Instant::now() + LONG;
            loop {
                let seen = previews.next(LONG).expect("no previews");
                let apart = |camera: &usize| {
                    let (x, y) = ((camera - 1) % 4 * 960, (camera - 1) / 4 * 540);
                    let at = ((y + 270) * seen.width as usize + x + 480) * 4;
                    seen.pixels[at].abs_diff(seen.pixels[at + 4])
                };
                let apart: Vec<_> = (1..=6).map(|camera| (camera, apart(&camera))).collect();
                let small = apart.iter().filter(|(_, apart)| *apart > 135);
                let whole = apart.iter().filter(|(_, apart)| (60..125).contains(apart));
                let small: Vec<_> = small.map(|(camera, _)| *camera).collect();
                if small == wanted && small.len() + whole.count() >= sending.load(Ordering::Relaxed)
                {
                    return;
                }
                assert!(Instant::now() < end, "not {wanted:?}: {apart:?}");
            }
        };
        until(&[]);
        sending.store(6, Ordering::Relaxed);
        until(&[3, 4, 5, 6]);
        let command = Command::Preview(PreviewArgs {
            source: "cam6".into(),
        });
        let outcome = block_on(engine.link.command(command));
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
        until(&[2, 3, 4, 5]);
        is_over.store(true, Ordering::Relaxed);
    });
}

/// As the release test reads it on the box that gets the program.
#[test]
fn the_measurement_code_outlives_jpeg_xs_and_names_the_slot() {
    let target = free_port();
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let mut config = config(&[], target, Choice::Software);
    let (width, height) = (1280, 720);
    config.size = Size { width, height };
    let engine = Engine::start(config).unwrap();
    let command = Command::MeasurementCode(MeasurementCodeArgs { active: true });
    let outcome = block_on(engine.link.command(command));
    assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    let end = Instant::now() + LONG;
    let mut read = 0;
    while read < 3 {
        assert!(Instant::now() < end, "only {read} codes were read");
        let frame = viewer.poll(LONG).unwrap().expect("no program");
        let luma = GrayImage::from_raw(width, height, frame.planes.y().to_vec());
        for says in decode_qr_luma_all(luma.unwrap()) {
            let slot = grid().slot_of_stamp(frame.timecode_100ns);
            assert_eq!((says.run_id, says.frame_id), (RUN, slot.0 as u32));
            assert_eq!(says.gen_ts_ns, grid().start_ns(slot));
            read += 1;
        }
    }
}

#[test]
fn a_lost_camera_keeps_its_last_picture_and_is_told() {
    let (engine, cameras, mut viewer) = start(Choice::Software);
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
fn vswitcher_says_whether_it_keeps_up() {
    let (engine, _cameras, mut viewer) = start(Choice::Software);
    viewer.until("the first camera", |s| near(s.colour, FIRST));
    let end = Instant::now() + LONG;
    let told = loop {
        let told = block_on(engine.link.performance()).unwrap();
        let has_come = told
            .cameras
            .iter()
            .all(|camera| camera.reserve_ms.is_some() && camera.quality.is_some());
        let has_come = has_come && told.stream.as_ref().is_some_and(|it| it.quality.is_some());
        if told.seconds.len() > 2 && has_come && told.computer.processor_percent.is_some() {
            break told;
        }
        assert!(Instant::now() < end, "never all of it, only {told:?}");
        thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(told.slot_ms, 33.3);
    let longest = told.seconds.iter().map(|second| second.longest_ms);
    assert!(longest.fold(0.0, f64::max) > 0.0, "{told:?}");
    let missed: u64 = told.seconds.iter().map(|second| second.missed).sum();
    assert_eq!(told.missed, missed);
    assert_eq!(told.missed_at.is_some(), missed > 0);
    // In its first ten seconds all of them are of the start.
    let at_start = told.missed_at_start == Some(missed);
    assert!(at_start || told.ready_at.is_some(), "{told:?}");
    // The test sends all of them with four.
    let four = Some(Quality {
        bits_per_pixel: 4,
        lowest_in_hour: 4,
    });
    // Nobody can have more time than there is between the capture and the mix.
    let latency = (DELAY * 1000 / 30 + 10) as i64;
    for (camera, id) in told.cameras.iter().zip(["cam1", "cam2"]) {
        assert_eq!(camera.camera, id.into());
        assert!(camera.reserve_ms.unwrap() < latency, "{told:?}");
        assert_eq!(camera.quality, four, "{told:?}");
    }
    let stream = told.stream.unwrap();
    assert!(stream.address.starts_with("127.0.0.1:"), "{stream:?}");
    assert_eq!(stream.quality, four);
    assert_eq!(told.computer.clock_locked, None);
}

#[test]
fn without_a_card_the_program_goes_on_and_the_operator_knows() {
    let (engine, _cameras, mut viewer) = start(Choice::Named("no such card".into()));
    viewer.until("the first camera in time", |s| {
        s.age == Some(0) && near(s.colour, FIRST)
    });
    take(&engine, TransitionKind::Cut, None);
    viewer.until("the second camera", |s| near(s.colour, SECOND));
    let alerts = state(&engine).alerts;
    assert_eq!(alerts[0].code, AlertCode::CardFailed, "{alerts:?}");
}

#[test]
fn a_program_that_reaches_nobody_is_an_alert() {
    let mut config = config(&[free_port()], free_port(), Choice::Software);
    config.program.target = "no-such-box.invalid:7100".into();
    let engine = Engine::start(config).unwrap();
    let end = Instant::now() + LONG;
    while state(&engine).alerts.first().map(|a| a.code) != Some(AlertCode::ProgramUnheard) {
        assert!(Instant::now() < end, "{:?}", state(&engine).alerts);
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// White on the half that its address says, and clear on the other one.
struct Painted;

impl Feed for Painted {
    fn next(&mut self, address: &str, layers: &mut Layers) -> anyhow::Result<Option<Fed>> {
        thread::sleep(Duration::from_millis(20));
        let halves = [address.contains("left"), address.contains("right")];
        let pixel = |x: u32| [u8::from(halves[(x * 2 / WIDTH) as usize]) * 255; 4];
        let row: Vec<u8> = (0..WIDTH).flat_map(pixel).collect();
        let (stride, pixels) = (row.len(), row.repeat(HEIGHT as usize));
        let size = Size {
            width: WIDTH,
            height: HEIGHT,
        };
        let layer = layers.make(size, Form::Rgba, stride, &pixels)?;
        Ok(Some(Fed::Picture(layer, Ticks::now())))
    }

    fn leave(&mut self) {}
}

#[test]
fn every_page_and_ndi_source_comes_from_its_own_address() {
    let target = free_port();
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let mut config = config(&[], target, Choice::Software);
    config.feeds = Box::new(|source| match source.kind {
        SourceKind::Page | SourceKind::Ndi => Some(Box::new(Painted)),
        _ => None,
    });
    let engine = Engine::start(config).unwrap();
    let send = |addresses: &[(&str, &str)]| {
        let mut settings = block_on(engine.link.settings()).unwrap();
        let one = |(id, address): &(&str, &str)| SourceAddress {
            id: (*id).into(),
            address: (*address).into(),
            zoom: None,
            transparent: None,
        };
        settings.addresses = addresses.iter().map(one).collect();
        let outcome = block_on(engine.link.set_settings(settings));
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    };
    // The lightness in the middle of each half.
    let mut until = |what: &str, wanted: [u8; 2]| {
        let end = Instant::now() + LONG;
        loop {
            let frame = viewer.poll(LONG).unwrap().expect("no program");
            let row = (HEIGHT / 2 * WIDTH) as usize;
            let seen = [1, 3].map(|n| frame.planes.y()[row + WIDTH as usize * n / 4]);
            if near(seen[0], wanted[0]) && near(seen[1], wanted[1]) {
                return;
            }
            assert!(Instant::now() < end, "never {what}, the last was {seen:?}");
        }
    };
    for layer in [SourceId::from("presenter"), SourceId::from("sp-program")] {
        let on = Command::Cg(CgArgs {
            layer,
            on: Switch::Set(true),
            fade_ms: Some(0),
        });
        let outcome = block_on(engine.link.command(on));
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    }
    send(&[("presenter", "http://left/"), ("sp-program", "right")]);
    until("both", [235, 235]);
    send(&[("presenter", "")]);
    until("the NDI source alone", [16, 235]);
    send(&[("sp-program", "left")]);
    until("the NDI source from elsewhere", [235, 16]);
}

/// White that covers nothing, as NDI sends it, until it is told not to be transparent.
struct Clear {
    is_transparent: bool,
    /// What it was told before its first picture.
    first: Option<mpsc::Sender<bool>>,
}

impl Feed for Clear {
    fn next(&mut self, _: &str, layers: &mut Layers) -> anyhow::Result<Option<Fed>> {
        if let Some(first) = self.first.take() {
            let _ = first.send(self.is_transparent);
        }
        thread::sleep(Duration::from_millis(20));
        let size = Size {
            width: WIDTH,
            height: HEIGHT,
        };
        let form = match self.is_transparent {
            true => Form::BgraStraight,
            false => Form::Bgrx,
        };
        let pixels = [255, 255, 255, 0].repeat((WIDTH * HEIGHT) as usize);
        let layer = layers.make(size, form, WIDTH as usize * 4, &pixels)?;
        Ok(Some(Fed::Picture(layer, Ticks::now())))
    }

    fn be_transparent(&mut self, is_it: bool) {
        self.is_transparent = is_it;
    }

    fn leave(&mut self) {}
}

#[test]
fn an_ndi_source_without_transparency_covers_the_camera_also_after_a_start() {
    let folder = tempfile::tempdir().unwrap();
    let store = folder.path().join("vswitcher.json");
    // Each has a viewer of its own, so that no picture of the one before is taken for its own.
    let open = || {
        let target = free_port();
        let viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
        let (tell, first) = mpsc::channel();
        let mut config = config(&[], target, Choice::Software);
        config.store = Some(store.clone());
        config.feeds = Box::new(move |source| match source.kind {
            SourceKind::Ndi => Some(Box::new(Clear {
                is_transparent: true,
                first: Some(tell.clone()),
            })),
            _ => None,
        });
        (Engine::start(config).unwrap(), viewer, first)
    };
    let set = |engine: &Engine, is_it| {
        let mut settings = block_on(engine.link.settings()).unwrap();
        settings.addresses.retain(|it| it.id == "sp-program".into());
        settings.addresses[0].address = "SP".into();
        settings.addresses[0].transparent = Some(is_it);
        let outcome = block_on(engine.link.set_settings(settings));
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    };
    let until = |viewer: &mut JxsReceiver, what: &str, wanted: u8| {
        let end = Instant::now() + LONG;
        loop {
            let frame = viewer.poll(LONG).unwrap().expect("no program");
            let seen = frame.planes.y()[(HEIGHT / 2 * WIDTH) as usize];
            if near(seen, wanted) {
                return;
            }
            assert!(Instant::now() < end, "never {what}, the last was {seen}");
        }
    };
    let (engine, mut viewer, _) = open();
    let on = Command::Cg(CgArgs {
        layer: SourceId::from("sp-program"),
        on: Switch::Set(true),
        fade_ms: Some(0),
    });
    let outcome = block_on(engine.link.command(on));
    assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    set(&engine, false);
    until(&mut viewer, "the source over the whole camera", 235);
    set(&engine, true);
    until(&mut viewer, "the camera under it", 16);
    set(&engine, false);
    until(&mut viewer, "the source again", 235);
    drop(engine);
    let (_engine, mut viewer, first) = open();
    until(&mut viewer, "the source after a start", 235);
    assert_eq!(first.recv(), Ok(false), "told after its first picture");
}

#[test]
fn the_sound_of_the_stream_is_seen_in_the_multiview() {
    let (engine, has_no_sound) = with_stream();
    show(&engine, ["program", "sp-program", "cam1"]);
    let mut taker = engine.wall.take(ViewId::Multiview);
    // At the right edge of its field, in the right bar and beside the letters.
    let mut until = |what: &str, wanted: [u8; 3]| {
        let end = Instant::now() + LONG;
        loop {
            let drawing = taker.next(LONG).expect("no multiview");
            let at = (56 * 300 + 196) * 4;
            let seen = &drawing.pixels[at..at + 3];
            if seen == wanted {
                return;
            }
            assert!(Instant::now() < end, "never {what}, the last was {seen:?}");
        }
    };
    let (green, orange) = ([0x36, 0xd6, 0x7a], [0xf5, 0xa6, 0x23]);
    until("a loud sound", green);
    has_no_sound.store(true, Ordering::Relaxed);
    until("no sound", orange);
    has_no_sound.store(false, Ordering::Relaxed);
    until("the sound again", green);
}

/// Says which one is listened to.
struct Heard {
    id: SourceId,
    all: Arc<Mutex<BTreeMap<SourceId, bool>>>,
}

impl Feed for Heard {
    fn next(&mut self, _: &str, _: &mut Layers) -> anyhow::Result<Option<Fed>> {
        thread::sleep(Duration::from_millis(5));
        Ok(None)
    }

    fn be_heard(&mut self, is_it: bool) {
        self.all.lock().unwrap().insert(self.id.clone(), is_it);
    }

    fn leave(&mut self) {}
}

#[test]
fn only_the_ndi_source_that_shows_the_stream_is_listened_to() {
    const IDS: [&str; 3] = ["moderatori-ndi", "sp-program", "bible"];
    let mut config = config(&[], free_port(), Choice::Software);
    let all = Arc::<Mutex<BTreeMap<_, _>>>::default();
    let heard = Arc::clone(&all);
    config.feeds = Box::new(move |source| {
        let (id, all) = (source.id.clone(), Arc::clone(&heard));
        (source.kind != SourceKind::Camera).then(|| Box::new(Heard { id, all }) as Box<dyn Feed>)
    });
    let engine = Engine::start(config).unwrap();
    let set = |stream: Option<&str>| {
        let mut settings = block_on(engine.link.settings()).unwrap();
        settings
            .addresses
            .retain(|at| IDS.contains(&at.id.as_str()));
        for at in &mut settings.addresses {
            at.address = "http://some.where/".into();
        }
        settings.stream = Some(stream.map(|source| StreamSetting {
            source: source.into(),
            status: "http://stream.example/api/status".into(),
        }));
        let outcome = block_on(engine.link.set_settings(settings));
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    };
    let until = |wanted: [bool; 3]| {
        let end = Instant::now() + LONG;
        loop {
            let all = all.lock().unwrap().clone();
            let of = |id: &str| all.get(&SourceId::from(id)).copied();
            if IDS.map(of) == wanted.map(Some) {
                return;
            }
            assert!(Instant::now() < end, "never {wanted:?}, but {all:?}");
            thread::sleep(Duration::from_millis(5));
        }
    };
    set(None);
    until([false; 3]);
    set(Some("sp-program"));
    until([false, true, false]);
    set(Some("moderatori-ndi"));
    until([true, false, false]);
    // A page has none, and it would be missed for ever.
    set(Some("bible"));
    until([false; 3]);
    thread::sleep(Duration::from_millis(200));
    until([false; 3]);
}

#[test]
fn sources_and_scenes_come_and_go_while_the_program_runs() {
    let target = free_port();
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let mut config = config(&[], target, Choice::Software);
    config.feeds = Box::new(|source| match source.kind {
        SourceKind::Page | SourceKind::Ndi => Some(Box::new(Painted)),
        _ => None,
    });
    let engine = Engine::start(config).unwrap();
    let run = |command| {
        let outcome = block_on(engine.link.command(command));
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    };
    let add = |id: &str, kind, address: &str| {
        run(Command::Source(SourceArgs {
            source: id.into(),
            change: SourceChange {
                kind: Some(kind),
                name: Some(id.into()),
                address: Some(address.into()),
                ..SourceChange::default()
            },
        }));
    };
    let cut = |id: &str| {
        run(Command::Program(ProgramArgs {
            source: id.into(),
            kind: TransitionKind::Cut,
            duration_ms: None,
        }));
    };
    let mut until = |what: &str, wanted: [u8; 2]| {
        let end = Instant::now() + LONG;
        loop {
            let frame = viewer.poll(LONG).unwrap().expect("no program");
            let row = (HEIGHT / 2 * WIDTH) as usize;
            let seen = [1, 3].map(|n| frame.planes.y()[row + WIDTH as usize * n / 4]);
            if near(seen[0], wanted[0]) && near(seen[1], wanted[1]) {
                return;
            }
            assert!(Instant::now() < end, "never {what}, the last was {seen:?}");
        }
    };
    add("clock", SourceKind::Page, "http://left/");
    add("stream", SourceKind::Ndi, "right");
    run(Command::Scene(SceneArgs {
        scene: "both".into(),
        name: Some("Both".into()),
        items: vec![SceneItem::on("clock"), SceneItem::on("stream")],
        new: false,
    }));
    cut("both");
    until("the new sources in the new scene", [235, 235]);
    run(Command::SceneItem(SceneItemArgs {
        scene: "both".into(),
        source: "clock".into(),
        on: Some(Switch::Set(false)),
        step: None,
    }));
    until("the scene without one of them", [16, 235]);
    run(Command::Scene(SceneArgs {
        scene: "both".into(),
        name: None,
        items: vec![SceneItem::on("stream")],
        new: false,
    }));
    run(Command::DeleteSource(DeleteSourceArgs {
        source: "clock".into(),
    }));
    // Another one with the same id, and nothing is left of the first one.
    add("clock", SourceKind::Ndi, "left");
    cut("clock");
    until("the one that came after it", [235, 16]);
}

#[test]
fn a_camera_given_twice_is_refused() {
    let ports = [free_port(), free_port()];
    let mut config = config(&ports, free_port(), Choice::Software);
    config.cameras[1].0 = "cam1".into();
    let error = Engine::start(config).err().unwrap().to_string();
    assert_eq!(error, "camera cam1 is given twice");
}

/// The camera sends all the time, and the engine is started anew with the zoom that it has stored.
#[test]
fn the_first_pictures_after_a_start_have_their_zoom() {
    let folder = tempfile::tempdir().unwrap();
    let store = folder.path().join("vswitcher.json");
    let (port, target) = (free_port(), free_port());
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let open = || {
        let mut config = config(&[port], target, Choice::Software);
        config.store = Some(store.clone());
        Engine::start(config).unwrap()
    };
    let engine = open();
    let mut settings = block_on(engine.link.settings()).unwrap();
    settings
        .cameras
        .retain(|camera| camera.id.as_str() == "cam1");
    settings.cameras[0].zoom = 120;
    let outcome = block_on(engine.link.set_settings(settings));
    assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    drop(engine);
    let is_over = AtomicBool::new(false);
    thread::scope(|threads| {
        threads.spawn(|| {
            let camera = sender(port, 1);
            let row = |y| {
                [if (4..HEIGHT - 4).contains(&y) {
                    200
                } else {
                    20
                }; WIDTH as usize]
            };
            let light: Vec<u8> = (0..HEIGHT).flat_map(row).collect();
            let colour = vec![128; light.len() / 2];
            let mut ticks = Ticks::new(grid());
            while !is_over.load(Ordering::Relaxed) {
                let planes = [&light[..], &colour, &colour];
                send_planes(&camera, ticks.wait().slot, WIDTH, HEIGHT, planes);
            }
        });
        thread::sleep(Duration::from_millis(300));
        let engine = open();
        let mut seen = Vec::new();
        for _ in 0..40 {
            let frame = viewer.poll(LONG).unwrap().expect("no program");
            seen.push([0, HEIGHT / 2].map(|y| frame.planes.y()[(y * WIDTH) as usize]));
        }
        is_over.store(true, Ordering::Relaxed);
        drop(engine);
        let has_bars = |seen: &[u8; 2]| near(seen[0], 20) && near(seen[1], 200);
        assert!(!seen.iter().any(has_bars), "{seen:?}");
        assert!(seen.iter().any(|seen| near(seen[0], 200)), "{seen:?}");
    });
}
