//! The icon as somebody at the strih has it: on a desktop of its own, with a bar that shows icons.

use std::collections::HashMap;
use std::fs::{self, Permissions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use pollster::block_on;
use tempfile::TempDir;
use vs_tray::*;
use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, SelectionNotifyEvent, WindowClass};
use x11rb::rust_connection::RustConnection;
use zbus::connection::Builder;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Proxy, Structure, Variant};

const LONG: Duration = Duration::from_secs(10);

fn status(state: State, health: Health, problems: &[&str]) -> Status {
    Status {
        version: "1.2.3".into(),
        state,
        health,
        problems: problems.iter().map(|text| text.to_string()).collect(),
    }
}

#[test]
fn one_line_says_how_vswitcher_is() {
    let words = |state, problems| words(&Some(status(state, Health::Warn, problems)));
    assert_eq!(words(State::On, &[]), "vswitcher 1.2.3 beží");
    assert_eq!(words(State::Off, &["x"]), "vswitcher je vypnutý");
    assert_eq!(words(State::On, &["Cam 1 mešká"]), "vswitcher: Cam 1 mešká");
    let more = words(State::On, &["Cam 1 mešká", "x", "y"]);
    assert_eq!(more, "vswitcher: Cam 1 mešká (a ešte 2)");
    assert_eq!(vs_tray::words(&None), "vswitcher neodpovedá");
}

#[test]
fn the_icon_has_a_point_when_something_is_wrong() {
    let colour = |state, health| colour(&Some(status(state, health, &[])));
    assert_eq!(colour(State::On, Health::Ok), None);
    let [warn, bad] = [Health::Warn, Health::Bad].map(|health| colour(State::On, health));
    let off = colour(State::Off, Health::Ok);
    assert!(warn.is_some() && bad.is_some() && off.is_some());
    assert!(warn != bad && bad != off && off != warn);
    assert_eq!(vs_tray::colour(&None), bad);

    let pixel = |point, x: u32, y: u32| {
        let icon = icon(point);
        assert_eq!(icon.len(), (SIZE * SIZE * 4) as usize);
        let at = ((y * SIZE + x) * 4) as usize;
        <[u8; 4]>::try_from(&icon[at..at + 4]).unwrap()
    };
    let clear = [0; 4];
    let point = Some([1, 2, 3]);
    // Preview, program, and what is under them.
    let [preview, program, under] = [(5, 8), (25, 8), (5, 23)].map(|(x, y)| pixel(None, x, y));
    assert!(preview[1] > preview[0] && program[0] > program[1] && under[3] == 255);
    assert_eq!([pixel(None, 0, 0), pixel(None, 16, 8)], [clear; 2]);
    assert_eq!(
        [pixel(None, 25, 23), pixel(point, 23, 23)],
        [under, [1, 2, 3, 255]]
    );
    assert_eq!([pixel(point, 5, 8), pixel(point, 5, 23)], [preview, under]);
    // Around the point is a gap.
    assert_eq!([pixel(point, 14, 23), pixel(point, 23, 14)], [clear; 2]);
}

#[test]
fn the_point_is_round_and_in_its_corner() {
    let icon = icon(Some([1, 2, 3]));
    let rows = icon.chunks(SIZE as usize * 4).map(|row| {
        let pixels = row.chunks(4).map(|pixel| match pixel {
            [1, 2, 3, 255] => 'o',
            [.., 255] => '#',
            _ => '.',
        });
        pixels.collect::<String>()
    });
    let expected = [
        "................................",
        "................................",
        "................................",
        "................................",
        "................................",
        "..#############..#############..",
        "..#############..#############..",
        "..#############..#############..",
        "..#############..#############..",
        "..#############..#############..",
        "..#############..#############..",
        "..#############..#############..",
        "..#############..#############..",
        "..#############..###......####..",
        "..#############..#..........##..",
        "..#############.....oooooo......",
        "..................oooooooooo....",
        ".................oooooooooooo...",
        "................oooooooooooooo..",
        "..############..oooooooooooooo..",
        "..###########..oooooooooooooooo.",
        "..###########..oooooooooooooooo.",
        "..###########..oooooooooooooooo.",
        "..###########..oooooooooooooooo.",
        "..###########..oooooooooooooooo.",
        "..###########..oooooooooooooooo.",
        "..############..oooooooooooooo..",
        "................oooooooooooooo..",
        ".................oooooooooooo...",
        "..................oooooooooo....",
        "....................oooooo......",
        "................................",
    ];
    let rows = rows.collect::<Vec<_>>();
    assert_eq!(rows, expected, "{rows:#?}");
}

