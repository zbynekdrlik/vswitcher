//! The engine as it is started on a box: a process of its own.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};

use common::*;

const LONG: Duration = Duration::from_secs(20);

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(camera: &str, program: &str) -> Process {
    let child = Command::new(env!("CARGO_BIN_EXE_vswitcher-engine"))
        .args(["--listen", "127.0.0.1:0", "--box", "test-box"])
        .args(["--card", "software", "--patience-ms", "20000"])
        .args(["--camera", camera, "--program", program])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    Process(child.unwrap())
}

#[test]
fn it_serves_and_sends_the_program_until_it_is_stopped() {
    let target = free_port();
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let mut process = start(&format!("cam1={}", free_port()), &target.to_string());
    let mut lines = BufReader::new(process.0.stdout.take().unwrap()).lines();
    let address = lines
        .find_map(|line| {
            Some(
                line.unwrap()
                    .split_once("listening at http://")?
                    .1
                    .to_string(),
            )
        })
        .expect("it ended without listening");
    std::thread::spawn(move || lines.for_each(drop));

    let mut client = TcpStream::connect(address).unwrap();
    let ask = "GET /api/status HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";
    client.write_all(ask.as_bytes()).unwrap();
    let mut answer = String::new();
    client.read_to_string(&mut answer).unwrap();
    for wanted in ["200 OK", env!("CARGO_PKG_VERSION"), "test-box"] {
        assert!(answer.contains(wanted), "{answer}");
    }

    // Black, because the camera sends nothing.
    let frame = viewer.poll(LONG).unwrap().expect("no program");
    assert_eq!((frame.planes.width(), frame.planes.height()), (1920, 1080));
    assert!(frame.planes.y()[0].abs_diff(16) <= 2);

    let id = process.0.id().to_string();
    assert!(Command::new("kill").arg(id).status().unwrap().success());
    let start = Instant::now();
    let status = loop {
        if let Some(status) = process.0.try_wait().unwrap() {
            break status;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "it does not stop");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{status}");
}

#[test]
fn it_refuses_what_it_does_not_understand() {
    let at = free_port();
    for (camera, reason) in [
        ("cam1".to_string(), "there is no `=`"),
        ("cam1=here".to_string(), "invalid socket address"),
        (format!("cam9={at}"), "camera cam9 is not among the sources"),
    ] {
        let mut process = start(&camera, "127.0.0.1:9");
        let mut said = String::new();
        let mut errors = process.0.stderr.take().unwrap();
        errors.read_to_string(&mut said).unwrap();
        assert!(!process.0.wait().unwrap().success());
        assert!(said.contains(reason), "{said}");
    }
}
