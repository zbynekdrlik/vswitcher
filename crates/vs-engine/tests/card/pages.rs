//! The way of a web page into the program picture, over a real card, as `vswitcher-pages` gives it to the engine.

use std::collections::BTreeSet;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::common::*;
use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};
use rig_core::slots::Ticks;
use vs_api::{CgArgs, Command, Outcome, Signal, SourceAddress, SourceId, Switch};
use vs_engine::{Engine, Sharing};
use vs_gpu::{Choice, Size};
use vs_link::Questions;
use vs_pages::CardWall;
use web_source::{Shot, Wall};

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
/// The same as blue, green and red.
const PAINT_RED: [u8; 3] = [0, 0, 255];
const PAINT_BLUE: [u8; 3] = [255, 0, 0];
const HERE: &str = "http://presenter.example/";
const THERE: &str = "http://elsewhere.example/";

/// What the page shows: from which address, and in which colour.
#[derive(Clone, Copy)]
enum Page {
    Nothing,
    Painted(&'static str, [u8; 3]),
    /// The test is over.
    End,
}

/// The left third of the page is all there, the middle one covers half, and the right one is empty.
fn painted(bgr: [u8; 3]) -> Vec<u8> {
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

/// `vswitcher-pages` asks for it at its start. The user has the right only while the desktop runs, or in the group
/// `render`; who runs this test may have none.
#[test]
fn the_card_takes_what_chromium_draws_only_with_the_right_to_its_node() {
    let may_open = |node: &Path| File::options().read(true).write(true).open(node).is_ok();
    let nodes = std::fs::read_dir("/dev/dri").unwrap();
    let nodes = nodes.map(|node| node.unwrap().path());
    let rights: BTreeSet<_> = nodes
        .filter(|node| node.to_string_lossy().contains("/renderD"))
        .map(|node| may_open(&node))
        .collect();
    // A notebook has two cards. The right comes for all of them at once.
    assert_eq!(rights.len(), 1, "{rights:?}");
    let has_right = rights.contains(&true);
    let share = tempfile::tempdir().unwrap();
    let wall = CardWall::open(&Choice::Best, share.path().into(), SIZE).unwrap();
    assert_eq!(wall.seen().opens, has_right);
    // NVIDIA's comes before the other one, and the bus of a real computer says that it is there.
    let is_nvidia = wall.seen().maker == 0x10de;
    assert_eq!(
        vs_pages::has_nvidia(Path::new("/sys/bus/pci/devices")),
        is_nvidia
    );
}

#[test]
fn a_page_lies_over_the_camera_and_never_the_one_from_before() {
    let share = tempfile::tempdir().unwrap();
    let (camera, target) = (free_port(), free_port());
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let mut config = config(&[camera], target, Choice::Best);
    config.sharing = Some(Sharing::under(share.path()));
    config.feeds = vs_engine::feeds(Some(share.path().into()), closed());
    let engine = Engine::start(config).unwrap();

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let send = |address: &str| {
        let mut settings = runtime.block_on(engine.link.settings()).unwrap();
        settings.addresses = vec![SourceAddress {
            id: "presenter".into(),
            address: address.into(),
            zoom: None,
            transparent: None,
        }];
        let outcome = runtime.block_on(engine.link.set_settings(settings));
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    };
    send(HERE);
    let on = Command::Cg(CgArgs {
        layer: SourceId::from("presenter"),
        on: Switch::Set(true),
        fade_ms: Some(0),
    });
    let outcome = runtime.block_on(engine.link.command(on));
    assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");

    let shown = Arc::new(Mutex::new(Page::Nothing));
    let wanted = Arc::clone(&shown);
    let show = |page: Page| *shown.lock().unwrap() = page;
    let place = share.path().to_owned();
    let drawing = thread::spawn(move || {
        let mut wall = CardWall::open(&Choice::Best, place, SIZE).expect("a real card");
        let sender = sender(camera, 1);
        let y = vec![CAMERA[0]; (WIDTH * HEIGHT) as usize];
        let c = vec![CAMERA[1]; y.len() / 2];
        let mut ticks = Ticks::new(grid());
        loop {
            let slot = ticks.wait().slot;
            let planes = [&y[..], &c, &c];
            send_planes(&sender, slot, WIDTH, HEIGHT, planes);
            let page = *wanted.lock().unwrap();
            match page {
                Page::Nothing => wall.keep_only(&|_| false),
                Page::Painted(address, colour) => {
                    let bgra = &painted(colour);
                    let Size { width, height } = SIZE;
                    let size = web_source::Size { width, height };
                    let shot = Shot::Memory { size, bgra };
                    let start = grid().start_ns(slot);
                    wall.show("presenter", address, &shot, start).unwrap();
                }
                Page::End => return,
            }
        }
    });

    // Gives how many pictures were different before that.
    let mut until = |what: &str, wanted: [[u8; 3]; 3]| {
        let end = Instant::now() + LONG;
        let mut others = 0;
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
                return others;
            }
            others += 1;
            assert!(Instant::now() < end, "never {what}, the last was {seen:?}");
        }
    };
    until("the camera alone", [CAMERA; 3]);
    show(Page::Painted(HERE, PAINT_RED));
    until("red over it", [RED, half(RED, CAMERA), CAMERA]);
    show(Page::Painted(HERE, PAINT_BLUE));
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
    show(Page::Nothing);
    let start = Instant::now();
    while signal() != Signal::Lost {
        assert!(start.elapsed() < LONG, "nobody misses it");
        thread::sleep(Duration::from_millis(20));
    }
    until("blue still there", [BLUE, half(BLUE, CAMERA), CAMERA]);
    show(Page::Painted(HERE, PAINT_RED));
    until("red again", [RED, half(RED, CAMERA), CAMERA]);
    // The page moves, and the pages hear of it later than the engine.
    send(THERE);
    until("the camera alone again", [CAMERA; 3]);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(1) {
        let others = until("nothing of the page from before", [CAMERA; 3]);
        assert_eq!(others, 0, "the page from before came back");
    }
    assert_eq!(signal(), Signal::Off);
    show(Page::Painted(THERE, PAINT_BLUE));
    until(
        "the page from elsewhere",
        [BLUE, half(BLUE, CAMERA), CAMERA],
    );
    // The driver does not like a program that ends while it draws.
    show(Page::End);
    drawing.join().unwrap();
}
