//! The engine as it is started on a box: a process of its own.

use std::io::{BufRead, BufReader, Lines, Read, Write};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};
use tempfile::TempDir;
use tokio::runtime::Runtime;
use vs_api::{Signal, Way};
use vs_link::{Link, Questions};

use crate::common::*;

pub const LONG: Duration = Duration::from_secs(20);

pub struct Process {
    child: Child,
    /// Where its socket is.
    folder: TempDir,
    /// What it tells systemd.
    systemd: UnixDatagram,
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(camera: &str, program: &str) -> Process {
    Process::begin(camera, program, |_| {})
}

impl Process {
    /// `more` adds what only this one has.
    pub fn begin(camera: &str, program: &str, more: impl FnOnce(&mut Command)) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let to_systemd = folder.path().join("systemd");
        let systemd = UnixDatagram::bind(&to_systemd).unwrap();
        systemd.set_read_timeout(Some(LONG)).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_vswitcher-engine"));
        command
            .env("NOTIFY_SOCKET", to_systemd)
            .arg("--link")
            .arg(folder.path().join("engine.sock"))
            .args([
                "--box",
                "test-box",
                "--card",
                "software",
                "--patience-ms",
                "20000",
            ])
            .args(["--camera", camera, "--program", program])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        more(&mut command);
        Self {
            child: command.spawn().unwrap(),
            folder,
            systemd,
        }
    }

    /// The log until it says that the server finds it. What comes later is thrown away.
    pub fn said_until_ready(&mut self) -> String {
        let mut said = String::new();
        let mut lines = BufReader::new(self.child.stdout.take().unwrap()).lines();
        for line in lines.by_ref().map(Result::unwrap) {
            said += &line;
            said.push('\n');
            if line.contains("the server finds it at") {
                std::thread::spawn(move || lines.for_each(drop));
                return said;
            }
        }
        panic!("it ended: {said}");
    }

    /// Waits until it ends by itself.
    pub fn ended(mut self) -> ExitStatus {
        self.ends_within(LONG)
    }

    /// Asks it to stop, as systemd does.
    pub fn stop(&self) {
        self.signal("TERM");
    }

    pub fn signal(&self, name: &str) {
        let mut kill = Command::new("kill");
        kill.args(["-s", name, &self.child.id().to_string()]);
        assert!(kill.status().unwrap().success());
    }

    pub fn stopped(mut self) -> ExitStatus {
        self.stop();
        self.ends_within(Duration::from_secs(5))
    }

    fn ends_within(&mut self, long: Duration) -> ExitStatus {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(start.elapsed() < long, "it does not end");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Reads the log until it says that the server finds it.
    fn ready(&mut self) -> Lines<BufReader<ChildStdout>> {
        let mut lines = BufReader::new(self.child.stdout.take().unwrap()).lines();
        let mut said = lines.by_ref().map(Result::unwrap);
        assert!(
            said.any(|line| line.contains("the server finds it at")),
            "it ended"
        );
        lines
    }

    fn told(&self) -> String {
        let mut bytes = [0; 64];
        let count = self.systemd.recv(&mut bytes).unwrap();
        String::from_utf8_lossy(&bytes[..count]).trim().into()
    }

    pub fn socket(&self) -> PathBuf {
        self.folder.path().join("engine.sock")
    }
}

#[test]
fn a_log_that_nobody_reads_holds_nothing_up() {
    let target = free_port();
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let camera = format!("cam1={}", free_port());
    let mut process = start(&camera, &target.to_string());
    let lines = process.ready();
    let path = process.socket();
    let mut works = |when: &str| {
        // Every unknown question is told in the log, together three times as much as a pipe holds.
        let long = format!("\"{}\"\n", "x".repeat(2000));
        for n in 0..100 {
            let mut server = UnixStream::connect(&path).unwrap();
            server
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            server.write_all(long.as_bytes()).unwrap();
            let mut answer = String::new();
            let read = BufReader::new(server).read_line(&mut answer);
            read.unwrap_or_else(|e| panic!("{when}, question {n}: {e}"));
            assert!(answer.contains("not_supported"), "{answer}");
        }
        // Those made before do not count.
        while viewer.poll(Duration::ZERO).unwrap().is_some() {}
        assert!(viewer.poll(LONG).unwrap().is_some(), "{when}: no program");
    };
    works("nobody reads");
    // Whoever read the log and the errors is gone.
    drop((lines, process.child.stderr.take()));
    works("nobody is there");
    assert!(process.child.try_wait().unwrap().is_none(), "it ended");
}

#[test]
fn it_serves_and_sends_the_program_until_it_is_stopped() {
    let target = free_port();
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let camera = free_port();
    let mut process = start(&format!("cam1={camera}"), &target.to_string());
    let lines = process.ready();
    std::thread::spawn(move || lines.for_each(drop));
    let runtime = Runtime::new().unwrap();
    let (state, cameras) = runtime.block_on(async {
        let link = Link::to(process.socket());
        let state = link.watch().await.unwrap().state;
        // They are counted once a second.
        let start = Instant::now();
        loop {
            let cameras = link.cameras().await.unwrap();
            if !cameras.is_empty() {
                break (state, cameras);
            }
            assert!(start.elapsed() < LONG, "nothing is counted");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    assert_eq!(
        (state.version.as_str(), state.box_name.as_str()),
        (env!("CARGO_PKG_VERSION"), "test-box")
    );
    assert_eq!(cameras.len(), 1);
    let cam1 = &cameras[0];
    assert_eq!((cam1.camera.as_str(), cam1.way), ("cam1", Way::JpegXs));
    assert_eq!(
        (cam1.address.clone(), cam1.signal),
        (camera.to_string(), Signal::Off)
    );

    // The thread of the program says to systemd once a second that it works, whether before or after it is ready.
    let told: Vec<_> = (0..4).map(|_| process.told()).collect();
    let is = |what: &str| told.iter().filter(|told| *told == what).count();
    assert_eq!((is("READY=1"), is("WATCHDOG=1")), (1, 3), "{told:?}");

    // Black, because the camera sends nothing.
    let frame = viewer.poll(LONG).unwrap().expect("no program");
    assert_eq!((frame.planes.width(), frame.planes.height()), (1920, 1080));
    assert!(frame.planes.y()[0].abs_diff(16) <= 2);

    let status = process.stopped();
    assert!(status.success(), "{status}");
}

#[test]
fn it_refuses_what_it_does_not_understand() {
    let at = free_port();
    for (camera, reason) in [
        ("cam1".to_string(), "there is no `=`"),
        ("cam1=here".to_string(), "invalid socket address"),
        (format!("cam9={at}"), "there is no camera cam9"),
        (format!("moderatori={at}"), "there is no camera moderatori"),
    ] {
        let mut process = start(&camera, "127.0.0.1:9");
        let mut said = String::new();
        let mut errors = process.child.stderr.take().unwrap();
        errors.read_to_string(&mut said).unwrap();
        assert!(!process.child.wait().unwrap().success());
        assert!(said.contains(reason), "{said}");
    }
}
