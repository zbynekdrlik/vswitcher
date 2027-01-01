//! The API over a real WebSocket.

use std::process::Command;
use std::time::{Duration, Instant};

use crate::common::{Client, listen, server, server_with};
use serde_json::json;
use tokio_tungstenite::tungstenite::Error;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::StatusCode;
use vs_api::{ChannelLevel, Level, Told};
use vs_link::{Link, Request};

#[tokio::test]
async fn a_fade_ends_by_itself_with_a_change() {
    let s = server().await;
    let mut c = s.connect().await;
    c.next().await;
    c.command("1", "take", json!({"kind": "fade", "durationMs": 100}))
        .await;
    let start = c.next().await;
    assert_eq!(start["set"]["transition"]["from"], "cam1");
    assert_eq!(c.next().await["type"], "result");
    let end = c.next().await;
    assert_eq!(end["set"]["transition"]["active"], false);
    assert_eq!(end["set"]["tally"]["program"], json!(["cam2"]));
}

/// The change and the result are two small messages. Held back, the second one goes only when the client's computer has
/// confirmed the first, and while commands follow each other quickly that takes 40 ms.
#[tokio::test]
async fn a_result_does_not_wait_until_the_change_is_confirmed() {
    let s = server().await;
    let mut c = s.connect().await;
    c.next().await;
    let mut took = Vec::new();
    for (number, source) in (0..21).zip(["cam5", "cam2"].into_iter().cycle()) {
        let start = Instant::now();
        let id = number.to_string();
        c.command(&id, "preview", json!({ "source": source })).await;
        while c.next().await["type"] != "result" {}
        took.push(start.elapsed());
    }
    took.sort();
    // A busy computer makes many of them late. Held back, none of them is early but perhaps the first.
    assert!(took[2] < Duration::from_millis(20), "{took:?}");
}

#[tokio::test]
async fn a_disk_that_hangs_holds_neither_a_cut_nor_the_news() {
    let folder = tempfile::tempdir().unwrap();
    // Opening a pipe for writing waits until somebody reads it.
    let pipe = folder.path().join("vswitcher.new");
    let made = Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let s = server_with(Some(folder.path().join("vswitcher.json"))).await;
    let mut c = s.connect().await;
    c.next().await;

    let start = Instant::now();
    c.command("1", "settings", s.get("/settings").await.1).await;
    c.command("2", "take", json!({"kind": "cut"})).await;
    let mut results = Vec::new();
    while results.len() < 2 {
        let message = c.next().await;
        if message["type"] == "result" {
            results.push((message["id"].clone(), message["ok"].clone()));
        }
    }
    assert_eq!(results, ["1", "2"].map(|id| (json!(id), json!(true))));
    s.post("/preview", json!({"source": "cam5"})).await;
    assert_eq!(c.next().await["set"]["preview"], "cam5");
    assert!(start.elapsed() < Duration::from_secs(1));

    // Everybody hears that a restart would bring the old settings back.
    let told = c.next().await;
    assert_eq!(told["set"]["alerts"][0]["code"], "not_stored", "{told}");
    std::thread::spawn(move || while std::fs::read(&pipe).is_ok() {});
}

/// Connects as a browser does: with the page in `origin` and the name it used in `host`.
async fn connect_from(
    s: &crate::common::Server,
    origin: &str,
    host: &str,
) -> Result<(), StatusCode> {
    let url = format!("ws://{}/api/v1/ws", s.address);
    let mut request = url.into_client_request().unwrap();
    let headers = request.headers_mut();
    headers.insert("origin", origin.parse().unwrap());
    headers.insert("host", host.parse().unwrap());
    match tokio_tungstenite::connect_async(request).await {
        Ok(_) => Ok(()),
        Err(Error::Http(answer)) => Err(answer.status()),
        Err(e) => panic!("{e}"),
    }
}

/// The addresses of the boxes and of their pages are under this name.
#[tokio::test]
async fn only_a_page_of_the_house_may_ask_by_a_name_of_the_internet() {
    let s = server().await;
    for (host, answer) in [
        ("vswitchersnv.newlevel.media", Ok(())),
        ("evilnewlevel.media", Err(StatusCode::FORBIDDEN)),
        // A name of the attacker that was moved to the address of the strih.
        ("evil.example", Err(StatusCode::FORBIDDEN)),
    ] {
        let origin = format!("https://{host}");
        assert_eq!(connect_from(&s, &origin, host).await, answer, "{host}");
    }
}

#[tokio::test]
async fn the_level_of_the_sound_gets_to_vswitcher() {
    let real = server().await;
    let (link, mut requests) = Link::new();
    let mut c = Client::connect(listen(link).await).await;
    let Some(Request::Watch { reply }) = requests.recv().await else {
        panic!("the state is asked for first")
    };
    drop(reply.send(real.link.watch().await.unwrap()));
    c.next().await;
    let channel = json!({"peakDb": -20.0, "heldDb": -9.5});
    let channels = [&channel, &channel];
    c.say(json!({"type": "level", "channels": channels, "lufs": -16}))
        .await;
    let request = requests.recv().await;
    let Some(Request::Told { told, .. }) = request else {
        panic!("{request:?}")
    };
    let channel = ChannelLevel {
        peak_db: -20.0,
        held_db: -9.5,
    };
    let level = Level {
        channels: [channel; 2],
        lufs: Some(-16.0),
    };
    assert_eq!(told, Told::Level(level));
}
