//! The log keeps who sent which command.

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::common::{listen, server};
use crate::stream::{Answer, Computer, with_stream};
use futures_util::StreamExt;
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::time::sleep;
use tracing_subscriber::fmt::MakeWriter;
use vs_api::{Done, Outcome};
use vs_link::{Link, Request};

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Log {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }

    fn line_with(&self, part: &str) -> String {
        let text = self.text();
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

impl Log {
    /// Catches the log of this thread. The server of a test runs on the thread of the test, so it
    /// writes here and no other test does.
    fn catch() -> (Self, tracing::subscriber::DefaultGuard) {
        let log = Self::default();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(log.clone())
            .finish();
        (log, tracing::subscriber::set_default(subscriber))
    }
}

#[tokio::test]
async fn every_command_is_there_with_its_client() {
    let (log, _guard) = Log::catch();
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
    c.command("2", "preview", json!({"source": "cam9\nINFO forged"}))
        .await;
    c.say(json!({"type": "\nINFO forged"})).await;
    for _ in 0..4 {
        c.next().await;
    }
    // This comes every second, and what it changes is in the state.
    let report = json!({"wanted": [], "recordings": [], "disk": {"freeGb": 1, "minutesLeft": 7}, "sound": "ok"});
    c.command("3", "recorder", report).await;
    while c.next().await["id"] != "3" {}
    assert!(!log.text().contains("minutes_left: 7"), "{}", log.text());

    let line = log.line_with("cam6");
    assert!(line.contains("Preview"), "{line}");
    assert!(line.contains("client=script 127.0.0.1:"), "{line}");
    let line = log.line_with("Crew");
    // A client cannot write a line of its own into the log.
    assert!(line.contains(r"client=companion\nsnv 127.0.0.1:"), "{line}");
    let line = log.line_with("cam9");
    assert!(line.contains("WARN"), "{line}");
    assert!(line.contains(r"no source 'cam9\nINFO forged'"), "{line}");
    assert!(log.line_with("unreadable").contains(r"\nINFO forged"));
}

/// Everybody comes back twice a second, and vswitcher may be off for days.
#[tokio::test]
async fn those_who_ask_for_a_vswitcher_that_is_off_leave_nothing() {
    let (log, _guard) = Log::catch();
    let address = listen(Link::new().0).await;
    for _ in 0..3 {
        let url = format!("ws://{address}/api/v1/ws");
        let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        while let Some(Ok(message)) = socket.next().await {
            assert!(message.is_close(), "{message}");
        }
    }
    assert_eq!(log.text(), "");
}

#[tokio::test]
async fn a_client_that_left_before_the_answer_is_there_too() {
    let (log, _guard) = Log::catch();
    let (link, mut requests) = Link::new();
    let address = listen(link).await;
    let mut client = TcpStream::connect(address).await.unwrap();
    let request = "POST /api/v1/take HTTP/1.1\r\nhost: x\r\nx-client: gone\r\n\
                   content-type: application/json\r\ncontent-length: 14\r\n\r\n{\"kind\":\"cut\"}";
    client.write_all(request.as_bytes()).await.unwrap();
    let Some(Request::Command { reply, .. }) = requests.recv().await else {
        panic!("no command came");
    };
    drop(client);
    sleep(Duration::from_millis(100)).await;
    let done = Done {
        ok: true,
        rev: 77,
        warning: None,
    };
    assert!(reply.send(Outcome::Done(done)).is_ok(), "it was given up");
    sleep(Duration::from_millis(100)).await;
    let line = log.line_with("Take");
    assert!(line.contains("client=gone 127.0.0.1:"), "{line}");
    assert!(line.contains("rev=77"), "{line}");
}

/// It is asked every second, for years.
#[tokio::test]
async fn only_what_is_new_of_the_stream_is_there() {
    let (log, _guard) = Log::catch();
    let lines = || -> Vec<String> {
        let text = log.text();
        let lines = text.lines().filter(|line| line.contains("the stream"));
        lines.map(Into::into).collect()
    };
    let come = async |count: usize| {
        let end = Instant::now() + Duration::from_secs(20);
        while lines().len() < count {
            assert!(Instant::now() < end, "{:?}", lines());
            sleep(Duration::from_millis(10)).await;
        }
    };
    let computer = Computer::new(Answer::good(true, true)).await;
    let server = with_stream(&computer.url).await;
    computer.is_asked(3).await;
    // The state says still that it is live, and so does the log.
    computer.says(Answer::Text(500, String::new()));
    computer.is_asked(2).await;
    computer.says(Answer::good(true, true));
    computer.is_asked(2).await;
    let said = lines();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("INFO"), "{said:?}");
    let live = format!("the stream is live, says {}", computer.url);
    assert!(said[0].ends_with(&live), "{said:?}");

    // What is wrong comes from there, too, so it neither fills the log nor writes a line of its own.
    let forged = format!("\nINFO forged {}", "x".repeat(10_000));
    let wrong = json!({"event_live": forged}).to_string();
    computer.says(Answer::Text(200, wrong));
    come(2).await;
    // The state counts the same time in pictures, which can be a little behind.
    let end = Instant::now() + Duration::from_secs(5);
    while server.get("/state").await.1["stream"]["live"] != "unknown" {
        assert!(Instant::now() < end, "the state says something else");
        sleep(Duration::from_millis(20)).await;
    }
    computer.is_asked(2).await;
    let said = lines();
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[1].contains("WARN"), "{said:?}");
    assert!(
        said[1].contains("does not say it: invalid type: string"),
        "{said:?}"
    );
    assert!(said[1].contains("INFO forged xxx"), "{said:?}");
    assert!(said[1].len() < 500, "{said:?}");

    computer.says(Answer::good(false, true));
    come(3).await;
    computer.is_asked(2).await;
    let said = lines();
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(
        said[2].contains("the stream is not live, says http://"),
        "{said:?}"
    );

    // Who says it is a part of it.
    let other = Computer::new(Answer::good(false, true)).await;
    server.set_stream(&other.url).await;
    come(4).await;
    let last = lines().remove(3);
    let from = format!("the stream is not live, says {}", other.url);
    assert!(last.ends_with(&from), "{last}");
}

/// The settings that dcontroller has kept can be older than the last source that somebody deleted.
#[tokio::test]
async fn what_is_left_out_of_the_settings_is_there() {
    let (log, _guard) = Log::catch();
    let url = format!("http://{}/api/config", server().await.address);
    let http = reqwest::Client::new();
    let set = async |old: bool| {
        let now = http.get(&url).send().await.unwrap();
        let tag = now.headers()["etag"].clone();
        let mut config: serde_json::Value = now.json().await.unwrap();
        config["names"]["bible"] = json!("Biblia");
        if old {
            config["names"]["clock"] = json!("Hodiny");
            config["scenes"]["guests"] = json!([]);
        }
        let body = config.to_string();
        let put = http.put(&url).header("if-match", tag).body(body);
        assert_eq!(put.send().await.unwrap().status(), 200);
    };
    set(false).await;
    for word in ["left out", "made again"] {
        assert!(!log.text().contains(word), "{}", log.text());
    }
    set(true).await;
    let line = log.line_with("left out of the settings");
    assert!(line.contains("clock"), "{line}");
    assert!(!line.contains("bible"), "{line}");
    let line = log.line_with("made again");
    assert!(line.contains("guests"), "{line}");
}
