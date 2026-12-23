use std::fs;
use std::path::PathBuf;
use std::process::Command as Process;
use std::thread;

use tokio::sync::oneshot::{self, Receiver, error::TryRecvError};
use vs_api::*;
use vs_core::Effect;
use vs_desk::{Desk, strih};
use vs_link::{Reply, Request, Watch};

fn desk(store: Option<PathBuf>) -> Desk {
    Desk::open(strih("test", "0.0.0"), store).unwrap()
}

/// Does nothing of what is outside the logic.
fn nothing(_: Effect) -> Option<(SourceId, Signal)> {
    None
}

fn watch(desk: &mut Desk) -> Watch {
    let (reply, answer) = oneshot::channel();
    desk.serve(Request::Watch { reply }, 0, nothing);
    answer.blocking_recv().unwrap()
}

fn settings(desk: &mut Desk) -> Settings {
    let (reply, answer) = oneshot::channel();
    desk.serve(Request::Settings { reply }, 0, nothing);
    answer.blocking_recv().unwrap()
}

fn set_settings(desk: &mut Desk, settings: Settings) -> Receiver<Reply> {
    let (request, answer) = command(Command::Settings(Box::new(settings)));
    desk.serve(request, 0, nothing);
    answer
}

fn command(command: Command) -> (Request, Receiver<Reply>) {
    let (reply, answer) = oneshot::channel();
    (Request::Command { command, reply }, answer)
}

fn cut() -> Command {
    Command::Take(TakeArgs {
        kind: TransitionKind::Cut,
        duration_ms: None,
    })
}

/// The last word, also from the disk.
fn outcome(answer: Receiver<Reply>) -> Outcome {
    let Reply { outcome, stored } = answer.blocking_recv().unwrap();
    stored.map_or(outcome, |stored| stored.blocking_recv().unwrap())
}

fn done(answer: Receiver<Reply>) -> Done {
    match outcome(answer) {
        Outcome::Done(done) => done,
        Outcome::Failed(failed) => panic!("{failed:?}"),
    }
}

/// A folder that is gone at the end of the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("vs-desk-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn store(&self) -> PathBuf {
        self.0.join("vswitcher.json")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn everybody_hears_what_changed() {
    let mut desk = desk(None);
    let mut watch = watch(&mut desk);
    let fade = Command::Take(TakeArgs {
        kind: TransitionKind::Fade,
        duration_ms: Some(1000),
    });
    let (request, answer) = command(fade);
    desk.serve(request, 100, nothing);
    let first = watch.changes.try_recv().unwrap();
    assert_eq!(first.rev, done(answer).rev);
    assert_eq!(first.set["transition"]["active"], true);

    // One second is 30 frames from the one in which the command came.
    desk.step(129);
    assert!(watch.changes.try_recv().is_err());
    desk.step(130);
    let last = watch.changes.try_recv().unwrap();
    assert_eq!(last.set["transition"]["active"], false);

    desk.set_signal(&"cam1".into(), Signal::Lost).unwrap();
    let lost = watch.changes.try_recv().unwrap();
    assert_eq!(lost.set["alerts"][0]["code"], "source_lost");
    desk.set_card_failed(true);
    let failed = watch.changes.try_recv().unwrap();
    assert_eq!(failed.set["alerts"][0]["code"], "card_failed");
    assert_eq!(desk.switcher().state().alerts.len(), 2);
    desk.set_program_unheard(true);
    let nowhere = watch.changes.try_recv().unwrap();
    assert_eq!(nowhere.set["alerts"][0]["code"], "program_unheard");
    desk.set_health(Health { missed: 2 });
    let missed = watch.changes.try_recv().unwrap();
    assert_eq!(missed.set["health"]["missed"], 2);
}

#[test]
fn what_the_logic_cannot_do_is_told() {
    let mut desk = desk(None);
    let nowhere = Command::Preview(PreviewArgs {
        source: "cam99".into(),
    });
    let (request, answer) = command(nowhere);
    desk.serve(request, 1, nothing);
    let outcome = outcome(answer);
    assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
}

#[test]
fn a_command_nobody_waits_for_any_more_is_not_done() {
    let mut desk = desk(None);
    let before = desk.switcher().state();
    let (request, answer) = command(cut());
    drop(answer);
    desk.serve(request, 1, nothing);
    assert_eq!(desk.switcher().state(), before);
}

