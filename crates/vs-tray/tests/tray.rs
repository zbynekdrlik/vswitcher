//! The icon as somebody at the strih has it: on a desktop of its own, with a bar that shows icons.

use std::collections::HashMap;
use std::fs::{self, Permissions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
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
use zbus::proxy::{self, CacheProperties};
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

    let point = Some([1, 2, 3]);
    // Preview, program, and what is under them.
    let [preview, program, under] = [(5, 8), (25, 8), (5, 23)].map(|(x, y)| pixel(None, x, y));
    let [Some(green), Some(red), Some(_)] = [preview, program, under] else {
        panic!("a part of the picture is not there");
    };
    assert!(green[1] > green[0] && red[0] > red[1]);
    assert_eq!([pixel(None, 0, 0), pixel(None, 16, 8)], [None; 2]);
    assert_eq!([pixel(None, 25, 23), pixel(point, 23, 23)], [under, point]);
    assert_eq!([pixel(point, 5, 8), pixel(point, 5, 23)], [preview, under]);
    // Around the point is a gap.
    assert_eq!([pixel(point, 14, 23), pixel(point, 23, 14)], [None; 2]);
    assert!(picture(point) != picture(None) && picture(point) == picture(point));
}

#[test]
fn the_point_is_round_and_in_its_corner() {
    let rows = (0..SIZE).map(|y| {
        let pixels = (0..SIZE).map(|x| match pixel(Some([1, 2, 3]), x, y) {
            Some([1, 2, 3]) => 'o',
            Some(_) => '#',
            None => '.',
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

    /// How it ended, which it has to do by itself.
    fn ended(&mut self) -> ExitStatus {
        until("it did not end", || self.0.try_wait().unwrap().is_some());
        self.0.wait().unwrap()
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
    /// Of the bus, and of the pretended vswitcher.
    addresses: [String; 2],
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

/// The icon on this desktop.
fn start(screen: &str, [bus, vswitcher]: &[String; 2], folder: &Path) -> Process {
    let mut tray = Command::new(env!("CARGO_BIN_EXE_vswitcher-tray"));
    tray.args(["--server", vswitcher])
        .args(["--url", "https://vswitcher.example/"])
        .env("PATH", format!("{}:/usr/bin:/bin", folder.display()))
        .env("DISPLAY", screen)
        .env("DBUS_SESSION_BUS_ADDRESS", bus)
        .env("XDG_RUNTIME_DIR", folder)
        // Without them it would start more programs on this bus.
        .envs([("NO_AT_BRIDGE", "1"), ("GIO_USE_VFS", "local")])
        .env_remove("WAYLAND_DISPLAY");
    Process(tray.spawn().unwrap())
}

impl Desk {
    fn new(says: &str) -> Self {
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
            // The icon answers on the thread that draws, which may be busy for a while.
            .method_timeout(LONG)
            .build();
        let bus = block_on(bus).unwrap();
        // Whoever is asked while it still connects to the bus never answers.
        let search = Builder::address(address.as_str()).method_timeout(Duration::from_secs(1));
        let search = block_on(search.build()).unwrap();

        // It writes down what it was started with.
        let firefox = folder.path().join("firefox");
        fs::write(&firefox, "#!/bin/sh\necho \"$*\" > \"$0.opened\"\n").unwrap();
        fs::set_permissions(&firefox, Permissions::from_mode(0o755)).unwrap();
        let says = Arc::new(Mutex::new(Some(says.to_owned())));
        let addresses = [address, serve(Arc::clone(&says))];
        let tray = start(&screen, &addresses, folder.path());
        // The bar comes when the icon is on the bus. The library (0.5.93) never tells a bar of its icon when it
        // hears of the bar a moment before it has the bus itself.
        until("the icon is not on the bus", || is_there(&search));
        block_on(bus.request_name("org.kde.StatusNotifierWatcher")).unwrap();
        Self {
            bus,
            icons,
            says,
            folder,
            tray,
            screen,
            addresses,
            _others: [desktop, daemon],
        }
    }

    /// The first icon that came to the bar, and its menu.
    fn icon(&self) -> [Proxy<'static>; 2] {
        let icon = self.icons.recv_timeout(LONG).expect("no icon came");
        let (name, path) = icon.split_at(icon.find('/').unwrap());
        let proxy = |path: String, interface: &'static str| {
            let proxy = proxy::Builder::new(&self.bus)
                .destination(name.to_owned())
                .path(path)
                .interface(interface)
                // It is asked each time, as it is then.
                .cache_properties(CacheProperties::No);
            block_on(proxy.build()).unwrap()
        };
        let item: Proxy = proxy(path.into(), "org.kde.StatusNotifierItem");
        let menu: OwnedObjectPath = block_on(item.get_property("Menu")).unwrap();
        let menu = proxy(menu.to_string(), "com.canonical.dbusmenu");
        [item, menu]
    }

    /// What the browser was started with.
    fn opened(&self) -> String {
        let opened = self.folder.path().join("firefox.opened");
        until("nothing was opened", || {
            fs::read_to_string(&opened).is_ok_and(|with| with.ends_with('\n'))
        });
        fs::read_to_string(opened).unwrap()
    }
}

fn text(icon: &Proxy, name: &str) -> String {
    block_on(icon.get_property(name)).unwrap()
}

/// The file of the picture that the bar is told of.
fn file(icon: &Proxy) -> Option<Vec<u8>> {
    let folder = text(icon, "IconThemePath");
    let name = text(icon, "IconName") + ".png";
    fs::read(Path::new(&folder).join(name))
        .ok()
        .filter(|png| !png.is_empty())
}

/// Waits for a picture that is none of these.
fn drawn(icon: &Proxy, before: &[&Vec<u8>]) -> Vec<u8> {
    let mut new = None;
    until("no new picture", || {
        new = file(icon).filter(|png| !before.contains(&png));
        new.is_some()
    });
    new.unwrap()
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
    let [icon, menu] = desk.icon();
    // For a bar that shows it, and one that keeps by the other which icons are shown.
    assert_eq!(text(&icon, "Title"), "vswitcher");
    let id = text(&icon, "Id");
    assert!(
        id.ends_with("vswitcher-tray"),
        "another one at each start: {id}"
    );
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
    let well = drawn(&icon, &[]);

    *desk.says.lock().unwrap() = Some(WELL.replace("\"on\"", "\"off\""));
    first("vswitcher je vypnutý");
    let off = drawn(&icon, &[&well]);
    *desk.says.lock().unwrap() = None;
    first("vswitcher neodpovedá");
    drawn(&icon, &[&well, &off]);

    *desk.says.lock().unwrap() = Some(WELL.replace("[],\"state", "[\"A & B mešká\"],\"state"));
    first("vswitcher: A & B mešká");
    until("the point stayed", || file(&icon).as_ref() == Some(&well));

    // A second one ends by itself, as a failure: systemd starts it again, until this one is gone.
    let mut second = start(&desk.screen, &desk.addresses, desk.folder.path());
    assert_eq!(second.ended().code(), Some(1));
    assert!(desk.icons.try_recv().is_err());

    click(&menu, "Otvoriť vswitcher");
    assert_eq!(desk.opened(), "--new-window https://vswitcher.example/\n");

    click(&menu, "Kopírovať adresu");
    until("nothing was copied", || {
        copied(&desk.screen).as_deref() == Some("https://vswitcher.example/")
    });

    click(&menu, "Skryť ikonu (vswitcher beží ďalej)");
    assert!(desk.tray.ended().success());
}
