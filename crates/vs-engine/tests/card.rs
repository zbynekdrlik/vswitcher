//! The way of a web page from another program into the program picture, over a real card. The test needs one
//! and fails without it. `CLAUDE.md` says how to run it.

#[allow(dead_code)]
#[path = "all/common.rs"]
mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};
use common::*;
use vs_api::{CgArgs, CgLayer, Command, Outcome, Signal, SourceAddress, Switch};
use vs_engine::Engine;
use vs_gpu::{Choice, Easel, ShareName, Size};
use vs_grid::Ticks;

const LONG: Duration = Duration::from_secs(20);
const SIZE: Size = Size {
    width: WIDTH,
    height: HEIGHT,
};
/// The camera, as brightness and colour.
const CAMERA: [u8; 3] = [60, 100, 100];
/// Pure red and pure blue on the screen (BT.709).
const RED: [u8; 3] = [63, 102, 240];
const BLUE: [u8; 3] = [32, 240, 118];

/// The left third of the page is all there, the middle one covers half, and the right one is empty.
fn page(bgr: [u8; 3]) -> Vec<u8> {
    let pixel = |x: u32| {
        let cover = [255, 128, 0][(x * 3 / WIDTH) as usize];
        let [blue, green, red] = bgr.map(|it| (u16::from(it) * cover / 255) as u8);
        [blue, green, red, cover as u8]
    };
    let row: Vec<u8> = (0..WIDTH).flat_map(pixel).collect();
    row.repeat(HEIGHT as usize)
}

fn half(a: [u8; 3], b: [u8; 3]) -> [u8; 3] {
    std::array::from_fn(|n| ((u16::from(a[n]) + u16::from(b[n])) / 2) as u8)
}

#[test]
fn a_page_of_another_program_lies_over_the_camera() {
    let share = tempfile::tempdir().unwrap();
    let (camera, target) = (free_port(), free_port());
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let mut config = config(&[camera], target, Choice::Best);
    config.share = Some(share.path().into());
    let engine = Engine::start(config).unwrap();

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mut settings = runtime.block_on(engine.link.settings()).unwrap();
    settings.addresses = vec![SourceAddress {
        id: "presenter".into(),
        address: "http://presenter.example/".into(),
        zoom: None,
    }];
    let on = Command::Cg(CgArgs {
        layer: CgLayer::Presenter,
        on: Switch::Set(true),
        fade_ms: Some(0),
    });
    for outcome in [
        runtime.block_on(engine.link.set_settings(settings)),
        runtime.block_on(engine.link.command(on)),
    ] {
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    }

    // 0 is no page, 1 a red one, 2 a blue one, and 3 is the end.
    let shown = Arc::new(AtomicU8::new(0));
    let wanted = Arc::clone(&shown);
    let name = ShareName::under(share.path(), "vswitcher/page-presenter").unwrap();
    let drawing = thread::spawn(move || {
        let easel = Easel::open(&Choice::Best, LONG).expect("a real card");
        let sender = sender(camera, 1);
        let y = vec![CAMERA[0]; (WIDTH * HEIGHT) as usize];
        let c = vec![CAMERA[1]; y.len() / 2];
        let mut canvas = None;
        let mut ticks = Ticks::new(grid());
        loop {
            let slot = ticks.wait().slot;
            let planes = [&y[..], &c, &c];
            send_planes(&sender, slot, WIDTH, HEIGHT, planes);
            let bgr = match wanted.load(Ordering::Relaxed) {
                1 => [0, 0, 255],
                2 => [255, 0, 0],
                3 => return,
                _ => {
                    canvas = None;
                    continue;
                }
            };
            let canvas = canvas.get_or_insert_with(|| easel.canvas(&name, SIZE).unwrap());
            canvas
                .copy(SIZE, &page(bgr), grid().start_ns(slot))
                .unwrap();
        }
    });

    let mut until = |what: &str, wanted: [[u8; 3]; 3]| {
        let end = Instant::now() + LONG;
        loop {
            let frame = viewer.poll(LONG).unwrap().expect("no program");
            let row = (HEIGHT / 2 * WIDTH) as usize;
            // In the middle of each third.
            let seen = [1, 3, 5].map(|sixth| {
                let x = WIDTH as usize * sixth / 6;
                let colour = (row + x) / 2;
                [
                    frame.planes.y()[row + x],
                    frame.planes.u()[colour],
                    frame.planes.v()[colour],
                ]
            });
            let near = |(a, b): (&u8, &u8)| a.abs_diff(*b) <= 4;
            if seen
                .as_flattened()
                .iter()
                .zip(wanted.as_flattened())
                .all(near)
            {
                return;
            }
            assert!(Instant::now() < end, "never {what}, the last was {seen:?}");
        }
    };
    until("the camera alone", [CAMERA; 3]);
    shown.store(1, Ordering::Relaxed);
    until("red over it", [RED, half(RED, CAMERA), CAMERA]);
    shown.store(2, Ordering::Relaxed);
    until("blue over it", [BLUE, half(BLUE, CAMERA), CAMERA]);
    let signal = || {
        let state = runtime.block_on(engine.link.watch()).unwrap().state;
        let mut sources = state.sources.into_iter();
        sources
            .find(|it| it.id.as_str() == "presenter")
            .unwrap()
            .signal
    };
    assert_eq!(signal(), Signal::Ok);
    // As with a camera, the last picture stays when no other comes. The next one is there by itself.
    shown.store(0, Ordering::Relaxed);
    let start = Instant::now();
    while signal() != Signal::Lost {
        assert!(start.elapsed() < LONG, "nobody misses it");
        thread::sleep(Duration::from_millis(20));
    }
    until("blue still there", [BLUE, half(BLUE, CAMERA), CAMERA]);
    shown.store(1, Ordering::Relaxed);
    until("red again", [RED, half(RED, CAMERA), CAMERA]);
    // The driver does not like a program that ends while it draws.
    shown.store(3, Ordering::Relaxed);
    drawing.join().unwrap();
}
