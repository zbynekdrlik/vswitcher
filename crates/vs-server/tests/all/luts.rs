//! Own LUTs given to vswitcher as files.

use std::fmt::Write;
use std::time::Duration;

use crate::common::{ask, server, server_with};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::{sleep, timeout};
use vs_core::LutTable;

const NEGATIVE: &str = "LUT_1D_SIZE 2\n1 1 1\n0 0 0\n";

fn file(text: &str) -> Option<Value> {
    Some(json!({"name": "Negative", "text": text}))
}

#[tokio::test]
async fn a_lut_is_given_chosen_for_a_field_and_deleted() {
    let folder = tempfile::tempdir().unwrap();
    let s = server_with(Some(folder.path().join("vswitcher.json"))).await;
    let (status, done) = s.send("PUT", "/luts/negative", file(NEGATIVE)).await;
    assert_eq!(status, 200, "{done}");
    let (_, state) = s.get("/state").await;
    let lut = json!({"id": "negative", "name": "Negative", "points": 2});
    assert_eq!(state["luts"], json!([lut]));
    assert_eq!(state["rev"], done["rev"]);

    let field = "/views/shading/areas/1/fields/0/falseColor";
    let choose = json!({"area": 1, "field": 0, "falseColor": "lut:negative"});
    let (status, answer) = s.post("/views/shading/false-color", choose).await;
    assert_eq!(status, 200, "{answer}");
    let (_, state) = s.get("/state").await;
    assert_eq!(state.pointer(field), Some(&json!("lut:negative")));

    let mut only_new = file(NEGATIVE).unwrap();
    only_new["new"] = json!(true);
    let (status, answer) = s.send("PUT", "/luts/negative", Some(only_new)).await;
    assert_eq!((status, &answer["error"]["code"]), (409, &json!("exists")));

    let (status, _) = s.send("DELETE", "/luts/negative", None).await;
    assert_eq!(status, 200);
    let (_, state) = s.get("/state").await;
    assert_eq!(state["luts"], json!([]));
    assert_eq!(state.pointer(field), Some(&json!("off")));
    let (status, answer) = s.send("DELETE", "/luts/negative", None).await;
    let code = &answer["error"]["code"];
    assert_eq!((status, code), (404, &json!("not_found")));
}

/// The simulator stores as the engine does.
#[tokio::test]
async fn the_colours_of_the_file_are_what_is_stored() {
    let folder = tempfile::tempdir().unwrap();
    let s = server_with(Some(folder.path().join("vswitcher.json"))).await;
    let (status, _) = s.send("PUT", "/luts/negative", file(NEGATIVE)).await;
    assert_eq!(status, 200);
    let stored = folder.path().join("vswitcher.luts/negative.json");
    let read = async {
        while !stored.exists() {
            sleep(Duration::from_millis(10)).await;
        }
        std::fs::read(&stored).unwrap()
    };
    let read = timeout(Duration::from_secs(5), read).await.unwrap();
    let table: LutTable = serde_json::from_slice(&read).unwrap();
    let white = 1020 | 1020 << 10 | 1020 << 20;
    let colours = table.colours();
    assert_eq!((colours[0], colours.last()), (white, Some(&0)));
}

#[tokio::test]
async fn a_broken_lut_is_refused_and_the_answer_says_why() {
    let s = server().await;
    let id = "/luts/negative";
    let cases = [
        (id, "<html></html>", "LUT_3D_SIZE or LUT_1D_SIZE is missing"),
        (id, "LUT_1D_SIZE 2\n1 1 1\n0 0\n", "line 3"),
        (id, "LUT_1D_SIZE 2\n1 1 1\n", "1 colours instead of 2"),
        ("/luts/..%2Fvswitcher", NEGATIVE, "no id for a LUT"),
    ];
    for (path, text, why) in cases {
        let (status, answer) = s.send("PUT", path, file(text)).await;
        let error = &answer["error"];
        let code = &error["code"];
        assert_eq!((status, code), (400, &json!("bad_request")), "{path}");
        let message = error["message"].as_str().unwrap();
        assert!(message.contains(why), "{message}");
    }
    // Longer than anything that goes to vswitcher at once.
    let name = "a".repeat(5_000_000);
    for (name, why) in [
        (name.as_str(), "up to 64 letters"),
        (&name[..65], "up to 64 letters"),
        ("", "no name"),
    ] {
        let body = json!({"name": name, "text": NEGATIVE});
        let (status, answer) = s.send("PUT", id, Some(body)).await;
        let message = answer["error"]["message"].as_str().unwrap();
        assert!(status == 400 && message.contains(why), "{message}");
    }
    assert_eq!(s.get("/state").await.1["luts"], json!([]));
    let longest = json!({"name": "ž".repeat(64), "text": NEGATIVE});
    assert_eq!(s.send("PUT", id, Some(longest)).await.0, 200);
}

#[tokio::test]
async fn only_a_lut_can_be_so_long() {
    let s = server().await;
    let mut text = "LUT_3D_SIZE 65\n".to_owned();
    for n in 0..65 * 65 * 65 {
        let at = |n: usize| (n % 65) as f64 / 64.0;
        let [r, g, b] = [n, n / 65, n / 65 / 65].map(at);
        writeln!(text, "{r:.7} {g:.7} {b:.7}").unwrap();
    }
    assert!(text.len() > 8_000_000);
    let (status, answer) = s.send("PUT", "/luts/biggest", file(&text)).await;
    assert_eq!(status, 200, "{answer}");
    let (_, state) = s.get("/state").await;
    assert_eq!(state["luts"][0]["points"], 65);

    let refused = [
        ("PUT", "/luts/longer", file(&text.repeat(2))),
        ("PUT", "/settings", file(&text)),
    ];
    for (method, path, body) in refused {
        let (status, answer) = ask(s.address, method, path, body).await;
        let message = answer["error"]["message"].as_str().unwrap();
        assert!(
            status == 400 && message.contains("length limit"),
            "{path}: {message}"
        );
    }
}

/// Eight megabytes from a phone need more time than a command.
#[tokio::test]
async fn a_lut_can_come_slowly() {
    let s = server().await;
    let mut c = tokio::net::TcpStream::connect(s.address).await.unwrap();
    let body = file(NEGATIVE).unwrap().to_string();
    let head = format!(
        "PUT /api/v1/luts/negative HTTP/1.1\r\nhost: x\r\ncontent-type: application/json\r\n\
         content-length: {}\r\n\r\n",
        body.len()
    );
    let (first, rest) = body.split_at(20);
    c.write_all((head + first).as_bytes()).await.unwrap();
    sleep(Duration::from_secs(4)).await;
    c.write_all(rest.as_bytes()).await.unwrap();
    let mut answer = [0; 12];
    c.read_exact(&mut answer).await.unwrap();
    assert_eq!(&answer, b"HTTP/1.1 200");
}
