//! Cameras that send real JPEG XS over the loopback. Every picture tells its slot by its grey.

use std::fs;
use std::mem;
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::num::NonZeroU32;
use std::process;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle, panicking, sleep};
use std::time::{Duration, Instant};

use av_ndi::library::NdiLibrary;
use camera_box_jxs::jxs_recv::ReceiverConfig;
use camera_box_jxs::jxs_send::{
    BppMode, JxsHandoff, JxsSender, LinkConfig, Offered, RawFrame, RawLayout, SenderOptions,
};
use rig_core::slots::{Grid, Slot, Ticks};
use vs_api::{Outcome, StreamSetting};
use vs_engine::{Config, Engine, Fed, Feed, Library, Origin, Taker, cards_on_the_way};
use vs_gpu::{Choice, Form, Layers, Size};
use vs_level::Sound;
use vs_link::Questions;

/// A test in which a card is opened again begins with one of these, so that it goes as the last: it waits until no
/// card is opened or closed any more, and its thread is gone. A process that ends meanwhile breaks in the driver.
pub struct CardsRest;

impl CardsRest {
    fn is_so() -> bool {
        let mut threads = fs::read_dir("/proc/self/task").unwrap().flatten();
        let has_thread = threads.any(|one| {
            let name = fs::read_to_string(one.path().join("comm"));
            name.is_ok_and(|name| name.trim_end() == "other card")
        });
        cards_on_the_way() == 0 && !has_thread
    }
}

impl Drop for CardsRest {
    fn drop(&mut self) {
        let end = Instant::now() + Duration::from_secs(20);
        while !Self::is_so() {
            if Instant::now() > end {
                // A second panic would hide the first one.
                assert!(panicking(), "a card is opened or closed without an end");
                return;
            }
            sleep(Duration::from_millis(5));
        }
    }
}

pub const WIDTH: u32 = 256;
pub const HEIGHT: u32 = 64;
/// Enough for the encoders and decoders of a busy computer without a card. The tests are about the right
/// pictures; how fast they come is measured on a strih.
pub const DELAY: u64 = 12;

pub fn grid() -> Grid {
    Grid::new(NonZeroU32::new(30).unwrap())
}

/// A port for UDP that nobody takes until the test is over. The system gives those from 32768 on to any socket that has
/// no wish, and the tests that run at the same time see here which ones are given: such a port is held over TCP.
pub fn free_port() -> SocketAddr {
    let first = process::id() as u16;
    let free = (0..=u16::MAX).find_map(|n| {
        let port = 20_000 + first.wrapping_add(n) % 12_000;
        let address = SocketAddr::from(([127, 0, 0, 1], port));
        let held = TcpListener::bind(address).ok()?;
        UdpSocket::bind(address).ok()?;
        mem::forget(held);
        Some(address)
    });
    free.expect("a free port")
}

pub fn block_on<T>(future: impl Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(future)
}

pub fn sender(target: SocketAddr, camera_id: u8) -> JxsHandoff {
    JxsSender::start_link(link(target, camera_id)).unwrap()
}

pub fn link(target: SocketAddr, camera_id: u8) -> LinkConfig {
    LinkConfig {
        target: target.to_string(),
        camera_id,
        cores: Vec::new(),
        opts: SenderOptions::new(BppMode::Fixed(4), None),
        egress_mark: false,
    }
}

/// The grey that a picture of this slot carries. It returns after 50 slots.
pub fn grey(slot: Slot) -> u8 {
    20 + (slot.0 % 50) as u8 * 4
}

/// Which of the last 50 slots a decoded grey belongs to, as its distance from `slot`. None for black.
pub fn age(grey: u8, slot: Slot) -> Option<u64> {
    let number = (u64::from(grey) + 2).checked_sub(20)? / 4;
    Some((slot.0 + 50 - number) % 50)
}

/// Sends the picture of a slot. `colour` says which camera it is.
pub fn send(sender: &JxsHandoff, slot: Slot, colour: u8) -> Offered {
    send_sized(sender, slot, colour, WIDTH, HEIGHT)
}

pub fn send_sized(sender: &JxsHandoff, slot: Slot, colour: u8, width: u32, height: u32) -> Offered {
    let y = vec![grey(slot); (width * height) as usize];
    let c = vec![colour; y.len() / 2];
    send_planes(sender, slot, width, height, [&y, &c, &c])
}

/// The brightness and the two colours, without gaps between the rows.
pub fn send_planes(
    sender: &JxsHandoff,
    slot: Slot,
    width: u32,
    height: u32,
    planes: [&[u8]; 3],
) -> Offered {
    let stride = width as usize;
    sender.offer_raw(&RawFrame {
        layout: RawLayout::I422,
        width,
        height,
        planes,
        strides: [stride, stride / 2, stride / 2],
        timecode_100ns: grid().start_of(slot) as i64,
        emit_fps: 30,
    })
}