#[test]
fn the_page_is_opened_in_firefox_also_when_its_folder_is_not_on_the_path() {
    let browser = |there: &'static str| {
        let is_there = move |program: &Path| program == Path::new(there);
        browser("/usr/bin:/bin".as_ref(), is_there)
    };
    let new_window: &[&str] = &["--new-window"];
    for firefox in ["/bin/firefox", "/snap/bin/firefox"] {
        assert_eq!(browser(firefox), (firefox.into(), new_window));
    }
    assert_eq!(browser("/usr/bin/xdg-open"), ("xdg-open".into(), &[][..]));
}

/// Ends with the test.
struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Process {
    /// Gives also its first line.
    fn start(command: &mut Command) -> (Self, String) {
        let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        out.read_line(&mut line).unwrap();
        thread::spawn(move || out.lines().for_each(drop));
        (Self(child), line.trim().into())
    }
}

/// The bar: it hears of each icon.
struct Bar(Sender<String>);

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Bar {
    fn register_status_notifier_item(
        &self,
        item: String,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) {
        // Some give only their path, and some only their name.
        let from = header.sender().unwrap();
        let path = if item.starts_with('/') {
            &item
        } else {
            "/StatusNotifierItem"
        };
        let _ = self.0.send(format!("{from}{path}"));
    }

    fn register_status_notifier_host(&self, _host: String) {}

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        Vec::new()
    }
}

/// A desktop with a bar and with the icon of a pretended vswitcher.
struct Desk {
    bus: Connection,
    icons: Receiver<String>,
    /// What the server says about vswitcher, or nothing when it is gone.
    says: Arc<Mutex<Option<String>>>,
    folder: TempDir,
    tray: Process,
    screen: String,
    _others: [Process; 2],
}

fn serve(says: Arc<Mutex<Option<String>>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    thread::spawn(move || {
        for connection in listener.incoming() {
            let mut connection = connection.unwrap();
            let mut asked = [0; 1024];
            let count = connection.read(&mut asked).unwrap();
            assert!(asked[..count].starts_with(b"GET /api/status HTTP/1.1\r\n"));
            if let Some(body) = says.lock().unwrap().as_ref() {
                let length = body.len();
                let head = "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-type: application/json";
                let _ = write!(
                    connection,
                    "{head}\r\ncontent-length: {length}\r\n\r\n{body}"
                );
            }
        }
    });
    address
}

impl Desk {
    /// The icon as systemd starts it.
    fn new(says: &str) -> Self {
        Self::with(says, "$$")
    }

    /// `started` is the process that systemd has started.
    fn with(says: &str, started: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let mut screen = Command::new("Xvfb");
        screen.args(["-displayfd", "1", "-noreset", "-nolisten", "tcp"]);
        let (desktop, number) = Process::start(screen.stderr(Stdio::null()));
        let screen = format!(":{number}");
        let mut daemon = Command::new("dbus-daemon");
        let (daemon, address) =
            Process::start(daemon.args(["--session", "--nofork", "--print-address"]));
        let (hears, icons) = channel();
        let bus = Builder::address(address.as_str())
            .serve_at("/StatusNotifierWatcher", Bar(hears))
            // Whoever is asked while it still connects to the bus never answers.
            .method_timeout(Duration::from_secs(1))
            .build();
        let bus = block_on(bus).unwrap();

        // They write down what they were started with.
        let program = |name: &str, does: &str| {
            let program = folder.path().join(name);
            let text = format!("#!/bin/sh\ncd \"$(dirname \"$0\")\"\n{does}\n");
            fs::write(&program, text).unwrap();
            fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
        };
        program("firefox", "echo \"$*\" > opened");
        let run = "echo \"$*\" > run\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"";
        program("systemd-run", run);
        let path = format!("{}:/usr/bin:/bin", folder.path().display());
        let says = Arc::new(Mutex::new(Some(says.to_owned())));
        let mut tray = Command::new("sh");
        let start = format!("SYSTEMD_EXEC_PID={started} exec \"$0\" \"$@\"");
        tray.args(["-c", &start])
            .arg(env!("CARGO_BIN_EXE_vswitcher-tray"))
            .args(["--server", &serve(Arc::clone(&says))])
            .args(["--url", "https://vswitcher.example/"])
            .env("PATH", path)
            .env("DISPLAY", &screen)
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env("XDG_RUNTIME_DIR", folder.path())
            // Without them it would start more programs on this bus.
            .envs([("NO_AT_BRIDGE", "1"), ("GIO_USE_VFS", "local")])
            .env_remove("WAYLAND_DISPLAY");
        let tray = Process(tray.spawn().unwrap());
        // The bar comes when the icon is on the bus. The library (0.5.93) never tells a bar of its icon when it
        // hears of the bar a moment before it has the bus itself.
        until("the icon is not on the bus", || is_there(&bus));
        block_on(bus.request_name("org.kde.StatusNotifierWatcher")).unwrap();
        Self {
            bus,
            icons,
            says,
            folder,
            tray,
            screen,
            _others: [desktop, daemon],
        }
    }

