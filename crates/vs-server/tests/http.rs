//! The API over real HTTP, with a real mixer behind it.

mod common;

use common::{ask, listen, server};
use serde_json::{Value, json};
use vs_api::{Signal, SourceId};
use vs_server::Link;

#[tokio::test]
async fn a_command_changes_the_state_everybody_reads() {
    let s = server().await;
    let (status, before) = s.get("/state").await;
    assert_eq!(status, 200);
    assert_eq!(before["box"], "test-box");
    let (status, done) = s.post("/take", json!({"kind": "cut"})).await;
    assert_eq!(status, 200);
    assert_eq!(done["ok"], true);
    let (_, after) = s.get("/state").await;
    assert_eq!(after["program"], before["preview"]);
    assert_eq!(after["preview"], before["program"]);
    assert_eq!(after["rev"], done["rev"]);
}

#[tokio::test]
async fn every_command_does_its_own_work() {
    let s = server().await;
    let cases = [
        (
            "/preview",
            json!({"source": "cam6"}),
            "/preview",
            json!("cam6"),
        ),
        (
            "/program",
            json!({"source": "bible", "kind": "cut"}),
            "/program",
            json!("bible"),
        ),
        (
            "/cg/sp-program",
            json!({"on": true, "fadeMs": 0}),
            "/cg/sp-program/state",
            json!("on"),
        ),
        (
            "/cg/presenter",
            json!({"on": true, "fadeMs": 10_000}),
            "/cg/presenter/state",
            json!("fading-in"),
        ),
        (
            "/moderatori",
            json!({"camera": "cam7"}),
            "/moderatori/camera",
            json!("cam7"),
        ),
        (
            "/grading",
            json!({"source": "program"}),
            "/grading/source",
            json!("program"),
        ),
        ("/crew", json!({"cam4": true}), "/crew/cam4", json!(true)),
        (
            "/recording",
            json!({"active": true}),
            "/recording/active",
            json!(true),
        ),
    ];
    for (path, body, place, wanted) in cases {
        let (_, before) = s.get("/state").await;
        assert_ne!(
            before.pointer(place),
            Some(&wanted),
            "{path} changes nothing"
        );
        assert_eq!(s.post(path, body).await.0, 200, "{path}");
        let (_, after) = s.get("/state").await;
        assert_eq!(after.pointer(place), Some(&wanted), "{path}");
    }
}

#[tokio::test]
async fn a_page_loads_again() {
    let s = server().await;
    let bible = SourceId::from("bible");
    s.control.set_signal(bible, Signal::Lost).await.unwrap();
    assert_eq!(s.get("/state").await.1["alerts"][0]["source"], "bible");
    let (status, _) = s.send("POST", "/sources/bible/reload", None).await;
    assert_eq!(status, 200);
    assert_eq!(s.get("/state").await.1["alerts"], json!([]));
}

#[tokio::test]
async fn every_failure_has_the_same_shape() {
    let s = server().await;
    let cases = [
        (
            "POST",
            "/preview",
            json!({"source": "cam9"}),
            404,
            "unknown_source",
        ),
        (
            "POST",
            "/moderatori",
            json!({"camera": "bible"}),
            400,
            "wrong_kind",
        ),
        (
            "POST",
            "/preview",
            json!({"from": "cam1"}),
            400,
            "bad_request",
        ),
        (
            "POST",
            "/cg/lower-third",
            json!({"on": true}),
            404,
            "not_found",
        ),
        ("POST", "/nothing", json!({}), 404, "not_found"),
        ("GET", "/views/other", Value::Null, 404, "not_found"),
        (
            "POST",
            "/sources/cam1/reload",
            Value::Null,
            400,
            "wrong_kind",
        ),
    ];
    for (method, path, body, status, code) in cases {
        let (got, answer) = s.send(method, path, Some(body)).await;
        assert_eq!((got, &answer["ok"]), (status, &json!(false)), "{path}");
        assert_eq!(answer["error"]["code"], code, "{path}");
        assert!(answer["error"]["message"].as_str().unwrap().len() > 5);
    }
}

