//! The engine as it is started on a box: a process of its own.

mod common;

use std::io::{self, BufRead, BufReader, Lines, Read, Write};
use std::net::TcpStream;
use std::process::{Child, ChildStdout, Command, Stdio};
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

/// Reads the log until it says where the server listens.
fn listening(process: &mut Process) -> (String, Lines<BufReader<ChildStdout>>) {
    let mut lines = BufReader::new(process.0.stdout.take().unwrap()).lines();
    let address = lines.find_map(|line| {
        let line = line.unwrap();
        let (_, address) = line.split_once("listening at http://")?;
        Some(address.to_string())
    });
    (address.expect("it ended without listening"), lines)
}

fn ask(address: &str, what: &str, body: &str) -> io::Result<String> {
    let mut client = TcpStream::connect(address)?;
    client.set_read_timeout(Some(Duration::from_secs(5)))?;
    let head = "Host: x\r\nConnection: close\r\nContent-Type: application/json";
    let length = body.len();
    let ask = format!("{what} HTTP/1.1\r\n{head}\r\nContent-Length: {length}\r\n\r\n{body}");
    client.write_all(ask.as_bytes())?;
    let mut answer = String::new();
    client.read_to_string(&mut answer)?;
    Ok(answer)
}

#[test]
fn a_log_that_nobody_reads_holds_nothing_up() {
    let target = free_port();
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let camera = format!("cam1={}", free_port());
    let mut process = start(&camera, &target.to_string());
    let (address, lines) = listening(&mut process);
    let mut works = |when: &str| {
        // Every command is told in the log, together three times as much as a pipe holds.
        let long = format!(r#"{{"source":"{}"}}"#, "x".repeat(2000));
        for n in 0..100 {
            let answer = ask(&address, "POST /api/v1/preview", &long);
            let answer = answer.unwrap_or_else(|e| panic!("{when}, command {n}: {e}"));
            assert!(answer.contains("unknown_source"), "{answer}");
        }
        // Those made before do not count.
        while viewer.poll(Duration::ZERO).unwrap().is_some() {}
        assert!(viewer.poll(LONG).unwrap().is_some(), "{when}: no program");
    };
    works("nobody reads");
    // Whoever read the log and the errors is gone.
    drop((lines, process.0.stderr.take()));
    works("nobody is there");
    assert!(process.0.try_wait().unwrap().is_none(), "it ended");
}

#[test]
fn it_serves_and_sends_the_program_until_it_is_stopped() {
    let target = free_port();
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let mut process = start(&format!("cam1={}", free_port()), &target.to_string());
    let (address, lines) = listening(&mut process);
    std::thread::spawn(move || lines.for_each(drop));
    let answer = ask(&address, "GET /api/status", "").unwrap();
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
        (format!("cam9={at}"), "there is no camera cam9"),
        (format!("moderatori={at}"), "there is no camera moderatori"),
    ] {
        let mut process = start(&camera, "127.0.0.1:9");
        let mut said = String::new();
        let mut errors = process.0.stderr.take().unwrap();
        errors.read_to_string(&mut said).unwrap();
        assert!(!process.0.wait().unwrap().success());
        assert!(said.contains(reason), "{said}");
    }
}