    /// The menu of the first icon that came to the bar, and the folder of its pictures.
    fn menu(&self) -> (Proxy<'static>, String) {
        let icon = self.icons.recv_timeout(LONG).expect("no icon came");
        let (name, path) = icon.split_at(icon.find('/').unwrap());
        let proxy = |path: String, interface| {
            let proxy = Proxy::new_owned(self.bus.clone(), name.to_owned(), path, interface);
            block_on(proxy).unwrap()
        };
        let item = proxy(path.into(), "org.kde.StatusNotifierItem");
        let menu: OwnedObjectPath = block_on(item.get_property("Menu")).unwrap();
        let pictures = block_on(item.get_property("IconThemePath")).unwrap();
        (proxy(menu.to_string(), "com.canonical.dbusmenu"), pictures)
    }

    /// What the browser was started with.
    fn opened(&self) -> String {
        let opened = self.folder.path().join("opened");
        until("nothing was opened", || {
            fs::read_to_string(&opened).is_ok_and(|with| with.ends_with('\n'))
        });
        fs::read_to_string(opened).unwrap()
    }

    /// What wrote down how it started the browser, if it did.
    fn run(&self) -> PathBuf {
        self.folder.path().join("run")
    }
}

/// Whether a program on the bus has an icon.
fn is_there(bus: &Connection) -> bool {
    let ask = |name: &str, path, interface, what| {
        let answer = bus.call_method(Some(name), path, Some(interface), what, &());
        block_on(answer).ok()
    };
    let bus = "org.freedesktop.DBus";
    let names = ask(bus, "/", bus, "ListNames").unwrap();
    let names: Vec<String> = names.body().deserialize().unwrap();
    names.iter().any(|name| {
        let path = "/org/ayatana/NotificationItem";
        let below = ask(
            name,
            path,
            "org.freedesktop.DBus.Introspectable",
            "Introspect",
        );
        below.is_some_and(|below| {
            let below: String = below.body().deserialize().unwrap();
            below.contains("<node name=")
        })
    })
}

/// The lines of the menu with their numbers.
fn lines(menu: &Proxy<'_>) -> Vec<(i32, String)> {
    type Line = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);
    let ask = (0i32, -1i32, Vec::<&str>::new());
    let (_, (_, _, all)): (u32, Line) = block_on(menu.call("GetLayout", &ask)).unwrap();
    let line = |line: OwnedVariant| {
        let line: Line = Structure::try_from(line).unwrap().try_into().unwrap();
        let label = line
            .1
            .get("label")
            .map(|label| String::try_from(label.clone()).unwrap());
        (line.0, label.unwrap_or_default())
    };
    all.into_iter().map(line).collect()
}

fn click(menu: &Proxy<'_>, label: &str) {
    let all = lines(menu);
    let line = all.iter().find(|line| line.1 == label);
    let (number, _) = line.unwrap_or_else(|| panic!("{label} is not in {all:?}"));
    let event = (*number, "clicked", Variant::from(0i32), 0u32);
    block_on(menu.call::<_, _, ()>("Event", &event)).unwrap();
}

