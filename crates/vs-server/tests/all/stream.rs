//! What the stream computer says, as the state of vswitcher has it.

use std::convert::Infallible;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{Response, StatusCode};
use futures_util::future::{join_all, pending, ready};
use futures_util::stream::{self, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::sleep;
use vs_server::follow_stream;

use crate::common::{Server, server};

/// It stands for the computer that sends the stream.
pub struct Computer {
    pub url: String,
    asked: Arc<AtomicUsize>,
    answer: Arc<Mutex<Answer>>,
}

#[derive(Clone)]
pub enum Answer {
    Text(u16, String),
    To(String),
    /// Nothing comes.
    Never,
    /// It begins well and stops in the middle.
    Half(&'static str),
}

/// What restreamer says, with much that vswitcher does not need.
pub fn status(live: bool, streaming: impl Into<Option<bool>>) -> Value {
    let mut status = json!({
        "app": "restreamer", "contract": 2, "health": "ok", "state": "on",
        "links": [{"id": "youtube", "health": "ok"}],
        "event_live": live, "obs_recording": true,
    });
    if let Some(streaming) = streaming.into() {
        status["obs_streaming"] = json!(streaming);
    }
    status
}

impl Answer {
    pub fn good(live: bool, streaming: impl Into<Option<bool>>) -> Self {
        Self::Text(200, status(live, streaming).to_string())
    }

    fn body(self) -> (u16, Body) {
        match self {
            Self::Text(code, text) => (code, text.into()),
            Self::Half(text) => {
                let first = stream::once(ready(Ok::<_, Infallible>(Bytes::from(text))));
                (200, Body::from_stream(first.chain(stream::pending())))
            }
            Self::To(_) | Self::Never => (302, Body::empty()),
        }
    }
}

impl Computer {
    pub async fn new(answer: Answer) -> Self {
        Self::at("127.0.0.1:0", answer).await
    }

    async fn at(address: &str, answer: Answer) -> Self {
        let listener = TcpListener::bind(address).await.unwrap();
        let url = format!("http://{}/api/status", listener.local_addr().unwrap());
        let asked = Arc::new(AtomicUsize::new(0));
        let answer = Arc::new(Mutex::new(answer));
        let own = (Arc::clone(&asked), Arc::clone(&answer));
        type Own = (Arc<AtomicUsize>, Arc<Mutex<Answer>>);
        let say = |State((asked, answer)): State<Own>| async move {
            asked.fetch_add(1, Ordering::SeqCst);
            let answer = answer.lock().unwrap().clone();
            if let Answer::Never = answer {
                pending::<()>().await;
            }
            let mut response = Response::builder();
            if let Answer::To(url) = &answer {
                response = response.header("location", url);
            }
            let (code, body) = answer.body();
            let code = StatusCode::from_u16(code).unwrap();
            response.status(code).body(body).unwrap()
        };
        let router = Router::new().fallback(say).with_state(own);
        tokio::spawn(async move { axum::serve(listener, router).await });
        Self { url, asked, answer }
    }

    pub fn says(&self, answer: Answer) {
        *self.answer.lock().unwrap() = answer;
    }

    pub fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }

    /// Waits until it was asked so many times more. One question comes after the other, so what became of all but the
    /// last one is known then.
    pub async fn is_asked(&self, times: usize) {
        let wanted = self.asked() + times;
        let end = Instant::now() + Duration::from_secs(20);
        while self.asked() < wanted {
            assert!(Instant::now() < end, "nobody asks {}", self.url);
            sleep(Duration::from_millis(10)).await;
        }
    }
}

/// A vswitcher that asks this address.
pub async fn with_stream(url: &str) -> Server {
    let server = server().await;
    server.set_stream(url).await;
    follow_stream(server.link.clone()).unwrap();
    server
}

impl Server {
    async fn live(&self) -> Value {
        self.get("/state").await.1["stream"]["live"].clone()
    }

    pub async fn becomes(&self, live: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while self.live().await != live {
            assert!(Instant::now() < end, "it is still {}", self.live().await);
            sleep(Duration::from_millis(10)).await;
        }
    }
}

/// A whole answer that is so long.
fn long(bytes: usize) -> Answer {
    let mut status = status(true, true);
    status["padding"] = json!("");
    let rest = bytes - status.to_string().len();
    status["padding"] = json!("x".repeat(rest));
    let text = status.to_string();
    assert_eq!(text.len(), bytes);
    Answer::Text(200, text)
}

#[tokio::test]
async fn the_stream_is_live_when_an_event_is_on_and_obs_sends() {
    let cases = [
        (Answer::good(true, true), "yes"),
        (Answer::good(true, false), "no"),
        (Answer::good(false, true), "no"),
        (Answer::good(false, false), "no"),
        // Whatever OBS does, nobody sees it.
        (Answer::good(false, None), "no"),
        (long(256 * 1024), "yes"),
    ];
    let cases = cases.map(|(answer, live)| async move {
        let computer = Computer::new(answer).await;
        with_stream(&computer.url).await.becomes(live).await;
    });
    join_all(cases).await;
}

#[tokio::test]
async fn an_answer_that_does_not_say_it_is_none() {
    let other = Computer::new(Answer::good(true, true)).await;
    let with = |part: &str, value: Value| {
        let mut status = status(true, true);
        status[part] = value;
        Answer::Text(200, status.to_string())
    };
    let good = || status(true, true).to_string();
    let cases = [
        ("OBS does not answer", Answer::good(true, None)),
        ("a word for OBS", with("obs_streaming", json!("yes"))),
        ("a word for the event", with("event_live", json!("yes"))),
        ("a number", Answer::Text(200, "1".into())),
        (
            "another program",
            Answer::Text(200, "{\"obs_streaming\":true}".into()),
        ),
        ("a page", Answer::Text(200, "<html></html>".into())),
        ("nothing", Answer::Text(200, String::new())),
        ("an error", Answer::Text(500, good())),
        ("not found", Answer::Text(404, good())),
        ("too long", long(256 * 1024 + 1)),
        ("another address", Answer::To(other.url.clone())),
        ("no answer", Answer::Never),
        (
            "a half",
            Answer::Half("{\"event_live\":true,\"obs_streaming\":true,"),
        ),
    ];
    let cases = cases.map(|(what, answer)| async move {
        let computer = Computer::new(answer).await;
        let server = with_stream(&computer.url).await;
        computer.is_asked(3).await;
        assert_eq!(server.live().await, "unknown", "{what}");
    });
    join_all(cases).await;
    assert_eq!(other.asked(), 0, "nobody follows it there");
}

#[tokio::test]
async fn a_stream_computer_comes_and_goes() {
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = free.local_addr().unwrap().to_string();
    drop(free);
    let server = with_stream(&format!("http://{address}/api/status")).await;
    sleep(Duration::from_millis(1500)).await;
    assert_eq!(server.live().await, "unknown");

    let computer = Computer::at(&address, Answer::good(true, true)).await;
    server.becomes("yes").await;
    computer.says(Answer::Never);
    computer.is_asked(1).await;
    let since = Instant::now();
    assert_eq!(server.live().await, "yes", "one answer may be late");
    // Who asks vswitcher does not wait for that computer.
    assert!(since.elapsed() < Duration::from_millis(900));
    server.becomes("unknown").await;
    computer.says(Answer::good(false, true));
    server.becomes("no").await;
}

#[tokio::test]
async fn only_the_address_of_the_settings_is_asked() {
    let one = Computer::new(Answer::good(true, true)).await;
    let other = Computer::new(Answer::good(true, false)).await;
    let server = with_stream(&one.url).await;
    server.becomes("yes").await;
    server.set_stream(&other.url).await;
    server.becomes("no").await;
    let asked = one.asked();
    other.is_asked(2).await;
    assert_eq!(one.asked(), asked);

    server.set_settings(json!({"stream": null})).await;
    let (_, state) = server.get("/state").await;
    assert_eq!(state.get("stream"), None);
    // The question that is on its way ends.
    sleep(Duration::from_millis(1200)).await;
    let asked = (one.asked(), other.asked());
    sleep(Duration::from_millis(1500)).await;
    assert_eq!((one.asked(), other.asked()), asked);
    server.set_stream(&one.url).await;
    server.becomes("yes").await;
}
