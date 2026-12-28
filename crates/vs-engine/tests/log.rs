//! Each of them catches the log of its whole process, so they are a program of their own: what the log says
//! about a running engine and its cameras.

#[allow(dead_code, reason = "this test needs only a part of it")]
#[path = "all/common.rs"]
mod common;

use std::io::{self, Write};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::ensure;
use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};
use tracing_subscriber::fmt::MakeWriter;
use vs_engine::{Arrived, Camera, Engine, Fed, Feed, Origin};
use vs_gpu::{Choice, Form, Layers, Size};
use vs_grid::Ticks;

use common::*;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Log {
    fn of_the_process() -> Self {
        let log = Self::default();
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(log.clone())
            .init();
        log
    }

    fn lines_with(&self, part: &str) -> Vec<String> {
        let text = String::from_utf8(self.0.lock().unwrap().clone()).unwrap();
        let lines = text.lines().filter(|line| line.contains(part));
        lines.map(str::to_owned).collect()
    }
}

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Log {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

/// It fails twice for the same reason, and then it gives pictures.
struct Late(u32);

impl Feed for Late {
    fn next(&mut self, _: &str, layers: &mut Layers) -> anyhow::Result<Option<Fed>> {
        self.0 += 1;
        ensure!(self.0 > 2, "nobody is there");
        std::thread::sleep(Duration::from_millis(100));
        let size = Size {
            width: WIDTH,
            height: HEIGHT,
        };
        let pixels = vec![0; size.bytes() * 2];
        let layer = layers.make(size, Form::Rgba, WIDTH as usize * 4, &pixels)?;
        Ok(Some(Fed::Picture(layer, Ticks::now())))
    }

    fn leave(&mut self) {}
}

#[test]
fn the_log_says_how_the_cameras_the_guests_and_the_program_do() {
    let log = Log::of_the_process();
    let ports = [free_port(), free_port()];
    let mut config = config(&ports, free_port(), Choice::Software);
    let mut sources = config.setup.sources.iter_mut();
    let bible = sources.find(|source| source.id.as_str() == "bible");
    bible.unwrap().address = "http://bible.example/".into();
    config.feeds = Box::new(|source| match source.id.as_str() {
        "bible" => Some(Box::new(Late(0))),
        _ => None,
    });
    // Not in this network, and in CI there is not even the library of NDI.
    let away = Origin::Ndi("nobody has this name".into(), closed());
    config.cameras.push(("cam3".into(), away));
    let engine = Engine::start(config).unwrap();
    let senders = [sender(ports[0], 1), sender(ports[1], 2)];
    let mut ticks = Ticks::new(grid());
    let start = Instant::now();
    let end = start + Duration::from_secs(20);
    // First longer than a receiver may be of no use, then a break that is too short for a new one.
    let pause = start + Duration::from_secs(3);
    let goes_on = pause + Duration::from_millis(300);
    let ready = "cam1: Ok, ready after ";
    let wrong = "cam2: a picture of 128x64 does not fit the mix";
    while Instant::now() < goes_on
        || log.lines_with(ready).len() < 2
        || log.lines_with(wrong).is_empty()
        || log.lines_with("bible: Ok, was Off").is_empty()
    {
        assert!(Instant::now() < end, "{:#?}", log.lines_with("cam"));
        let slot = ticks.wait().slot;
        if !(pause..goes_on).contains(&Instant::now()) {
            send(&senders[0], slot, 128);
        }
        send_sized(&senders[1], slot, 128, 128, 64);
    }
    assert_eq!(log.lines_with(wrong).len(), 1, "it is told once");
    // Only a change is told.
    assert_eq!(log.lines_with("cam1: Ok, was Off").len(), 1);
    assert!(log.lines_with("cam2: Off, was").is_empty());
    assert!(log.lines_with("cam1: no free place").is_empty());
    assert!(log.lines_with("cam1: its pictures").is_empty());
    let tried = log.lines_with("it is tried again");
    assert_eq!(tried.len(), 1, "{tried:#?}");
    assert!(tried[0].contains("cam3: "), "{tried:#?}");
    assert_eq!(log.lines_with("bible: nobody is there").len(), 1);
    assert_eq!(log.lines_with("bible: its pictures come again").len(), 1);
    let memory = log.lines_with(" % of the memory of the computer is taken");
    assert!(!memory.is_empty(), "nobody looked at it");
    let program = log.lines_with("program: ").pop().unwrap();
    assert!(program.contains(" 0 made by the processor"), "{program}");

    // After a stop the ports are free again.
    drop(engine);
    for port in ports {
        JxsReceiver::bind(ReceiverConfig::new(port)).unwrap();
    }
}

#[test]
fn the_log_says_once_how_much_of_a_camera_is_decoded() {
    let log = Log::of_the_process();
    let port = free_port();
    let origin = Origin::JpegXs(ReceiverConfig::new(port));
    let keep = |_: &Arrived| Ok(());
    let camera = Camera::start("cam1", origin, grid(), keep, Arc::default()).unwrap();
    let (sender, mut ticks) = (sender(port, 1), Ticks::new(grid()));
    let mut send = |pictures: u64| {
        let (before, end) = (
            camera.traffic().received,
            Instant::now() + Duration::from_secs(20),
        );
        while camera.traffic().received < before + pictures {
            assert!(Instant::now() < end, "nothing comes");
            common::send(&sender, ticks.wait().slot, 128);
        }
    };
    let said =
        || ["half", "all"].map(|part| log.lines_with(&format!("cam1: {part} of its size")).len());
    send(10);
    assert_eq!(said(), [0, 0], "it is as it always was");
    camera.be_small(true);
    send(10);
    assert_eq!(said(), [1, 0]);
    camera.be_small(false);
    send(10);
    assert_eq!(said(), [1, 1]);
}

#[test]
fn the_log_says_when_the_stream_lost_its_sound_and_when_it_came_again() {
    let log = Log::of_the_process();
    let (_engine, has_no_sound) = with_stream();
    let until_told = |what: &str| {
        let end = Instant::now() + Duration::from_secs(20);
        while log.lines_with(what).is_empty() {
            assert!(Instant::now() < end, "never {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    until_told("sp-program: Ok, was Off");
    let lost = "sp-program: its pictures come without sound";
    assert!(log.lines_with(lost).is_empty());
    has_no_sound.store(true, Ordering::Relaxed);
    until_told(lost);
    let again = "sp-program: its sound comes again";
    assert!(log.lines_with(again).is_empty());
    has_no_sound.store(false, Ordering::Relaxed);
    until_told(again);
    assert_eq!([lost, again].map(|line| log.lines_with(line).len()), [1, 1]);
}