/// What another program on this desktop would paste.
fn copied(screen: &str) -> Option<String> {
    let (x, screen) = RustConnection::connect(Some(screen)).unwrap();
    let root = x.setup().roots[screen].root;
    let atom = |name: &str| {
        let asked = x.intern_atom(false, name.as_bytes()).unwrap();
        asked.reply().unwrap().atom
    };
    let window = x.generate_id().unwrap();
    let kind = WindowClass::INPUT_OUTPUT;
    let nothing = CreateWindowAux::new();
    x.create_window(0, window, root, 0, 0, 1, 1, 0, kind, 0, &nothing)
        .unwrap();
    let (clipboard, text) = (atom("CLIPBOARD"), atom("UTF8_STRING"));
    x.convert_selection(window, clipboard, text, text, x11rb::CURRENT_TIME)
        .unwrap();
    x.flush().unwrap();
    let Event::SelectionNotify(SelectionNotifyEvent { property, .. }) = x.wait_for_event().unwrap()
    else {
        return None;
    };
    let answer = x.get_property(true, window, property, text, 0, 1000);
    // Without a property there is nothing to paste.
    let answer = answer.ok()?.reply().ok()?;
    String::from_utf8(answer.value).ok()
}

/// Waits until it is so.
fn until(what: &str, mut is: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is() {
        assert!(start.elapsed() < LONG, "{what}");
        thread::sleep(Duration::from_millis(50));
    }
}

const WELL: &str =
    r#"{"app":"vswitcher","version":"1.2.3","health":"ok","problems":[],"state":"on","links":[]}"#;

#[test]
fn its_menu_says_how_vswitcher_is_and_opens_the_page() {
    let mut desk = Desk::new(WELL);
    let (menu, pictures) = desk.menu();
    let own = desk.folder.path().join("vswitcher-tray");
    assert_eq!(Path::new(&pictures), own, "other icons have the usual one");
    // For a moment the menu has no lines.
    let first = |wanted: &str| {
        let is = || lines(&menu).first().is_some_and(|line| line.1 == wanted);
        until(wanted, is);
    };
    first("vswitcher 1.2.3 beží");
    let labels: Vec<_> = lines(&menu).into_iter().map(|line| line.1).collect();
    let expected = [
        "vswitcher 1.2.3 beží",
        "",
        "Otvoriť vswitcher",
        "Kopírovať adresu",
        "",
        "Skryť ikonu (vswitcher beží ďalej)",
    ];
    assert_eq!(labels, expected);

    *desk.says.lock().unwrap() = Some(WELL.replace("\"on\"", "\"off\""));
    first("vswitcher je vypnutý");
    *desk.says.lock().unwrap() = None;
    first("vswitcher neodpovedá");

    // There is no place for the picture for a while.
    fs::remove_dir_all(&own).unwrap();
    fs::write(&own, "").unwrap();
    *desk.says.lock().unwrap() = Some(WELL.replace("[],\"state", "[\"A & B mešká\"],\"state"));
    first("vswitcher: A & B mešká");
    fs::remove_file(&own).unwrap();
    until("the picture did not come", || {
        fs::read_dir(&own).is_ok_and(|all| all.count() == 1)
    });

    click(&menu, "Otvoriť vswitcher");
    assert_eq!(desk.opened(), "--new-window https://vswitcher.example/\n");
    let run = fs::read_to_string(desk.run()).unwrap();
    assert!(run.starts_with("--user --scope "), "it ends with the icon");

    click(&menu, "Kopírovať adresu");
    until("nothing was copied", || {
        copied(&desk.screen).as_deref() == Some("https://vswitcher.example/")
    });

    click(&menu, "Skryť ikonu (vswitcher beží ďalej)");
    until("it did not end", || {
        desk.tray.0.try_wait().unwrap().is_some()
    });
    assert!(desk.tray.0.wait().unwrap().success());
}

/// Whoever starts it in a terminal has the number of the terminal's process there.
#[test]
fn started_by_hand_it_opens_the_page_itself() {
    let desk = Desk::with(WELL, "1");
    let (menu, _) = desk.menu();
    click(&menu, "Otvoriť vswitcher");
    assert_eq!(desk.opened(), "--new-window https://vswitcher.example/\n");
    assert!(!desk.run().exists());
}
