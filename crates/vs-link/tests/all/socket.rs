//! Two ends of the link, as in two processes: the server's leads to a socket, and the logic is behind it.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc::Receiver;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};
use vs_api::*;
use vs_core::{LutTable, Switcher};
use vs_desk::{Desk, strih};
use vs_link::{Kept, Link, Request, bind, serve};

use crate::log::Log;

const SOON: Duration = Duration::from_secs(5);

const RESENDS: Resends = Resends {
    resend_hold_ms: 27,
    asked: 8,
    asked_slices: 5,
    recovered: 7,
    too_late: 2,
};

/// The logic of vswitcher at a socket, without an engine.
struct Owner {
    folder: tempfile::TempDir,
    work: Vec<JoinHandle<()>>,
}

impl Owner {
    fn path(&self) -> PathBuf {
        self.folder.path().join("engine.sock")
    }

    fn start(&mut self) {
        let (link, mut requests) = Link::new();
        let mut desk = Desk::open(strih("test-box", "9.8.7"), None).unwrap();
        desk.set_cameras(vec![Reception {
            camera: "cam2".into(),
            way: Way::JpegXs,
            address: "0.0.0.0:7002".into(),
            signal: Signal::Ok,
            received: 45,
            damaged: Some(4),
            lost: None,
            left_out: None,
            has_signal: None,
            shown: 40,
            repeated: 3,
            dropped: 2,
            surplus: Some(1),
            off_clock: 1,
            latency_ms: Some(80),
            resends: Some(RESENDS),
        }]);
        desk.set_performance(Performance {
            slot_ms: 33.3,
            missed: 7,
            ..Performance::default()
        });
        let socket = bind(&self.path()).unwrap();
        self.work.push(tokio::spawn(serve(socket, link)));
        self.work.push(tokio::spawn(async move {
            while let Some(request) = requests.recv().await {
                desk.serve(request, 0, |_| None);
            }
        }));
    }

    /// As when the process ends: its connections end, and the socket stays as a file.
    async fn end(&mut self) {
        for work in self.work.drain(..).rev() {
            work.abort();
            let _ = work.await;
        }
    }
}

fn nobody() -> Owner {
    Owner {
        folder: tempfile::tempdir().unwrap(),
        work: Vec::new(),
    }
}

fn owner() -> Owner {
    let mut owner = nobody();
    owner.start();
    owner
}

fn preview(source: &str) -> Command {
    Command::Preview(PreviewArgs {
        source: source.into(),
    })
}

fn code(outcome: Outcome) -> ErrorCode {
    match outcome {
        Outcome::Failed(failed) => failed.error.code,
        Outcome::Done(done) => panic!("it was done: {done:?}"),
    }
}

/// The socket of somebody who answers as the test says.
fn silent() -> (tempfile::TempDir, PathBuf, Receiver<Request>) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("engine.sock");
    let (link, requests) = Link::new();
    tokio::spawn(serve(bind(&path).unwrap(), link));
    (folder, path, requests)
}

#[tokio::test]
async fn everything_that_is_asked_gets_there_and_back() {
    let owner = owner();
    let link = Link::to(owner.path());
    let mut watch = link.watch().await.unwrap();
    assert_eq!(watch.state.preview, "cam2".into());
    let layout = watch.state.views[&ViewId::Crew].clone();

    assert!(matches!(link.command(preview("cam3")).await, Outcome::Done(done) if done.rev > 0));
    let change = timeout(SOON, watch.changes.recv()).await.unwrap().unwrap();
    assert!(change.rev > watch.state.rev);
    assert_eq!(link.watch().await.unwrap().state.preview, "cam3".into());
    let unknown = link.command(preview("cam9")).await;
    assert_eq!(code(unknown), ErrorCode::UnknownSource);

    let cameras = link.cameras().await.unwrap();
    assert_eq!(cameras.len(), 1);
    let cam2 = &cameras[0];
    assert_eq!((cam2.address.as_str(), cam2.shown), ("0.0.0.0:7002", 40));
    assert_eq!(
        (cam2.received, cam2.damaged, cam2.lost),
        (45, Some(4), None)
    );
    assert_eq!((cam2.latency_ms, cam2.resends), (Some(80), Some(RESENDS)));
    let performance = link.performance().await.unwrap();
    assert_eq!((performance.slot_ms, performance.missed), (33.3, 7));
    let heard = link.sound().await.unwrap();
    assert_eq!((heard.sound.delay_ms, heard.counts), (64, None));
    let settings = Settings {
        fade_ms: 1200,
        ..link.settings().await.unwrap()
    };
    let done = link.set_settings(settings.clone()).await;
    assert!(matches!(done, Outcome::Done(_)), "{done:?}");
    assert_eq!(link.settings().await.unwrap(), settings);
    let new = Settings {
        fade_ms: 1234,
        ..settings.clone()
    };
    let read = Kept {
        settings: settings.clone(),
        scenes: link.watch().await.unwrap().state.scenes,
    };
    let change = |to: Settings| vec![Command::Settings(Box::new(to))];
    let replaced = link.replace(read.clone(), change(new.clone())).await;
    assert!(matches!(replaced, Some(Outcome::Done(_))), "{replaced:?}");
    let again = link.replace(read, change(settings)).await;
    assert_eq!(again, None, "they are others now");
    assert_eq!(link.settings().await.unwrap(), new);
    let done = link.set_view(ViewId::Crew, layout).await;
    assert!(matches!(done, Outcome::Done(_)), "{done:?}");

    let lut = Lut {
        id: "warm".into(),
        name: "Look".into(),
        points: 65,
    };
    let table = LutTable::of(|of| of);
    let give = |new| link.set_lut(lut.clone(), table.clone(), new);
    let done = give(true).await;
    assert!(matches!(done, Outcome::Done(_)), "{done:?}");
    assert_eq!(link.watch().await.unwrap().state.luts[0], lut);
    assert_eq!(code(give(true).await), ErrorCode::Exists);
    let done = give(false).await;
    assert!(matches!(done, Outcome::Done(_)), "{done:?}");
}

