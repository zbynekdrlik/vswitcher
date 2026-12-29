//! The page for a browser.

use std::borrow::Cow;

use reqwest::{Method, StatusCode};
use tokio::net::TcpListener;
use vs_server::{About, Files, router};

/// A server with this page. Gives where it is.
async fn server(page: Option<Files>) -> String {
    let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
    let about = About {
        page,
        ..About::new("9.8.7", "test-box")
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = router(about, simulator.unwrap().link);
    tokio::spawn(vs_server::serve(listener, router, std::future::pending()));
    format!("http://{address}")
}

fn files(name: &str) -> Option<Cow<'static, [u8]>> {
    let names = [
        "index.html",
        "vs-ui-9111b446f7f10398.js",
        "vs-ui-37821a3af9b6da2f_bg.wasm",
        "vs-ui-b93b68011306b70_bg.wasm",
        "style-a6470eb0395017c4.css",
        "Barlow-SemiBold.ttf",
        "icons/192.png",
        "icons/icon.svg",
        "manifest.webmanifest",
        "sw.js",
        "LICENSE",
        "not-a-sum-of-anything.js",
        "of-sixteen-abcdefghijklmnop.js",
        "short-cafe.js",
    ];
    let name = names.into_iter().find(|it| *it == name)?;
    Some(name.as_bytes().into())
}

#[tokio::test]
async fn a_browser_gets_the_page_and_knows_what_it_may_keep() {
    let server = server(Some(files as Files)).await;
    let for_ever = "public, max-age=31536000, immutable";
    let day = "public, max-age=86400";
    for (path, name, kind, keep) in [
        ("/", "index.html", "text/html; charset=utf-8", "no-cache"),
        (
            "/index.html",
            "index.html",
            "text/html; charset=utf-8",
            "no-cache",
        ),
        (
            "/vs-ui-9111b446f7f10398.js",
            "",
            "text/javascript; charset=utf-8",
            for_ever,
        ),
        (
            "/vs-ui-37821a3af9b6da2f_bg.wasm",
            "",
            "application/wasm",
            for_ever,
        ),
        (
            "/style-a6470eb0395017c4.css",
            "",
            "text/css; charset=utf-8",
            for_ever,
        ),
        ("/Barlow-SemiBold.ttf", "", "font/ttf", day),
        ("/icons/192.png", "", "image/png", day),
        ("/icons/icon.svg", "", "image/svg+xml", "no-cache"),
        (
            "/manifest.webmanifest",
            "",
            "application/manifest+json",
            "no-cache",
        ),
        ("/sw.js", "", "text/javascript; charset=utf-8", "no-cache"),
        ("/LICENSE", "", "application/octet-stream", "no-cache"),
        (
            "/not-a-sum-of-anything.js",
            "",
            "text/javascript; charset=utf-8",
            "no-cache",
        ),
        (
            "/of-sixteen-abcdefghijklmnop.js",
            "",
            "text/javascript; charset=utf-8",
            "no-cache",
        ),
        (
            "/short-cafe.js",
            "",
            "text/javascript; charset=utf-8",
            "no-cache",
        ),
    ] {
        let answer = reqwest::get(format!("{server}{path}")).await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK, "{path}");
        let header = |name: &str| answer.headers()[name].to_str().unwrap().to_owned();
        assert_eq!(header("content-type"), kind, "{path}");
        assert_eq!(header("cache-control"), keep, "{path}");
        // A page from elsewhere could lay it under something else that people click on.
        let framed = header("content-security-policy");
        assert_eq!(framed, "frame-ancestors 'self'", "{path}");
        let name = if name.is_empty() { &path[1..] } else { name };
        assert_eq!(answer.text().await.unwrap(), name);
    }
}

#[tokio::test]
async fn only_the_head_of_the_page_is_given_when_it_is_asked_for() {
    let server = server(Some(files as Files)).await;
    let ask = reqwest::Client::new().request(Method::HEAD, format!("{server}/"));
    let answer = ask.send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.headers()["content-type"], "text/html; charset=utf-8");
    assert_eq!(answer.text().await.unwrap(), "");
}

#[tokio::test]
async fn what_is_no_file_of_the_page_is_not_found() {
    let server = server(Some(files as Files)).await;
    let missing = reqwest::get(format!("{server}/admin")).await.unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    let posted = reqwest::Client::new().request(Method::POST, format!("{server}/"));
    assert_eq!(posted.send().await.unwrap().status(), StatusCode::NOT_FOUND);
    // The API is where it was.
    let state = reqwest::get(format!("{server}/api/v1/state"))
        .await
        .unwrap();
    assert_eq!(state.status(), StatusCode::OK);
}

#[tokio::test]
async fn without_a_page_its_place_leads_to_the_description() {
    let server = server(None).await;
    let answer = reqwest::get(format!("{server}/")).await.unwrap();
    assert_eq!(answer.url().path(), "/api/v1/docs");
    assert_eq!(answer.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_browser_does_not_load_again_what_it_has() {
    let server = server(Some(files as Files)).await;
    // Trunk writes the sum of the program without zeros in front, so this one has 15 digits.
    let program = format!("{server}/vs-ui-b93b68011306b70_bg.wasm");
    let program = reqwest::get(program).await.unwrap();
    let kept = &program.headers()["cache-control"];
    assert_eq!(kept, "public, max-age=31536000, immutable");
    // The others are asked for each time, and come only when they changed.
    let first = reqwest::get(format!("{server}/")).await.unwrap();
    let mark = first.headers().get("etag").expect("nothing to know it by");
    let ask = reqwest::Client::new().get(format!("{server}/"));
    let again = ask.header("if-none-match", mark).send().await.unwrap();
    assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(again.text().await.unwrap(), "");
}
