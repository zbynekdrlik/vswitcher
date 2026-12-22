//! The way of a picture from the engine to an output over a real card.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use card_share::ShareName;
use tempfile::TempDir;
use vs_api::{Show, State, ViewId};
use vs_core::Switcher;
use vs_engine::{Gallery, Mixing, Moment};
use vs_feed::{Follower, Turn};
use vs_gpu::{Choice, Kept, Plan, Setup, Size};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};
use x11rb::rust_connection::RustConnection;

use crate::screen::Screen;
use crate::stage::Stage;

const PICTURE: Size = Size {
    width: 64,
    height: 36,
};
const LONG: Duration = Duration::from_secs(20);
const SLOT: Duration = Duration::from_millis(20);
const WHITE: [u8; 3] = [255; 3];
const BLACK: [u8; 3] = [0; 3];
const WIDTH: u32 = 320;
const HEIGHT: u32 = 180;

struct Engine {
    mixing: Mixing,
    gallery: Gallery,
    frame: u64,
}

impl Engine {
    fn start(share: &TempDir) -> Self {
        let setup = Setup {
            choice: Choice::Best,
            size: PICTURE,
            pictures: 24,
            slots: 1,
        };
        let mixing = Mixing::start(setup, LONG, LONG).unwrap();
        assert!(mixing.has_card(), "this test needs a card");
        let gallery = Gallery::start(mixing.shelf(), LONG, Some(share.path().into())).unwrap();
        Self {
            mixing,
            gallery,
            frame: 0,
        }
    }

    fn white(&self) -> Kept {
        let mut bytes = vec![128; PICTURE.bytes()];
        bytes[..PICTURE.bytes() / 2].fill(235);
        let picture = PICTURE.split(&bytes).unwrap();
        self.mixing.shelf().keep(&picture).unwrap()
    }

    fn show(&mut self, state: &State) {
        self.frame += 1;
        self.gallery.show(Moment {
            frame: self.frame,
            grid_ns: self.frame as i64,
            state: Arc::new(state.clone()),
            program: Plan::cut(self.white()),
            shown: Vec::new(),
            has_card: true,
        });
    }
}

/// A strih with one output. Its multiview is empty, so it is black.
fn state(show: Show) -> State {
    let mut setup = vs_desk::strih("test", "0.0.0");
    setup.outputs.insert("HDMI-1".into(), show);
    let mut state = Switcher::new(setup).unwrap().state();
    let multiview = state.views.get_mut(&ViewId::Multiview).unwrap();
    multiview.areas.clear();
    (multiview.width, multiview.height) = (WIDTH, HEIGHT);
    state
}

/// Where the output shows its pictures instead of a connector.
struct Desktop {
    x: RustConnection,
    root: u32,
    server: Child,
}

impl Desktop {
    fn new() -> Self {
        let mut server = Command::new("Xvfb")
            .args(["-displayfd", "1", "-nolisten", "tcp"])
            .args(["-screen", "0", &format!("{WIDTH}x{HEIGHT}x24")])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the package xvfb is needed");
        let mut number = String::new();
        let mut lines = BufReader::new(server.stdout.take().unwrap());
        lines.read_line(&mut number).unwrap();
        let name = format!(":{}", number.trim());
        // SAFETY: this is the only test of the process, and it has no other thread yet.
        unsafe { std::env::set_var("DISPLAY", &name) };
        let (x, screen) = x11rb::connect(Some(&name)).unwrap();
        let root = x.setup().roots[screen].root;
        Self { x, root, server }
    }

    /// Blue, green and red in the corners.
    fn corners(&self) -> [[u8; 3]; 2] {
        let format = ImageFormat::Z_PIXMAP;
        [(0, 0), (WIDTH - 1, HEIGHT - 1)].map(|(x, y)| {
            let pixel = (self.x).get_image(format, self.root, x as i16, y as i16, 1, 1, !0);
            pixel.unwrap().reply().unwrap().data[..3]
                .try_into()
                .unwrap()
        })
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

#[test]
fn the_screen_shows_what_is_chosen_for_it() {
    let desktop = Desktop::new();
    let share = TempDir::new().unwrap();
    let mut engine = Engine::start(&share);
    let mut stage = Stage::new(Screen::desktop(WIDTH, HEIGHT)).unwrap();
    let card = stage.sharing().unwrap();
    let name = ShareName::under(share.path(), "vswitcher/hdmi-1").unwrap();
    let mut follower = Follower::new(name);
    let mut next = |stage: &mut Stage| {
        stage.prepare().unwrap();
        let turn = follower.turn(&card, SLOT, |offered| stage.draw(offered));
        if turn == Turn::New(()) {
            stage.present().unwrap();
        }
        turn
    };

    // The multiview has another size than the program. The screen shows the last picture until the new one is
    // there.
    let shows = [(Show::Program, WHITE), (Show::Multiview, BLACK)];
    for (show, color) in shows.into_iter().cycle().take(5) {
        let state = state(show);
        let end = Instant::now() + LONG;
        while desktop.corners() != [color; 2] {
            assert!(Instant::now() < end, "never {show:?}");
            engine.show(&state);
            assert_ne!(next(&mut stage), Turn::Gone, "before {show:?}");
        }
    }

    // Nobody draws any more.
    let start = Instant::now();
    while next(&mut stage) != Turn::Gone {
        assert_eq!(desktop.corners(), [WHITE; 2]);
        assert!(start.elapsed() < LONG, "the last picture stays for ever");
    }
    stage.black().unwrap();
    while desktop.corners() != [BLACK; 2] {
        assert!(start.elapsed() < LONG, "it is never black");
    }
}
