//! What the documentation says is what the server does.

use crate::common::server;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use vs_api::{
    ClientMessage, CountedSound, Outcome, Performance, Reception, ServerMessage, Settings, State,
};

const TEXT: &str = include_str!("../../../../docs/API.md");

fn block(name: &str) -> &'static str {
    let start = format!("```json {name}\n");
    let after = TEXT.split_once(&start).expect(name).1;
    after.split_once("```").unwrap().0
}

/// Reads an example and writes it again. A field the code does not know would be lost.
fn check<T: DeserializeOwned + Serialize>(example: &str) {
    let value: Value = serde_json::from_str(example).expect(example);
    let read: T = serde_json::from_value(value.clone()).expect(example);
    assert_eq!(serde_json::to_value(read).unwrap(), value);
}

#[tokio::test]
async fn the_example_of_the_state_is_whole() {
    let example = block("state");
    check::<State>(example);
    let example: Value = serde_json::from_str(example).unwrap();
    let s = server().await;
    s.set_stream("http://stream.example/status").await;
    let (_, real) = s.get("/state").await;
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&example), keys(&real));
}

#[tokio::test]
async fn the_example_of_the_performance_is_whole() {
    check::<Performance>(block("performance"));
    let mut example: Value = serde_json::from_str(block("performance")).unwrap();
    let (_, real) = server().await.get("/performance").await;
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    // Nothing was missed there, and there is nothing to set up.
    for only_here in ["missedAt", "readyAt"] {
        let at = example.as_object_mut().unwrap().remove(only_here);
        assert!(at.is_some_and(|at| at.is_string()));
    }
    assert_eq!(keys(&example), keys(&real));
    assert_eq!(keys(&example["computer"]), keys(&real["computer"]));
    assert_eq!(keys(&example["stream"]), keys(&real["stream"]));
    for list in ["seconds", "cameras"] {
        assert_eq!(keys(&example[list][0]), keys(&real[list][0]));
    }
}

#[tokio::test]
async fn the_examples_of_the_cameras_the_sound_and_the_status_are_whole() {
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    let s = server().await;
    check::<Vec<Reception>>(block("cameras"));

    check::<CountedSound>(block("sound"));
    let example: Value = serde_json::from_str(block("sound")).unwrap();
    let (_, real) = s.get("/sound").await;
    assert_eq!(keys(&example), keys(&real));

    let example: Value = serde_json::from_str(block("status")).unwrap();
    let url = format!("http://{}/api/status", s.address);
    let real: Value = reqwest::get(url).await.unwrap().json().await.unwrap();
    assert_eq!(keys(&example), keys(&real));
    assert_eq!(keys(&example["machine"]), keys(&real["machine"]));
    assert_eq!(keys(&example["links"][0]), keys(&real["links"][0]));
    let words = |link: &Value| {
        let detail = link["detail"].as_str().unwrap();
        // Without its address.
        let words = detail.split_once(": ").unwrap().1;
        words.replace(char::is_numeric, "")
    };
    let ends = |v: &Value| {
        let links = v["links"].as_array().unwrap();
        [links.first(), links.last()].map(|link| words(link.unwrap()))
    };
    assert_eq!(ends(&example), ends(&real));
}

#[tokio::test]
async fn the_example_of_the_settings_can_be_sent() {
    let example = block("settings");
    check::<Settings>(example);
    let example: Value = serde_json::from_str(example).unwrap();
    let s = server().await;
    s.add_stream().await;
    let (status, answer) = s.send("PUT", "/settings", Some(example)).await;
    assert_eq!(status, 200, "{answer}");
    let (_, state) = s.get("/state").await;
    let sources = state["sources"].as_array().unwrap();
    let bible = sources.iter().find(|s| s["id"] == "bible").unwrap();
    assert_eq!(bible["address"], "http://bible.example/");
    assert_eq!(bible["zoom"], 150);
    let sp_program = sources.iter().find(|s| s["id"] == "sp-program").unwrap();
    assert_eq!(sp_program["transparent"], false);
    assert_eq!(state["stream"]["source"], "stream");
}

