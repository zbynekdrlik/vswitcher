//! The program on a desktop without a graphics card: what it does before it can show anything.

use std::io::{BufRead, BufReader, Lines};
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

use tempfile::TempDir;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt;
use x11rb::rust_connection::RustConnection;

const LONG: Duration = Duration::from_secs(20);

/// Ends the process with the test.
struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A desktop whose only connector is called `screen`.
struct Desktop {
    name: String,
    _server: Process,
}

impl Desktop {
    fn new() -> Self {
        let mut server = Command::new("Xvfb")
            // Without the last it starts anew whenever nobody is connected, and turns others away meanwhile.
            .args(["-displayfd", "1", "-nolisten", "tcp", "-noreset"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the package xvfb is needed");
        let mut number = String::new();
        let mut lines = BufReader::new(server.stdout.take().unwrap());
        lines.read_line(&mut number).unwrap();
        Self {
            name: format!(":{}", number.trim()),
            _server: Process(server),
        }
    }

    /// Whether its connector shows a part of it.
    fn is_shown(&self) -> bool {
        let (x, screen) = RustConnection::connect(Some(&self.name)).unwrap();
        let root = x.setup().roots[screen].root;
        let resources = x.randr_get_screen_resources_current(root).unwrap();
        let resources = resources.reply().unwrap();
        let [output] = resources.outputs[..] else {
            panic!("{resources:?}")
        };
        let about = x.randr_get_output_info(output, resources.config_timestamp);
        about.unwrap().reply().unwrap().crtc != x11rb::NONE
    }
}

struct Output {
    lines: Lines<BufReader<ChildStdout>>,
    /// What it tells systemd.
    systemd: UnixDatagram,
    _process: Process,
}

impl Output {
    fn start(connector: &str, desktop: &str, folder: &Path) -> Self {
        let socket = folder.join("systemd");
        let systemd = UnixDatagram::bind(&socket).unwrap();
        systemd.set_read_timeout(Some(LONG)).unwrap();
        let mut process = Command::new(env!("CARGO_BIN_EXE_vswitcher-output"))
            .arg(connector)
            .arg("--share")
            .arg(folder)
            .env("DISPLAY", desktop)
            .env("NOTIFY_SOCKET", &socket)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = Self {
            lines: BufReader::new(process.stdout.take().unwrap()).lines(),
            systemd,
            _process: Process(process),
        };
        // Whether it stays in place depends on the computer. The tests are about what comes after that.
        let line = output.line();
        assert!(line.contains("rig_memory: the memory "), "{line}");
        output
    }

    fn line(&mut self) -> String {
        self.lines.next().unwrap().unwrap()
    }

    fn told(&self) -> String {
        let mut bytes = [0; 64];
        let count = self.systemd.recv(&mut bytes).unwrap();
        String::from_utf8_lossy(&bytes[..count]).trim().to_string()
    }
}

#[test]
fn a_wrong_name_is_told_once_with_the_right_ones() {
    let (desktop, folder) = (Desktop::new(), TempDir::new().unwrap());
    let mut output = Output::start("HDMI-9", &desktop.name, folder.path());
    let line = output.line();
    let wanted = r#"HDMI-9 shows nothing: there is no connector HDMI-9, there are ["screen"]"#;
    assert!(line.ends_with(wanted), "{line}");
    // It tries again and again, and systemd knows that it is alive.
    assert_eq!(output.told(), "READY=1");
    for _ in 0..3 {
        assert_eq!(output.told(), "WATCHDOG=1");
    }
    assert!(desktop.is_shown());
    // Without X there is something new to say, and nothing was said in the meantime.
    drop(desktop);
    let line = output.line();
    assert!(line.contains("HDMI-9 shows nothing: no X"), "{line}");
}

#[test]
fn the_desktop_gives_the_connector_away() {
    let (desktop, folder) = (Desktop::new(), TempDir::new().unwrap());
    assert!(desktop.is_shown());
    let mut output = Output::start("screen", &desktop.name, folder.path());
    let line = output.line();
    let wanted = "screen is not a part of the desktop any more";
    assert!(line.ends_with(wanted), "{line}");
    assert!(!desktop.is_shown());
    // No graphics card has it.
    let line = output.line();
    assert!(line.contains("screen shows nothing: "), "{line}");
}
