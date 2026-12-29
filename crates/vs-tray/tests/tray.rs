//! The program as systemd starts it. The icon itself, in a bar and with its menu, is tested in `wstack-tray`.

use std::io::{BufRead, BufReader, Read};
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

const LONG: Duration = Duration::from_secs(10);

/// Ends with the test.
struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts what says in its first line where it is.
fn start(command: &mut Command) -> (Process, String) {
    let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    out.read_line(&mut line).unwrap();
    thread::spawn(move || out.lines().for_each(drop));
    (Process(child), line.trim().into())
}

#[test]
fn it_asks_the_server_it_was_given_and_fails_without_a_desktop() {
    let folder = tempfile::tempdir().unwrap();
    let mut screen = Command::new("Xvfb");
    screen.args(["-displayfd", "1", "-noreset", "-nolisten", "tcp"]);
    let (_desktop, screen) = start(screen.stderr(Stdio::null()));
    let mut daemon = Command::new("dbus-daemon");
    let (_daemon, bus) = start(daemon.args(["--session", "--nofork", "--print-address"]));
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let tray = |screen: String| {
        let mut tray = Command::new(env!("CARGO_BIN_EXE_vswitcher-tray"));
        tray.args(["--server", &server.local_addr().unwrap().to_string()])
            .env("DISPLAY", screen)
            .env("DBUS_SESSION_BUS_ADDRESS", &bus)
            .env("XDG_RUNTIME_DIR", folder.path())
            // Without them it would start more programs on this bus.
            .envs([("NO_AT_BRIDGE", "1"), ("GIO_USE_VFS", "local")])
            .env_remove("WAYLAND_DISPLAY");
        tray
    };
    let failed = tray(String::new()).output().unwrap();
    assert_eq!(failed.status.code(), Some(1));
    let said = String::from_utf8(failed.stderr).unwrap();
    assert!(
        said.ends_with("Error: Failed to initialize GTK\n"),
        "{said}"
    );

    let _tray = Process(tray(format!(":{screen}")).spawn().unwrap());
    let (tell, asked) = channel();
    thread::spawn(move || {
        let mut start = [0; 24];
        server.accept().unwrap().0.read_exact(&mut start).unwrap();
        let _ = tell.send(start);
    });
    let asked = asked.recv_timeout(LONG).expect("nobody asked");
    assert_eq!(asked, *b"GET /api/status HTTP/1.1");
}
