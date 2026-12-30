//! The simulator as it is started on a box: a process of its own.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio_tungstenite::connect_async;
use wstack_view::message::{Message, State};

struct Process {
    child: Child,
    url: String,
}

impl Process {
    fn start(store: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_vswitcher-sim"))
            .args(["--listen", "127.0.0.1:0", "--box", "sim-test", "--store"])
            .arg(store)
            .args(["--multiview", "/proc/vswitcher/live.sock"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let url = lines
            .find_map(|line| Some(line.unwrap().split_once("listening at ")?.1.to_string()))
            .expect("it ended without listening");
        // Somebody has to take the rest of the log, or the process would wait at a full pipe.
        std::thread::spawn(move || lines.for_each(drop));
        Self { child, url }
    }

    /// Asks it to stop as systemd does, and waits for its end.
    fn stop(mut self) {
        let id = self.child.id().to_string();
        assert!(Command::new("kill").arg(id).status().unwrap().success());
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "it does not stop");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    async fn state(&self) -> Value {
        let url = format!("{}/api/v1/state", self.url);
        reqwest::get(url).await.unwrap().json().await.unwrap()
    }

    async fn put(&self, path: &str, body: Value) -> u16 {
        let url = format!("{}{path}", self.url);
        let answer = reqwest::Client::new().put(url).json(&body).send();
        answer.await.unwrap().status().as_u16()
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The page of shading is made with it.
#[tokio::test]
async fn the_sound_of_the_program_is_there_to_hear() {
    let store = Store::new("sound");
    let p = Process::start(&store.0);
    let url = p.url.replace("http", "ws") + "/api/v1/listen/program";
    let mut page = connect_async(url).await.unwrap().0;
    let packets = async {
        let mut came = 0;
        while came < 10 {
            came += usize::from(page.next().await.unwrap().unwrap().is_binary());
        }
    };
    let came = tokio::time::timeout(Duration::from_secs(20), packets).await;
    came.expect("there is no sound");
}

struct Store(PathBuf);

impl Store {
    fn new(name: &str) -> Self {
        let file = format!("vswitcher-sim-{name}-{}.json", std::process::id());
        Self(std::env::temp_dir().join(file))
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[tokio::test]
async fn a_camera_is_lost_and_comes_back() {
    let store = Store::new("signal");
    let p = Process::start(&store.0);
    let state = p.state().await;
    assert_eq!(state["box"], "sim-test");
    assert_eq!(state["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(state["alerts"], json!([]));

    let path = "/sim/sources/cam6/signal";
    assert_eq!(p.put(path, json!({"signal": "lost"})).await, 204);
    assert_eq!(p.state().await["alerts"][0]["text"], "Cam 6 nemá obraz");
    assert_eq!(p.put(path, json!({"signal": "ok"})).await, 204);
    assert_eq!(p.state().await["alerts"], json!([]));
    let unknown = "/sim/sources/cam9/signal";
    assert_eq!(p.put(unknown, json!({"signal": "ok"})).await, 400);
}

/// The page in the browser tests gets its picture like that.
#[tokio::test]
async fn the_live_picture_is_looked_for_at_the_given_socket() {
    let store = Store::new("live");
    let p = Process::start(&store.0);
    let url = p.url.replace("http", "ws") + "/api/v1/views/multiview/live";
    let mut page = connect_async(url).await.unwrap().0;
    let said = async {
        loop {
            let said = page.next().await.unwrap().unwrap().into_data();
            match Message::decode(&said).unwrap() {
                Message::Status(State::Starting, _) => {}
                other => break format!("{other:?}"),
            }
        }
    };
    let said = tokio::time::timeout(Duration::from_secs(20), said).await;
    let said = said.unwrap();
    assert!(said.contains("/proc/vswitcher/live.sock"), "{said}");
}

#[tokio::test]
async fn settings_are_there_after_a_restart() {
    let store = Store::new("restart");
    let p = Process::start(&store.0);
    let settings = json!({
        "fadeMs": 900, "cgFadeMs": 300, "names": [{"id": "cam1", "name": "Pult"}]
    });
    assert_eq!(p.put("/api/v1/settings", settings).await, 200);
    p.stop();

    let p = Process::start(&store.0);
    let state = p.state().await;
    assert_eq!(state["sources"][0]["name"], "Pult");
    assert_eq!(state["cg"]["presenter"]["fadeMs"], 300);
}

#[test]
fn a_client_that_never_finishes_does_not_hold_the_end() {
    let store = Store::new("held");
    let p = Process::start(&store.0);
    let address = p.url.strip_prefix("http://").unwrap();
    let mut client = std::net::TcpStream::connect(address).unwrap();
    client
        .write_all(b"POST /api/v1/take HTTP/1.1\r\nhost: x\r\n")
        .unwrap();
    std::thread::sleep(Duration::from_millis(100));
    p.stop();
}

#[tokio::test]
async fn a_change_that_cannot_be_stored_is_in_use_and_everybody_hears_of_it() {
    let p = Process::start(Path::new("/proc/vswitcher/none.json"));
    let settings = json!({"fadeMs": 900, "cgFadeMs": 300, "names": []});
    assert_eq!(p.put("/api/v1/settings", settings).await, 200);
    let start = Instant::now();
    loop {
        let state = p.state().await;
        assert_eq!(state["cg"]["presenter"]["fadeMs"], 300);
        if state["alerts"][0]["code"] == "not_stored" {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{state}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_damaged_store_does_not_stop_the_start() {
    let store = Store::new("damaged");
    std::fs::write(&store.0, "{").unwrap();
    let p = Process::start(&store.0);
    let state = p.state().await;
    assert_eq!(state["alerts"][0]["code"], "settings_incomplete");
    let aside = store.0.with_extension("damaged");
    assert_eq!(std::fs::read_to_string(&aside).unwrap(), "{");
    std::fs::remove_file(aside).unwrap();
}