#[tokio::test]
async fn an_owner_that_ends_is_missed_and_found_again() {
    let mut owner = nobody();
    let link = Link::to(owner.path());
    let start = Instant::now();
    assert_eq!(
        link.settings().await.unwrap_err().error.code,
        ErrorCode::Unavailable
    );
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "it is known at once"
    );

    owner.start();
    let mut watch = link.watch().await.unwrap();
    owner.end().await;
    let end = timeout(SOON, watch.changes.recv()).await.unwrap();
    assert_eq!(end.unwrap_err(), RecvError::Closed);
    assert_eq!(
        code(link.command(preview("cam3")).await),
        ErrorCode::Unavailable
    );

    // What it left behind is in nobody's way.
    owner.start();
    assert!(matches!(
        link.command(preview("cam3")).await,
        Outcome::Done(_)
    ));
}

#[tokio::test]
async fn there_is_one_owner_and_only_its_user_gets_in() {
    let owner = owner();
    let mode = std::fs::metadata(owner.path())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let other = bind(&owner.path()).unwrap_err().to_string();
    assert!(other.contains("another vswitcher listens at"), "{other}");
    let link = Link::to(owner.path());
    assert!(link.settings().await.is_ok(), "the first one goes on");
    let nowhere = bind(Path::new("/nowhere/engine.sock"))
        .unwrap_err()
        .to_string();
    assert!(nowhere.contains("/nowhere/engine.sock"), "{nowhere}");
}

#[tokio::test]
async fn a_file_that_is_no_socket_stays() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.json");
    std::fs::write(&file, "keep me").unwrap();
    let why = bind(&file).unwrap_err().to_string();
    assert!(why.contains("settings.json"), "{why}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep me");
}

