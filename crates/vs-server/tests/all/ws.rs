//! The API over a real WebSocket.

use std::time::{Duration, Instant};

use crate::common::{Client, listen, listen_narrow, server};
use futures_util::SinkExt;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::{Error, Message};
use vs_api::{Outcome, ViewId};
use vs_server::Link;

#[tokio::test]
async fn the_state_comes_first_then_the_change_then_the_result() {
    let s = server().await;
    let mut c = s.connect().await;
    let first = c.next().await;
    assert_eq!(first["type"], "state");
    assert_eq!(first["state"], s.get("/state").await.1);
    let rev = first["state"]["rev"].as_u64().unwrap();

    c.say(json!({"type": "hello", "client": "test"})).await;
    c.command("17", "take", json!({"kind": "cut"})).await;
    let change = c.next().await;
    assert_eq!(
        (&change["type"], &change["rev"]),
        (&json!("change"), &json!(rev + 1))
    );
    assert_eq!(change["set"]["program"], "cam2");
    assert_eq!(change["set"]["tally"]["program"], json!(["cam2"]));
    assert_eq!(change["set"].get("sources"), None, "only what changed");
    assert_eq!(
        c.next().await,
        json!({"type": "result", "id": "17", "ok": true, "rev": rev + 1})
    );
}

#[tokio::test]
async fn everybody_sees_what_one_client_did() {
    let s = server().await;
    let (mut a, mut b) = (s.connect().await, s.connect().await);
    a.next().await;
    b.next().await;
    s.post("/preview", json!({"source": "cam7"})).await;
    let seen = a.next().await;
    assert_eq!(seen["set"]["preview"], "cam7");
    assert_eq!(b.next().await, seen);
}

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

#[tokio::test]
async fn wrong_messages_get_an_answer_and_the_connection_stays() {
    let s = server().await;
    let mut c = s.connect().await;
    c.next().await;
    c.command("1", "preview", json!({"source": "cam9"})).await;
    let r = c.next().await;
    assert_eq!((&r["type"], &r["id"]), (&json!("result"), &json!("1")));
    assert_eq!(r["error"]["code"], "unknown_source");

    c.command("2", "explode", json!({})).await;
    let r = c.next().await;
    assert_eq!((&r["type"], &r["id"]), (&json!("result"), &json!("2")));
    assert_eq!(r["error"]["code"], "bad_request");

    c.say(json!({"type": "command", "id": 3, "name": "take", "args": {"kind": "cut"}}))
        .await;
    let r = c.next().await;
    assert_eq!((&r["type"], &r["id"]), (&json!("result"), &json!("3")));
    assert_eq!(r["error"]["code"], "bad_request");

    c.say_text("take!").await;
    let r = c.next().await;
    assert_eq!(r["type"], "error");
    assert_eq!(r["error"]["code"], "bad_request");

    c.say(json!({"type": "state"})).await;
    assert_eq!(c.next().await["type"], "state");
}

#[tokio::test]
async fn a_long_message_is_read_and_an_endless_one_is_not() {
    let s = server().await;
    let mut c = s.connect().await;
    c.next().await;
    c.say(json!({"type": "hello", "client": "x".repeat(200 * 1024)}))
        .await;
    c.say(json!({"type": "state"})).await;
    assert_eq!(c.next().await["type"], "state");
    c.say(json!({"type": "hello", "client": "x".repeat(300 * 1024)}))
        .await;
    while c.try_next().await.is_some() {}
}

#[tokio::test]
async fn a_sign_of_life_comes_every_second() {
    let s = server().await;
    let mut c = s.connect().await;
    let rev = c.next().await["state"]["rev"].clone();
    let start = tokio::time::Instant::now();
    for _ in 0..3 {
        let alive = c.try_next().await.unwrap();
        assert_eq!(alive, json!({"type": "alive", "rev": rev}));
    }
    // The first comes at once.
    let took = start.elapsed();
    let wanted = Duration::from_millis(1500)..Duration::from_millis(3000);
    assert!(wanted.contains(&took), "{took:?}");
}

#[tokio::test]
async fn a_slow_client_gets_the_whole_state_again() {
    let s = server().await;
    let mut c = Client::connect_narrow(listen_narrow(s.link.clone())).await;
    let mut layout = s.link.watch().await.unwrap().state.views[&ViewId::Multiview].clone();
    // The client reads nothing while more changes come than the queue (256) and the network hold.
    // They must all come before the server gives the client up, also on a busy computer.
    for n in 0..350 {
        layout.areas[2].fields[17].source = [None, Some("cam1".into())][n % 2].clone();
        let outcome = s.link.set_view(ViewId::Multiview, layout.clone()).await;
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    }
    let last = s.link.watch().await.unwrap().state.rev;

    let (mut states, mut rev) = (0, 0);
    while rev < last {
        let message = c.next().await;
        if message["type"] == "state" {
            states += 1;
            rev = message["state"]["rev"].as_u64().unwrap();
        } else {
            rev += 1;
            assert_eq!(message["rev"], rev, "a gap without a new state");
        }
    }
    assert!(states > 1, "nothing was missed, so the test shows nothing");
}

/// What is sent by a client whose network stands still would come and be done when nobody expects it any more.
#[tokio::test]
async fn a_client_that_is_not_heard_is_given_up() {
    let s = server().await;
    let mut client = s.connect().await;
    let mut silent = s.connect().await;
    let start = Instant::now();
    // Who reads answers the pings of the server by itself, and that is enough.
    while start.elapsed() < Duration::from_secs(5) {
        assert!(client.try_next().await.is_some(), "a client was given up");
    }
    // The other one has read nothing. It hears the end only now, and nothing it says is done.
    let take = json!({"type": "command", "id": "1", "name": "take", "args": {"kind": "cut"}});
    let _ = silent.0.send(Message::text(take.to_string())).await;
    while let Some(message) = silent.try_next().await {
        assert_ne!(message["type"], "result", "{message}");
    }
    assert_eq!(s.get("/state").await.1["program"], "cam1");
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

#[tokio::test]
async fn a_web_page_from_the_strih_may_connect() {
    let s = server().await;
    for host in [
        "10.77.9.204",
        "[fd00::1]",
        "strih-snv",
        "Strih-SNV.lan",
        "strih.newlevel.media",
    ] {
        // The page may be another service of the strih, so the port does not matter.
        let origin = format!("http://{host}:8770");
        let host = format!("{host}:8780");
        assert_eq!(connect_from(&s, &origin, &host).await, Ok(()), "{host}");
    }
}

#[tokio::test]
async fn a_web_page_from_elsewhere_is_refused() {
    let s = server().await;
    for (origin, host) in [
        ("https://example.com", "10.77.9.204:8780"),
        ("http://10.77.9.205", "10.77.9.204:8780"),
        ("null", "10.77.9.204:8780"),
        // A name of the attacker that was moved to the address of the strih.
        ("http://evil.example:8780", "evil.example:8780"),
        ("http://evilnewlevel.media", "evilnewlevel.media"),
    ] {
        let refused = connect_from(&s, origin, host).await;
        assert_eq!(refused, Err(StatusCode::FORBIDDEN), "{origin}");
    }
}

#[tokio::test]
async fn a_client_of_a_dead_vswitcher_is_let_go() {
    let (link, requests) = Link::new();
    drop(requests);
    let mut c = Client::connect(listen(link).await).await;
    assert_eq!(c.try_next().await, None::<Value>);
}