#[test]
fn what_is_outside_the_logic_is_done_by_others() {
    let mut desk = desk(None);
    let bible = SourceId::from("bible");
    desk.set_signal(&bible, Signal::Lost).unwrap();
    let reload = Command::Reload(ReloadArgs {
        source: bible.clone(),
    });
    let (request, answer) = command(reload);
    let mut asked = Vec::new();
    desk.serve(request, 1, |effect| {
        asked.push(effect);
        Some((bible.clone(), Signal::Ok))
    });
    assert_eq!(asked, [Effect::ReloadPage(bible.clone())]);
    // The answer has the number of the state in which the page is already back.
    let state = desk.switcher().state();
    assert_eq!(done(answer).rev, state.rev);
    assert_eq!(state.alerts, []);
}

#[test]
fn settings_and_layouts_are_there_after_a_start() {
    let folder = Folder::new("start");
    let mut first = desk(Some(folder.store()));
    let mut wanted = settings(&mut first);
    wanted.names[0].name = "Another name".into();
    done(set_settings(&mut first, wanted.clone()));
    let mut layout = first.switcher().state().views[&ViewId::Multiview].clone();
    layout.areas[0].fields[0].source = Some("cam7".into());
    let (reply, answer) = oneshot::channel();
    let request = Request::SetView {
        view: ViewId::Multiview,
        layout: layout.clone(),
        reply,
    };
    first.serve(request, 0, |effect| panic!("nobody else does {effect:?}"));
    done(answer);

    let mut second = desk(Some(folder.store()));
    assert_eq!(settings(&mut second), wanted);
    let state = second.switcher().state();
    assert_eq!(state.views[&ViewId::Multiview], layout);
    assert_eq!(state.alerts, []);
}

#[test]
fn a_store_that_cannot_be_read_is_told() {
    let folder = Folder::new("unreadable");
    fs::write(folder.store(), "no json").unwrap();
    let desk = desk(Some(folder.store()));
    let alerts = desk.switcher().state().alerts;
    assert_eq!(alerts[0].code, AlertCode::SettingsIncomplete);
}

#[test]
fn a_disk_that_hangs_does_not_hold_a_cut() {
    let folder = Folder::new("hang");
    // Opening a pipe for writing waits until somebody reads it.
    let pipe = folder.0.join("vswitcher.new");
    let made = Process::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());

    let mut desk = desk(Some(folder.store()));
    let same = settings(&mut desk);
    let reply = set_settings(&mut desk, same).blocking_recv().unwrap();
    // They hold already.
    assert!(matches!(reply.outcome, Outcome::Done(_)));
    let mut stored = reply.stored.unwrap();
    let (request, answer) = command(cut());
    desk.serve(request, 1, nothing);
    done(answer);
    assert_eq!(stored.try_recv(), Err(TryRecvError::Empty));

    // Lets every write go on. Nobody waits for this thread: without a write it would never end.
    thread::spawn(move || while fs::read(&pipe).is_ok() {});
    let Outcome::Failed(failed) = stored.blocking_recv().unwrap() else {
        panic!("a pipe is no disk");
    };
    assert_eq!(failed.error.code, ErrorCode::NotStored);
}

#[test]
fn the_end_of_a_fade_is_told_also_when_a_command_fails_just_then() {
    let mut desk = desk(None);
    let mut watch = watch(&mut desk);
    let (request, answer) = command(Command::Take(TakeArgs {
        kind: TransitionKind::Fade,
        duration_ms: Some(1000),
    }));
    desk.serve(request, 100, nothing);
    done(answer);
    watch.changes.try_recv().unwrap();

    let (request, answer) = command(Command::Preview(PreviewArgs {
        source: "cam99".into(),
    }));
    desk.serve(request, 130, nothing);
    let refused = outcome(answer);
    assert!(matches!(refused, Outcome::Failed(_)), "{refused:?}");
    desk.step(130);
    let end = watch.changes.try_recv().expect("nobody hears of the end");
    assert_eq!(end.set["transition"]["active"], false);
}

#[test]
fn who_asks_for_the_cameras_hears_how_their_pictures_come() {
    let mut desk = Desk::open(strih("test-box", "9.8.7"), None).unwrap();
    let camera = Reception {
        camera: "cam2".into(),
        way: Way::Ndi,
        address: "CAM2".into(),
        signal: Signal::Ok,
        received: 45,
        damaged: None,
        lost: None,
        shown: 40,
        repeated: 3,
        dropped: 2,
        off_clock: 1,
    };
    desk.set_cameras(vec![camera.clone()]);
    let (reply, answer) = oneshot::channel();
    desk.serve(Request::Cameras { reply }, 0, nothing);
    assert_eq!(answer.blocking_recv().unwrap(), [camera]);
}
