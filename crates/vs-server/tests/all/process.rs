//! The server as it is started on a box: a process of its own, beside the one that owns vswitcher.

use std::fs::Permissions;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::net::UnixListener;
use tokio::time::{sleep, timeout};
use vs_api::StreamSetting;
use vs_link::Questions;
use wstack_view::message::State;

use crate::listen::{Page, play};
use crate::stream::{Answer, Computer};

struct Process {
    child: Child,
    url: String,
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Process {
    fn start(folder: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_vswitcher-server"))
            .args(["--listen", "127.0.0.1:0", "--link"])
            .arg(folder.join("engine.sock"))
            .arg("--machine")
            .arg(folder.join("machine.json"))
            .args(["--parts", "vswitcher.target"])
            .arg("--multiview")
            .arg(folder.join("live.sock"))
            // As the unit says it.
            .env("VSWITCHER_SOUND", folder.join("sound.sock"))
            // For the program that stands for `systemctl`.
            .env("PATH", folder)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let address = lines.find_map(|line| {
            let line = line.unwrap();
            let (_, address) = line.split_once("listening at ")?;
            Some(address.to_owned())
        });
        std::thread::spawn(move || lines.for_each(drop));
        Self {
            child,
            url: address.expect("it ended without listening"),
        }
    }

    async fn get(&self, path: &str) -> Value {
        let answer = reqwest::get(format!("{}{path}", self.url)).await;
        answer.unwrap().json().await.unwrap()
    }
}

#[tokio::test]
async fn the_server_runs_without_the_engine_and_finds_it_when_it_comes() {
    let folder = tempfile::tempdir().unwrap();
    let machine = json!({"name": "strih-snv", "venue": "snv", "addresses": ["10.77.9.22"]});
    std::fs::write(folder.path().join("machine.json"), machine.to_string()).unwrap();
    let systemctl = folder.path().join("systemctl");
    std::fs::write(&systemctl, "#!/bin/sh\necho active\n").unwrap();
    std::fs::set_permissions(&systemctl, Permissions::from_mode(0o755)).unwrap();
    let server = Process::start(folder.path());
    let status = server.get("/api/status").await;
    assert_eq!(status["health"], "bad");
    assert_eq!(status["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(status["machine"]["name"], "strih-snv");
    assert_eq!(status["switchable"], true);
    let answer = server.get("/api/v1/state").await;
    assert_eq!(answer["error"]["code"], "unavailable");
    // The program with the live picture does not run here either, and it is looked for.
    let live = server.url.replace("http", "ws") + "/api/v1/views/multiview/live";
    let mut page = tokio_tungstenite::connect_async(live).await.unwrap().0;
    assert_eq!(crate::live::first(&mut page).await, State::NoProgram);

    for _ in 0..2 {
        // The engine, and then the next one.
        let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
        let socket = vs_link::bind(&folder.path().join("engine.sock")).unwrap();
        let engine = tokio::spawn(vs_link::serve(socket, simulator.unwrap().link));
        let end = Instant::now() + Duration::from_secs(10);
        while server.get("/api/status").await["health"] != "ok" {
            assert!(Instant::now() < end, "it does not find the engine");
            sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(server.get("/api/v1/state").await["box"], "test-box");
        let cameras = server.get("/api/v1/cameras").await;
        assert_eq!(cameras.as_array().unwrap().len(), 7);
        assert_eq!(
            (&cameras[4]["camera"], &cameras[4]["way"]),
            (&json!("cam5"), &json!("jpeg-xs"))
        );
        engine.abort();
        let _ = engine.await;
        assert_eq!(server.get("/api/status").await["health"], "bad");
    }
}

#[tokio::test]
async fn the_server_takes_the_sound_where_its_unit_says() {
    let folder = tempfile::tempdir().unwrap();
    let media = UnixListener::bind(folder.path().join("sound.sock")).unwrap();
    let server = Process::start(folder.path());
    let address = server.url.replace("http://", "");
    let mut page = Page::open(&format!("{address}/api/v1/listen/program")).await;
    let taken = timeout(Duration::from_secs(10), media.accept()).await;
    let (mut listener, _) = taken.expect("nobody takes it").unwrap();
    tokio::select! {
        [left, right] = page.hears(10) => assert!(left > 0.4 && right > 0.2, "{left} {right}"),
        ended = play(&mut listener) => panic!("{ended:?}"),
    }
}

#[tokio::test]
async fn the_server_asks_the_stream_computer() {
    let folder = tempfile::tempdir().unwrap();
    let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
    let link = simulator.unwrap().link;
    let socket = vs_link::bind(&folder.path().join("engine.sock")).unwrap();
    tokio::spawn(vs_link::serve(socket, link.clone()));
    let computer = Computer::new(Answer::good(true, true)).await;
    let mut settings = link.settings().await.unwrap();
    settings.stream = Some(Some(StreamSetting {
        source: "sp-program".into(),
        status: computer.url.clone(),
    }));
    link.set_settings(settings).await;

    let server = Process::start(folder.path());
    let end = Instant::now() + Duration::from_secs(10);
    let live = json!({"source": "sp-program", "live": "yes"});
    while server.get("/api/v1/state").await["stream"] != live {
        assert!(Instant::now() < end, "it does not ask");
        sleep(Duration::from_millis(20)).await;
    }
}
