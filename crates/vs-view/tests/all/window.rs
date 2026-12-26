//! The operator's screen as the operator has it: a real window on a screen of its own (Xvfb), a real mouse
//! and keyboard, and the real server.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use jiff::ZonedDateTime;
use vs_api::{CgPhase, SourceId, State, ViewId};
use vs_hand::Action;
use vs_look::{Rect, colour, spots};
use vs_sim::Strih;
use vs_view::{Bar, Shown};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    ClientMessageEvent, ConfigureWindowAux, ConnectionExt, EventMask, ImageFormat, InputFocus,
    Window,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

const LONG: Duration = Duration::from_secs(30);
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;

// What X calls a press and a release.
const KEY: [u8; 2] = [2, 3];
const BUTTON: [u8; 2] = [4, 5];
const MOTION: u8 = 6;

// Keys by their place on the keyboard.
const ESCAPE: u8 = 9;
const DIGIT_1: u8 = 10;
const ENTER: u8 = 36;
const CONTROL: u8 = 37;
const LETTER_S: u8 = 39;
const SHIFT: u8 = 50;
const LETTER_M: u8 = 58;
const SPACE: u8 = 65;

fn until<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + LONG;
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(Instant::now() < end, "never {what}");
        sleep(Duration::from_millis(20));
    }
}

/// Ends the process with the test.
struct Process(Child);