#[tokio::test]
async fn what_nobody_waits_for_is_seen_on_the_other_side() {
    let (_folder, path, mut requests) = silent();
    let link = Link::to(path);
    let asked = tokio::spawn({
        let link = link.clone();
        async move { link.command(preview("cam3")).await }
    });
    let request = timeout(SOON, requests.recv()).await.unwrap().unwrap();
    assert!(!request.is_abandoned());
    asked.abort();
    let end = Instant::now() + Duration::from_secs(1);
    while !request.is_abandoned() {
        assert!(Instant::now() < end, "it would still be done");
        sleep(Duration::from_millis(5)).await;
    }

    let watching = tokio::spawn({
        let link = link.clone();
        async move { link.watch().await }
    });
    let request = timeout(SOON, requests.recv()).await.unwrap().unwrap();
    watching.abort();
    let end = Instant::now() + Duration::from_secs(1);
    while !request.is_abandoned() {
        assert!(Instant::now() < end, "it still waits for the state");
        sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn a_client_that_has_gone_leaves_no_connection() {
    let mut owner = nobody();
    let (link, mut requests) = Link::new();
    owner
        .work
        .push(tokio::spawn(serve(bind(&owner.path()).unwrap(), link)));
    let far = Link::to(owner.path());
    let watching = tokio::spawn(async move { far.watch().await.unwrap() });
    let Some(Request::Watch { reply }) = requests.recv().await else {
        panic!("not asked");
    };
    let (changes, watched) = tokio::sync::broadcast::channel(4);
    let state = Switcher::new(strih("test-box", "9.8.7")).unwrap().state();
    reply
        .send(vs_link::Watch {
            state,
            changes: watched,
        })
        .unwrap();
    let watch = watching.await.unwrap();
    assert_eq!(changes.receiver_count(), 1);
    drop(watch);
    timeout(SOON, changes.closed())
        .await
        .expect("it is still passed on");
}

#[tokio::test]
async fn the_level_of_the_sound_is_answered_when_it_was_taken() {
    let mut owner = nobody();
    let (link, mut requests) = Link::new();
    owner
        .work
        .push(tokio::spawn(serve(bind(&owner.path()).unwrap(), link)));
    let channel = ChannelLevel {
        peak_db: -18.4,
        held_db: -12.0,
    };
    let level = Level {
        channels: [channel; 2],
        lufs: Some(-23.1),
    };
    let far = Link::to(owner.path());
    let telling = tokio::spawn(async move { far.level(level).await });
    let request = requests.recv().await;
    let Some(Request::Level { level: came, reply }) = request else {
        panic!("{request:?}");
    };
    assert_eq!(came, level);
    assert!(!telling.is_finished());
    let taken = Outcome::Done(Done {
        ok: true,
        rev: 7,
        warning: None,
    });
    reply.send(taken.clone()).unwrap();
    assert_eq!(telling.await.unwrap(), taken);
}

/// While a strih gets a new version, the server can be newer than the engine.
#[tokio::test]
async fn a_vswitcher_that_does_not_know_the_level_has_answered() {
    let (log, _guard) = Log::catch();
    let owner = nobody();
    let socket = UnixListener::bind(owner.path()).unwrap();
    let older = tokio::spawn(async move {
        loop {
            let (connection, _) = socket.accept().await.unwrap();
            let (reader, mut writer) = connection.into_split();
            let mut ask = String::new();
            BufReader::new(reader).read_line(&mut ask).await.unwrap();
            let text = "this vswitcher does not know it";
            let answer = Outcome::Failed(Failed::new(ErrorCode::NotSupported, text));
            let answer = serde_json::to_string(&answer).unwrap() + "\n";
            writer.write_all(answer.as_bytes()).await.unwrap();
        }
    });
    let link = Link::to(owner.path());
    let channel = ChannelLevel {
        peak_db: -9.0,
        held_db: -9.0,
    };
    let level = Level {
        channels: [channel; 2],
        lufs: None,
    };
    let Outcome::Failed(failed) = link.level(level).await else {
        panic!("it was not taken")
    };
    assert_eq!(failed.error.code, ErrorCode::NotSupported);
    assert!(!log.text().contains("does not answer"), "{}", log.text());
    older.abort();
}

#[tokio::test]
async fn a_newer_server_is_told_what_this_vswitcher_does_not_know() {
    let owner = owner();
    let connection = UnixStream::connect(owner.path()).await.unwrap();
    let (reader, mut writer) = connection.into_split();
    let ask = "{\"command\":{\"name\":\"dance\",\"args\":{}}}\n";
    writer.write_all(ask.as_bytes()).await.unwrap();
    let mut answer = String::new();
    let mut reader = BufReader::new(reader);
    reader.read_line(&mut answer).await.unwrap();
    let outcome: Outcome = serde_json::from_str(&answer).unwrap();
    assert_eq!(code(outcome), ErrorCode::NotSupported);
    // One answer is all.
    assert_eq!(reader.read(&mut [0; 8]).await.unwrap(), 0);
}

#[tokio::test]
async fn a_question_without_an_end_is_not_read_for_ever() {
    let owner = owner();
    let connection = UnixStream::connect(owner.path()).await.unwrap();
    let (mut reader, mut writer) = connection.into_split();
    let long = vec![b' '; 1 << 20];
    let sending = async { while writer.write_all(&long).await.is_ok() {} };
    timeout(SOON, sending).await.expect("it reads on and on");
    let mut answer = Vec::new();
    let end = timeout(SOON, reader.read_to_end(&mut answer)).await;
    end.expect("it holds the connection").ok();
}

#[tokio::test]
async fn that_vswitcher_does_not_answer_is_written_down_once() {
    let (log, _guard) = Log::catch();
    let mut owner = nobody();
    let link = Link::to(owner.path());
    for _ in 0..3 {
        assert!(link.settings().await.is_err());
    }
    owner.start();
    for _ in 0..3 {
        assert!(link.settings().await.is_ok());
    }
    owner.end().await;
    for _ in 0..3 {
        assert!(link.settings().await.is_err());
    }
    let text = log.text();
    let words = ["does not answer", "answers again", "does not answer"];
    let lines = text.lines().filter(|line| line.contains("answer"));
    assert_eq!(lines.clone().count(), 3, "{text}");
    assert!(
        lines.zip(words).all(|(line, words)| line.contains(words)),
        "{text}"
    );
}