/// Six cameras in full size, whose columns tell how much of them was decoded. They send until this is dropped.
pub struct Columns {
    sending: Arc<AtomicUsize>,
    is_over: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Columns {
    /// Only the first `sending` of them send at the beginning.
    pub fn start(ports: [SocketAddr; 6], sending: usize) -> Self {
        let sending = Arc::new(AtomicUsize::new(sending));
        let is_over = Arc::<AtomicBool>::default();
        let (now, ends) = (Arc::clone(&sending), Arc::clone(&is_over));
        let thread = thread::spawn(move || {
            let cameras = ports.map(|port| sender(port, 1));
            // One light column and three dark ones.
            let row = (0..1920).map(|x| if x % 4 == 0 { 200 } else { 40 });
            let columns = row.collect::<Vec<u8>>().repeat(1080);
            let colour = vec![128; columns.len() / 2];
            let mut ticks = Ticks::new(grid());
            while !ends.load(Ordering::Relaxed) {
                let slot = ticks.wait().slot;
                // Each of them twice or three times in a second. More of them leave nothing of a slow computer for
                // the views: those that do not come within a second begin anew, and then take even longer.
                let camera = (slot.0 / 2 % 6) as usize;
                if slot.0.is_multiple_of(2) && camera < now.load(Ordering::Relaxed) {
                    let planes = [&columns[..], &colour, &colour];
                    send_planes(&cameras[camera], slot, 1920, 1080, planes);
                }
            }
        });
        Self {
            sending,
            is_over,
            thread: Some(thread),
        }
    }

    pub fn send(&self, cameras: usize) {
        self.sending.store(cameras, Ordering::Relaxed);
    }

    /// Waits until only these are decoded in half of their size. In the previews every field has half of the width: two
    /// columns of a camera are one of its. The codec leaves other levels in the half that it decodes than two columns
    /// have together.
    pub fn until_small(&self, previews: &mut Taker, wanted: &[usize]) {
        const LONG: Duration = Duration::from_secs(20);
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
            let sending = self.sending.load(Ordering::Relaxed);
            if small == wanted && small.len() + whole.count() >= sending {
                return;
            }
            assert!(Instant::now() < end, "not {wanted:?}: {apart:?}");
        }
    }
}

impl Drop for Columns {
    fn drop(&mut self) {
        self.is_over.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The closed library takes NDI. It leaves no mark.
pub fn closed() -> Library {
    vs_engine::library(NdiLibrary::Sdk, "/nowhere/mark".into())
}

/// A strih with small pictures and with as many cameras as there are addresses.
pub fn config(cameras: &[SocketAddr], program: SocketAddr, card: Choice) -> Config {
    let camera = |(n, at): (usize, &SocketAddr)| {
        let id = format!("cam{}", n + 1);
        (id.as_str().into(), Origin::JpegXs(ReceiverConfig::new(*at)))
    };
    Config {
        setup: vs_desk::strih("test", "0.0.0"),
        cameras: cameras.iter().enumerate().map(camera).collect(),
        size: Size {
            width: WIDTH,
            height: HEIGHT,
        },
        card,
        patience: Duration::from_secs(20),
        // The slots of DELAY and a part of the next one.
        delay: Duration::from_millis(DELAY * 1000 / 30 + 10),
        program: link(program, 100),
        program_waits: 0,
        store: None,
        feeds: vs_engine::feeds(None, closed()),
        sharing: None,
        // Nobody answers there.
        clock: "http://127.0.0.1:1/status".into(),
        report: Duration::from_millis(500),
    }
}

/// The stream as it comes back: black pictures all the time, and a loud sound while it is not silenced.
struct Stream {
    has_no_sound: Arc<AtomicBool>,
    turn: u32,
}

impl Feed for Stream {
    fn next(&mut self, _: &str, layers: &mut Layers) -> anyhow::Result<Option<Fed>> {
        sleep(Duration::from_millis(10));
        self.turn += 1;
        if self.turn.is_multiple_of(2) && !self.has_no_sound.load(Ordering::Relaxed) {
            return Ok(Some(Fed::Sound(Sound::of(48_000, 1, &[1.0; 480]))));
        }
        let size = Size {
            width: WIDTH,
            height: HEIGHT,
        };
        let black = [0, 0, 0, 255].repeat(size.width as usize * size.height as usize);
        let layer = layers.make(size, Form::Rgba, WIDTH as usize * 4, &black)?;
        Ok(Some(Fed::Picture(layer, Ticks::now())))
    }

    fn leave(&mut self) {}
}

/// An engine whose stream is `sp-program`, and what silences it.
pub fn with_stream() -> (Engine, Arc<AtomicBool>) {
    let mut config = config(&[], free_port(), Choice::Software);
    let has_no_sound = Arc::<AtomicBool>::default();
    let switch = Arc::clone(&has_no_sound);
    config.feeds = Box::new(move |source| {
        let feed = Stream {
            has_no_sound: Arc::clone(&switch),
            turn: 0,
        };
        (source.id.as_str() == "sp-program").then(|| Box::new(feed) as Box<dyn Feed>)
    });
    let engine = Engine::start(config).unwrap();
    let mut settings = block_on(engine.link.settings()).unwrap();
    settings
        .addresses
        .retain(|at| at.id.as_str() == "sp-program");
    settings.addresses[0].address = "STREAM".into();
    settings.stream = Some(Some(StreamSetting {
        source: "sp-program".into(),
        status: "http://stream.example/api/status".into(),
    }));
    let outcome = block_on(engine.link.set_settings(settings));
    assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    (engine, has_no_sound)
}