#[test]
fn the_messages_can_be_read() {
    let mut seen = 0;
    for line in block("messages").lines() {
        match line.split_once(": ").unwrap() {
            ("client", m) => check::<ClientMessage>(m),
            ("server", m) => check::<ServerMessage>(m),
            _ => panic!("{line}"),
        }
        seen += 1;
    }
    assert_eq!(seen, 25);
    block("answers").lines().for_each(check::<Outcome>);
}

#[tokio::test]
async fn the_requests_in_the_tables_work() {
    let mut sent = 0;
    // What one adds another one deletes.
    let s = server().await;
    for row in TEXT.lines().filter(|l| l.starts_with("| `")) {
        let cells: Vec<&str> = row.split('|').map(str::trim).collect();
        let (method, path) = cells[1].trim_matches('`').split_once(' ').unwrap();
        let mut bodies: Vec<Option<Value>> = cells[2]
            .split('`')
            .filter(|part| part.starts_with('{'))
            .map(|body| Some(serde_json::from_str(body).expect(body)))
            .collect();
        if bodies.is_empty() {
            bodies.push(None);
        }
        for body in bodies {
            let said = format!("{method} {path} {body:?}");
            let (status, answer) = s.send(method, path, body).await;
            assert_eq!(status, 200, "{said}: {answer}");
            sent += 1;
        }
    }
    assert_eq!(sent, 29 + 8);
}

#[tokio::test]
async fn the_server_describes_itself() {
    let s = server().await;
    let (_, api) = s.get("/openapi.json").await;
    assert_eq!(api["info"]["title"], "vswitcher");
    assert_eq!(api["info"]["version"], "9.8.7");
    let summary = "Controls and reads vswitcher on the strih";
    assert_eq!(api["info"]["summary"], summary);

    let at = |method: &str, path: &str, rest: &str| {
        let operation = &api["paths"][format!("/api/v1{path}")][method];
        assert!(operation.is_object(), "{method} {path} is not described");
        operation.pointer(rest).cloned()
    };
    assert!(at("get", "/ws", "/description").is_some());
    let summary = at("post", "/take", "/summary");
    assert_eq!(summary, Some(json!("Changes preview to program")));

    const JSON: &str = "content/application~1json/schema/$ref";
    let schema = |name: &str| Some(json!(format!("#/components/schemas/{name}")));
    let answer = |status: &str| format!("/responses/{status}/{JSON}");
    let body = format!("/requestBody/{JSON}");
    assert_eq!(at("post", "/take", &body), schema("TakeArgs"));
    assert_eq!(at("post", "/take", &answer("200")), schema("Done"));
    assert_eq!(at("post", "/take", &answer("default")), schema("Failed"));
    assert_eq!(at("get", "/state", &answer("200")), schema("State"));
    assert_eq!(at("get", "/state", &answer("default")), schema("Failed"));
    let of_a_scene = "/requestBody/content/application~1json/schema/$ref";
    let scene = at("put", "/scenes/{id}", of_a_scene);
    assert_eq!(scene, schema("SceneBody"));
    assert_eq!(
        at("delete", "/sources/{id}", &answer("200")),
        schema("Done")
    );
    let place = at("post", "/cg/{layer}", "/parameters/0/name");
    assert_eq!(place, Some(json!("layer")));

    let (_, messages) = s.get("/messages.json").await;
    assert!(messages["client"]["oneOf"].is_array());
    assert!(messages["server"]["oneOf"].is_array());
}

#[tokio::test]
async fn the_page_to_read_opens_from_the_root() {
    let s = server().await;
    let page = reqwest::get(format!("http://{}/", s.address)).await;
    let page = page.unwrap();
    assert_eq!(page.url().path(), "/api/v1/docs");
    // It has buttons that send commands, so nobody may lay it under something else.
    let frames = page.headers()["content-security-policy"].clone();
    assert_eq!(frames, "frame-ancestors 'self'");
    let text = page.text().await.unwrap();
    assert!(text.contains("vswitcher API"));
    // Without this the page takes its fonts from the internet, and the strih may have none.
    assert!(text.contains("url: '/api/v1/openapi.json', withDefaultFonts: false"));
    assert!(text.contains("rel=\"icon\" href=\"data:,\""));
}
