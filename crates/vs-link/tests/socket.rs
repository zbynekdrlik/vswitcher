//! Two ends of the link, as in two processes: the server's leads to a socket, and the logic is behind it.

use std::path::Path;
use std::time::Duration;

use tokio::time::timeout;
use vs_api::*;
use vs_core::LutTable;
use vs_desk::{Desk, strih};
use vs_link::{Kept, Link, Questions, bind, camera_socket, serve};

const SOON: Duration = Duration::from_secs(5);

const RESENDS: Resends = Resends {
    resend_hold_ms: 27,
    asked: 8,
    asked_slices: 5,
    recovered: 7,
    too_late: 2,
};

/// The logic of vswitcher at a socket, without an engine.
fn owner(path: &Path) {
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
    tokio::spawn(serve(bind(path).unwrap(), link));
    tokio::spawn(async move {
        while let Some(request) = requests.recv().await {
            desk.serve(request, 0, |_| None);
        }
    });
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

#[tokio::test]
async fn everything_that_is_asked_gets_there_and_back() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("engine.sock");
    owner(&path);
    let link = Link::to(path);
    let mut watch = link.watch().await.unwrap();
    assert_eq!(watch.state.preview, "cam2".into());
    let layout = watch.state.views[&ViewId::Crew].clone();

    assert!(matches!(link.command(preview("cam3")).await, Outcome::Done(done) if done.rev > 0));
    let change = timeout(SOON, watch.changes.recv()).await.unwrap().unwrap();
    assert!(change.rev > watch.state.rev);
    assert_eq!(link.watch().await.unwrap().state.preview, "cam3".into());
    let unknown = link.command(preview("cam9")).await;
    assert_eq!(code(unknown), ErrorCode::UnknownSource);
    let channel = ChannelLevel {
        peak_db: -18.4,
        held_db: -12.0,
    };
    let level = Level {
        channels: [channel; 2],
        lufs: Some(-23.1),
    };
    let taken = link.tell(Told::Level(level)).await;
    assert!(matches!(taken, Outcome::Done(_)), "{taken:?}");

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
async fn every_question_says_that_vswitcher_is_not_there() {
    let real = Desk::open(strih("test-box", "9.8.7"), None).unwrap();
    let mut state = real.switcher().state();
    let layout = state.views.remove(&ViewId::Crew).unwrap();
    let settings = real.switcher().settings();
    let lut = Lut {
        id: "warm".into(),
        name: "Look".into(),
        points: 2,
    };
    let kept = Kept {
        settings: settings.clone(),
        scenes: state.scenes,
    };
    let folder = tempfile::tempdir().unwrap();
    let link = Link::to(folder.path().join("engine.sock"));
    let answers = [
        link.set_settings(settings).await,
        link.set_view(ViewId::Crew, layout).await,
        link.set_lut(lut, LutTable::of(|of| of), true).await,
        link.replace(kept, Vec::new()).await.unwrap(),
        link.settings().await.unwrap_err().into(),
        link.cameras().await.unwrap_err().into(),
        link.performance().await.unwrap_err().into(),
        link.sound().await.unwrap_err().into(),
    ];
    for answer in answers {
        assert_eq!(code(answer), ErrorCode::Unavailable);
    }
}

#[test]
fn the_live_picture_of_a_camera_is_beside_the_multiview() {
    let socket = camera_socket(Path::new("/run/live/multiview.sock"), &"cam4".into());
    assert_eq!(socket, Path::new("/run/live/camera-cam4.sock"));
}