#[tokio::test]
async fn a_second_fade_gets_409() {
    let s = server().await;
    let fade = json!({"kind": "fade", "durationMs": 10_000});
    assert_eq!(s.post("/take", fade.clone()).await.0, 200);
    let (status, answer) = s.post("/take", fade).await;
    assert_eq!(status, 409);
    assert_eq!(answer["error"]["code"], "transition_active");
}

#[tokio::test]
async fn a_body_that_is_not_json_is_refused() {
    let s = server().await;
    let url = format!("http://{}/api/v1/take", s.address);
    let client = reqwest::Client::new();
    // A form or plain text is what a foreign web page could send without asking first.
    let plain = client.post(&url).body(r#"{"kind":"cut"}"#).send();
    let plain = plain.await.unwrap();
    assert_eq!(plain.status(), 400);
    let answer: Value = plain.json().await.unwrap();
    assert_eq!(answer["error"]["code"], "bad_request");
    assert_eq!(s.get("/state").await.1["program"], "cam1");
}

#[tokio::test]
async fn a_source_without_a_picture_comes_with_a_warning() {
    let s = server().await;
    let lost = s.control.set_signal("cam2".into(), Signal::Lost);
    lost.await.unwrap();
    let (status, done) = s.post("/take", json!({"kind": "cut"})).await;
    assert_eq!((status, &done["warning"]), (200, &json!("no_signal")));
}

#[tokio::test]
async fn a_layout_is_read_changed_and_checked() {
    let s = server().await;
    let (status, mut layout) = s.get("/views/shading").await;
    assert_eq!((status, &layout["width"]), (200, &json!(2560)));
    layout["areas"][0]["fields"][0] = json!({"source": "cam7", "falseColor": "arri"});
    let put = s.send("PUT", "/views/shading", Some(layout.clone())).await;
    assert_eq!(put.0, 200);
    assert_eq!(s.get("/views/shading").await.1, layout);
    assert_eq!(s.get("/state").await.1["views"]["shading"], layout);

    layout["areas"][0]["cols"] = json!(2);
    let (status, answer) = s.send("PUT", "/views/shading", Some(layout)).await;
    assert_eq!(
        (status, &answer["error"]["code"]),
        (400, &json!("bad_request"))
    );
}

#[tokio::test]
async fn settings_are_read_changed_and_checked() {
    let s = server().await;
    let (status, mut settings) = s.get("/settings").await;
    assert_eq!((status, &settings["fadeMs"]), (200, &json!(500)));
    settings["fadeMs"] = json!(800);
    settings["names"][0]["name"] = json!("Ľavá");
    let put = s.send("PUT", "/settings", Some(settings.clone())).await;
    assert_eq!(put.0, 200);
    assert_eq!(s.get("/settings").await.1, settings);
    assert_eq!(s.get("/state").await.1["sources"][0]["name"], "Ľavá");

    settings["cgFadeMs"] = json!(60_000);
    let (status, _) = s.send("PUT", "/settings", Some(settings)).await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn status_says_the_version_and_the_time_it_runs() {
    let s = server().await;
    let url = format!("http://{}/api/status", s.address);
    let status: Value = reqwest::get(url).await.unwrap().json().await.unwrap();
    assert_eq!(status["name"], "vswitcher");
    assert_eq!(status["version"], "9.8.7");
    assert_eq!(status["box"], "test-box");
    assert!(status["uptimeS"].as_u64().unwrap() < 60);
}

#[tokio::test]
async fn a_mixer_that_is_gone_gives_503() {
    let (link, requests) = Link::new();
    drop(requests);
    let address = listen(link).await;
    for (method, path, body) in [
        ("GET", "/state", None),
        ("GET", "/settings", None),
        ("GET", "/views/crew", None),
        ("POST", "/take", Some(json!({"kind": "cut"}))),
    ] {
        let (status, answer) = ask(address, method, path, body).await;
        assert_eq!(status, 503, "{path}");
        assert_eq!(answer["error"]["code"], "unavailable");
    }
}

#[tokio::test(start_paused = true)]
async fn a_mixer_that_hangs_is_given_up() {
    let (link, _requests) = Link::new();
    let failed = link.settings().await.unwrap_err();
    assert_eq!(failed.error.message, "the mixer does not answer");
}