impl Process {
    fn signal(&self, name: &str) {
        let process = self.0.id().to_string();
        let sent = Command::new("kill").args(["-s", name, &process]).status();
        assert!(sent.unwrap().success());
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Screen {
    x: RustConnection,
    root: Window,
    name: String,
    _server: Process,
}

impl Screen {
    fn new() -> Self {
        let size = format!("{WIDTH}x{HEIGHT}x24");
        let mut server = Command::new("Xvfb")
            .args(["-displayfd", "1", "-nolisten", "tcp", "-screen", "0", &size])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the package xvfb is needed");
        let mut number = String::new();
        let mut lines = BufReader::new(server.stdout.take().unwrap());
        lines.read_line(&mut number).unwrap();
        let name = format!(":{}", number.trim());
        let (x, screen) = x11rb::connect(Some(&name)).unwrap();
        let root = x.setup().roots[screen].root;
        Self {
            x,
            root,
            name,
            _server: Process(server),
        }
    }

    /// Starts the program on this screen.
    fn run(&self, server: &str, more: &[&str]) -> Process {
        let program = Command::new(env!("CARGO_BIN_EXE_vswitcher-view"))
            .args(["--server", server])
            .args(more)
            .env("DISPLAY", &self.name)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        Process(program.unwrap())
    }

    /// Starts it in a window as big as the screen, and gives it the keyboard.
    fn open(&self, server: &str) -> (Process, Window) {
        let size = format!("{WIDTH}x{HEIGHT}");
        let program = self.run(server, &["--card", "llvmpipe", "--size", &size]);
        let window = self.window();
        self.focus(window);
        (program, window)
    }

    /// Gives the keyboard to a window.
    fn focus(&self, window: Window) {
        let given = self.x.set_input_focus(InputFocus::PARENT, window, 0u32);
        given.unwrap().check().unwrap();
    }

    /// The window that is seen.
    fn window(&self) -> Window {
        until("a window", || {
            let tree = self.x.query_tree(self.root).unwrap().reply().unwrap();
            tree.children.into_iter().find(|window| {
                let about = self.x.get_window_attributes(*window).unwrap().reply();
                about.is_ok_and(|a| a.map_state == 2.into())
            })
        })
    }

    /// Blue, green, red and nothing, row by row.
    fn picture(&self, x: u32, y: u32, width: u32, height: u32) -> Vec<u8> {
        let [x, y] = [x, y].map(|at| at as i16);
        let [width, height] = [width, height].map(|size| size as u16);
        let format = ImageFormat::Z_PIXMAP;
        let picture = (self.x).get_image(format, self.root, x, y, width, height, !0);
        picture.unwrap().reply().unwrap().data
    }

    fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let bytes = self.picture(x, y, 1, 1);
        [bytes[2], bytes[1], bytes[0], 255]
    }

    /// Closes the window as its cross does, waits for the end and gives what the program said.
    fn end(&self, program: Process, window: Window) -> String {
        let atom = |name: &str| {
            let atom = self.x.intern_atom(false, name.as_bytes()).unwrap();
            atom.reply().unwrap().atom
        };
        let close = [atom("WM_DELETE_WINDOW"), 0, 0, 0, 0];
        let close = ClientMessageEvent::new(32, window, atom("WM_PROTOCOLS"), close);
        (self.x.send_event(false, window, EventMask::NO_EVENT, close)).unwrap();
        self.x.flush().unwrap();
        let (code, said) = end(program);
        assert_eq!(code, Some(0), "{said}");
        said
    }

    fn see(&self, what: &str, x: u32, y: u32, colour: [u8; 4]) {
        let end = Instant::now() + LONG;
        loop {
            let seen = self.pixel(x, y);
            if seen == colour {
                return;
            }
            assert!(Instant::now() < end, "never {what}: {seen:?} at {x}, {y}");
            sleep(Duration::from_millis(20));
        }
    }

    fn fake(&self, kind: u8, detail: u8, x: u32, y: u32) {
        (self.x)
            .xtest_fake_input(kind, detail, 0, self.root, x as i16, y as i16, 0)
            .unwrap()
            .check()
            .unwrap();
    }

    fn click(&self, (x, y): (u32, u32)) {
        self.fake(MOTION, 0, x, y);
        for kind in BUTTON {
            self.fake(kind, 1, 0, 0);
        }
    }

    fn key(&self, code: u8) {
        for kind in KEY {
            self.fake(kind, code, 0, 0);
        }
    }
}

/// The field of the multiview that always shows this, in the window.
fn field(state: &State, source: &str) -> Rect {
    let layout = &state.views[&ViewId::Multiview];
    // 2560 x 1440 in 1280 x 720.
    let spots = spots(layout);
    let spot = spots.iter().find(|s| s.source == Some(source.into()));
    let spot = spot.unwrap();
    let [x, y, width, height] = [spot.x, spot.y, spot.width, spot.height].map(|at| at / 2);
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn middle(place: Rect) -> (u32, u32) {
    (place.x + place.width / 2, place.y + place.height / 2)
}

fn button(state: &State, action: Action) -> (u32, u32) {
    let shown = Shown {
        state: Some(state),
        has_view: false,
        is_choosing: false,
        notice: None,
        now: &ZonedDateTime::now(),
    };
    let bar = Bar::new(WIDTH, WIDTH / 16, &shown);
    let button = bar.buttons.iter().find(|b| b.action == action).unwrap();
    let (x, y) = middle(button.place);
    (x, y + HEIGHT - WIDTH / 16)
}

#[test]
fn the_operator_cuts_with_the_mouse_and_the_keyboard() {
    let strih = Strih::start("127.0.0.1:0");
    let screen = Screen::new();
    let (program, window) = screen.open(&strih.address);
    let first = strih.state();
    let place = |source| field(&first, source);
    // The frame of a field, on its left side.
    let see = |source, what: &str, colour| {
        let Rect { x, y, height, .. } = place(source);
        screen.see(&format!("{source} {what}"), x + 1, y + height / 2, colour);
    };
    let on_air = |program: &str, preview: &str| {
        until(
            &format!("{program} in program, {preview} in preview"),
            || {
                let state = strih.state();
                let now = (state.program.as_str(), state.preview.as_str());
                (now == (program, preview)).then_some(())
            },
        );
    };
    see("program", "is framed", colour::PROGRAM);
    see("preview", "is framed", colour::PREVIEW);
    see("cam1", "is on air", colour::PROGRAM);
    see("cam3", "is not used", colour::EDGE);

    screen.click(middle(place("cam3")));
    on_air("cam1", "cam3");
    see("cam3", "is in preview", colour::PREVIEW);

    // Clicks that wait while a slow computer draws are not taken for a double click, so it may need more.
    let twice = middle(place("cam5"));
    until("a double click", || {
        screen.click(twice);
        screen.click(twice);
        let end = Instant::now() + Duration::from_secs(1);
        while strih.state().program.as_str() != "cam5" && Instant::now() < end {
            sleep(Duration::from_millis(20));
        }
        (strih.state().program.as_str() == "cam5").then_some(())
    });
    on_air("cam5", "cam1");
    see("cam5", "is on air", colour::PROGRAM);
    see("cam1", "is in preview", colour::PREVIEW);
    see("cam3", "is not used any more", colour::EDGE);

    // The buttons.
    let take = |kind| button(&first, Action::Take(kind));
    screen.click(take(vs_api::TransitionKind::Cut));
    on_air("cam1", "cam5");
    screen.click(take(vs_api::TransitionKind::Fade));
    on_air("cam5", "cam1");
    until("the end of the fade", || {
        (!strih.state().transition.active).then_some(())
    });
    screen.click(button(&first, Action::Cg(SourceId::from("presenter"))));
    let phase = |layer| strih.state().cg[&layer].state;
    until("CG", || {
        (phase(SourceId::from("presenter")) == CgPhase::On).then_some(())
    });

    // The keyboard. A key that is held cuts once.
    screen.key(DIGIT_1 + 6);
    on_air("cam5", "cam7");
    screen.fake(KEY[0], SHIFT, 0, 0);
    screen.key(DIGIT_1 + 1);
    screen.fake(KEY[1], SHIFT, 0, 0);
    on_air("cam2", "cam5");
    let before = strih.state().rev;
    screen.fake(KEY[0], SPACE, 0, 0);
    on_air("cam5", "cam2");
    sleep(Duration::from_millis(1500));
    screen.fake(KEY[1], SPACE, 0, 0);
    screen.key(DIGIT_1);
    on_air("cam5", "cam1");
    assert_eq!(strih.state().rev, before + 2);
    screen.key(ENTER);
    on_air("cam1", "cam5");
    screen.key(LETTER_S);
    until("the other CG", || {
        (phase(SourceId::from("sp-program")) == CgPhase::On).then_some(())
    });

    // A camera for Moderatori, and the same after a change of mind.
    screen.key(LETTER_M);
    let (x, y) = button(&first, Action::ChooseModeratori);
    screen.see("that a camera is awaited", x, y + 25, colour::ACCENT);
    screen.click(middle(place("cam6")));
    until("another camera in Moderatori", || {
        (strih.state().moderatori.camera.as_str() == "cam6").then_some(())
    });
    screen.see("that it is over", x, y + 25, colour::BUTTON);
    screen.key(LETTER_M);
    screen.see("that a camera is awaited", x, y + 25, colour::ACCENT);
    screen.key(ESCAPE);
    screen.see("that it is over", x, y + 25, colour::BUTTON);
    screen.click(middle(place("cam4")));
    on_air("cam1", "cam4");
    assert_eq!(strih.state().moderatori.camera.as_str(), "cam6");
    screen.end(program, window);
}

/// A menu that is closed with Enter, or a click into the window while a key is down.
#[test]
fn only_keys_that_are_pressed_for_it_do_something() {
    let strih = Strih::start("127.0.0.1:0");
    let screen = Screen::new();
    let (program, window) = screen.open(&strih.address);
    let Rect { x, y, height, .. } = field(&strih.state(), "cam1");
    screen.see("a camera on air", x + 1, y + height / 2, colour::PROGRAM);
    let preview = |camera: u8, name: &str| {
        screen.key(DIGIT_1 + camera - 1);
        until(&format!("{name} in preview"), || {
            (strih.state().preview.as_str() == name).then_some(())
        });
    };
    preview(3, "cam3");
    let before = strih.state().rev;
    screen.focus(screen.root);
    screen.fake(KEY[0], SPACE, 0, 0);
    screen.focus(window);
    // X repeats a key that is held after 0.7 s.
    sleep(Duration::from_millis(1500));
    screen.fake(KEY[1], SPACE, 0, 0);
    // These belong to the desktop.
    screen.fake(KEY[0], CONTROL, 0, 0);
    screen.key(LETTER_S);
    screen.key(SPACE);
    screen.fake(KEY[1], CONTROL, 0, 0);
    preview(4, "cam4");
    assert_eq!(strih.state().rev, before + 1);
    // And now it is meant.
    let cut_to = |name: &str| {
        until(&format!("a cut to {name}"), || {
            (strih.state().program.as_str() == name).then_some(())
        });
    };
    screen.key(SPACE);
    cut_to("cam4");
    // Another window gets the release, before this one knows that it has lost the keyboard.
    screen.fake(KEY[0], SPACE, 0, 0);
    cut_to("cam1");
    program.signal("STOP");
    screen.focus(screen.root);
    screen.fake(KEY[1], SPACE, 0, 0);
    screen.focus(window);
    program.signal("CONT");
    // After this click it surely has the keyboard again.
    screen.click(middle(field(&strih.state(), "cam6")));
    until("cam6 in preview", || {
        (strih.state().preview.as_str() == "cam6").then_some(())
    });
    screen.key(SPACE);
    cut_to("cam6");
    screen.end(program, window);
}

#[test]
fn it_shows_nothing_that_may_not_be_true() {
    let strih = Strih::start("127.0.0.1:0");
    let address = strih.address.clone();
    let screen = Screen::new();
    let (program, window) = screen.open(&address);
    let Rect { x, y, height, .. } = field(&strih.state(), "cam1");
    let frame = (x + 1, y + height / 2);
    screen.see("a camera on air", frame.0, frame.1, colour::PROGRAM);
    let (red_x, red_y) = button(&strih.state(), Action::Take(vs_api::TransitionKind::Cut));
    screen.see("the button for a cut", red_x, red_y + 25, colour::PROGRAM);

    drop(strih);
    screen.see("the end of it", frame.0, frame.1, [0, 0, 0, 255]);
    screen.see("the bar without buttons", red_x, red_y + 25, colour::PANEL);
    // A click goes nowhere now, and not to vswitcher when it is there again.
    screen.click((red_x, red_y));

    let strih = Strih::start(&address);
    screen.see("it again", frame.0, frame.1, colour::PROGRAM);
    assert_eq!(strih.state().program.as_str(), "cam1");

    // A smaller window: 640 x 400, with everything half as big.
    let half = ConfigureWindowAux::new().width(640).height(400);
    screen.x.configure_window(window, &half).unwrap();
    screen.x.flush().unwrap();
    screen.see("a smaller view", frame.0 / 2, frame.1 / 2, colour::PROGRAM);
    screen.see("a smaller bar", red_x / 2, red_y / 2 + 12, colour::PROGRAM);
    screen.click((red_x / 2, red_y / 2));
    until("a cut in the smaller window", || {
        (strih.state().program.as_str() == "cam2").then_some(())
    });
    // Too small for anything, and back again. A click on what nobody sees does nothing.
    let before = strih.state().rev;
    for (width, height) in [(12, 100), (100, 3), (1280, 40), (640, 400)] {
        let size = ConfigureWindowAux::new().width(width).height(height);
        screen.x.configure_window(window, &size).unwrap();
        screen.x.flush().unwrap();
        sleep(Duration::from_millis(300));
        if height == 40 {
            // The button for a cut, where the smaller bar had it.
            screen.click((red_x / 2, (red_y - (HEIGHT - WIDTH / 16)) / 2));
            sleep(Duration::from_millis(300));
        }
    }
    assert_eq!(strih.state().rev, before);
    screen.see("the bar again", red_x / 2, red_y / 2 + 12, colour::PROGRAM);
    screen.end(program, window);
}

/// The bar as it has to be now, and whether the screen shows the same in the place of this text.
fn says(screen: &Screen, shown: &Shown, text: usize) -> bool {
    let bar = Bar::new(WIDTH, WIDTH / 16, shown);
    let Rect {
        x,
        y,
        width,
        height,
    } = *bar.places().nth(bar.buttons.len() + text).unwrap();
    let painted = bar.paint();
    let seen = screen.picture(x, y + HEIGHT - WIDTH / 16, width, height);
    let row = |y: u32| ((y * WIDTH + x) * 4) as usize..((y * WIDTH + x + width) * 4) as usize;
    let wanted = (y..y + height).flat_map(|y| painted[row(y)].chunks(4));
    // X gives blue, green, red and nothing.
    seen.chunks(4)
        .zip(wanted)
        .all(|(s, w)| [s[2], s[1], s[0]] == w[..3])
}

/// The places of the clock and of the last text among the texts of the bar.
const CLOCK: usize = 7;
const NEWS: usize = 9;

#[test]
fn it_says_for_a_while_what_went_wrong() {
    let strih = Strih::start("127.0.0.1:0");
    let screen = Screen::new();
    let (program, window) = screen.open(&strih.address);
    let now = ZonedDateTime::now();
    let news = |notice| {
        let state = strih.state();
        let shown = Shown {
            state: Some(&state),
            // The strih of the tests has no pictures.
            has_view: false,
            is_choosing: false,
            notice,
            now: &now,
        };
        says(&screen, &shown, NEWS)
    };
    until("a bar without news", || news(None).then_some(()));
    strih.set_signal("cam2", vs_api::Signal::Lost);
    screen.key(SPACE);
    until("the warning", || {
        news(Some("Zdroj v programe nemá obraz")).then_some(())
    });
    let start = Instant::now();
    until("the end of the warning", || news(None).then_some(()));
    let time = start.elapsed().as_secs_f32();
    assert!((2.0..8.0).contains(&time), "{time}");
    screen.end(program, window);
}

#[test]
fn its_clock_goes_on_by_itself() {
    let strih = Strih::start("127.0.0.1:0");
    let screen = Screen::new();
    let (program, window) = screen.open(&strih.address);
    let state = strih.state();
    let mut seconds = BTreeSet::new();
    until("three different seconds", || {
        let now = ZonedDateTime::now();
        // What is on the screen may be a little older.
        let shown = (0..3).find_map(|ago| {
            let then = &now - jiff::SignedDuration::from_secs(ago);
            let shown = Shown {
                state: Some(&state),
                has_view: false,
                is_choosing: false,
                notice: None,
                now: &then,
            };
            says(&screen, &shown, CLOCK).then(|| then.timestamp().as_second())
        });
        seconds.extend(shown);
        (seconds.len() >= 3).then_some(())
    });
    screen.end(program, window);
}

#[test]
fn it_says_once_that_there_is_no_connection() {
    let screen = Screen::new();
    let (program, window) = screen.open("127.0.0.1:1");
    // It tries more often than once a second.
    sleep(Duration::from_secs(4));
    let said = screen.end(program, window);
    assert_eq!(
        said.matches("no connection to vswitcher").count(),
        1,
        "{said}"
    );
}

/// Waits for the end of the program and gives what it said.
fn end(mut program: Process) -> (Option<i32>, String) {
    let mut said = String::new();
    let mut out = program.0.stdout.take().unwrap();
    let mut err = program.0.stderr.take().unwrap();
    out.read_to_string(&mut said).unwrap();
    err.read_to_string(&mut said).unwrap();
    (program.0.wait().unwrap().code(), said)
}

#[test]
fn it_ends_when_its_window_is_closed() {
    let strih = Strih::start("127.0.0.1:0");
    let screen = Screen::new();
    let (program, window) = screen.open(&strih.address);
    let said = screen.end(program, window);
    assert!(said.contains("the window was closed"), "{said}");
}

#[test]
fn it_says_why_it_cannot_start() {
    let screen = Screen::new();
    for (more, why) in [
        (["--card", "no such card"], "no card \"no such card\""),
        (["--screen", "HDMI-9"], "there is no screen HDMI-9"),
        (["--size", "big"], "a size is like 1280x800"),
    ] {
        let (code, said) = end(screen.run("127.0.0.1:1", &more));
        assert!(code.is_some_and(|code| code != 0), "{more:?}: {code:?}");
        assert!(said.contains(why), "{more:?}: {said}");
    }
}

#[test]
fn it_takes_the_whole_screen_that_is_named() {
    let strih = Strih::start("127.0.0.1:0");
    let screen = Screen::new();
    // The only screen of Xvfb.
    let more = ["--card", "llvmpipe", "--screen", "screen"];
    let _program = screen.run(&strih.address, &more);
    let window = screen.window();
    until("the whole screen", || {
        let size = screen.x.get_geometry(window).unwrap().reply().unwrap();
        let size = (u32::from(size.width), u32::from(size.height));
        (size == (WIDTH, HEIGHT)).then_some(())
    });
}
