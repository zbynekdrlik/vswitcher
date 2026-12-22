//! It catches the log of the whole process, so it is a program of its own: what the log says about a
//! running engine.

#[allow(dead_code, reason = "this test needs only a part of it")]
#[path = "all/common.rs"]
mod common;

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};
use tracing_subscriber::fmt::MakeWriter;
use vs_engine::Engine;
use vs_gpu::Choice;
use vs_grid::Ticks;

use common::*;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Log {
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

#[test]
fn the_log_says_how_the_cameras_and_the_program_do() {
    let log = Log::default();
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(log.clone())
        .init();
    let ports = [free_port(), free_port()];
    let engine = Engine::start(config(&ports, free_port(), Choice::Software)).unwrap();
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
    assert!(log.lines_with("starts anew").is_empty());
    let program = log.lines_with("program: ").pop().unwrap();
    assert!(program.contains(" 0 made by the processor"), "{program}");

    // After a stop the ports are free again.
    drop(engine);
    for port in ports {
        JxsReceiver::bind(ReceiverConfig::new(port)).unwrap();
    }
}
