//! The log keeps who sent which command.

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use common::server;
use serde_json::json;
use tracing_subscriber::fmt::MakeWriter;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Log {
    fn line_with(&self, part: &str) -> String {
        let text = String::from_utf8(self.0.lock().unwrap().clone()).unwrap();
        let line = text.lines().find(|l| l.contains(part));
        line.unwrap_or_else(|| panic!("no '{part}' in:\n{text}"))
            .to_string()
    }
}

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Log {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

/// The server of a test runs on the thread of the test, so it writes into this log and no other.
#[tokio::test]
async fn every_command_is_there_with_its_client() {
    let log = Log::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(log.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let s = server().await;

    let url = format!("http://{}/api/v1", s.address);
    let http = reqwest::Client::new();
    let post = |path: &str| {
        http.post(format!("{url}{path}"))
            .header("x-client", "script")
    };
    let preview = post("/preview").json(&json!({"source": "cam6"}));
    assert_eq!(preview.send().await.unwrap().status(), 200);

    let mut c = s.connect().await;
    c.next().await;
    c.say(json!({"type": "hello", "client": "companion\nsnv"}))
        .await;
    c.command("1", "crew", json!({"cam4": true})).await;
    c.command("2", "preview", json!({"source": "cam9"})).await;
    for _ in 0..3 {
        c.next().await;
    }

    let line = log.line_with("cam6");
    assert!(line.contains("Preview"), "{line}");
    assert!(line.contains("client=script 127.0.0.1:"), "{line}");
    let line = log.line_with("Crew");
    // A client cannot write a line of its own into the log.
    assert!(line.contains(r"client=companion\nsnv 127.0.0.1:"), "{line}");
    let line = log.line_with("cam9");
    assert!(line.contains("WARN"), "{line}");
    assert!(line.contains("no source 'cam9'"), "{line}");
}
