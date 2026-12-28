use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use tokio::sync::oneshot::{self, Receiver};
use vs_api::*;
use vs_core::{Effect, LutTable, Stored};
use vs_desk::{Desk, strih};
use vs_link::{Kept, Request, Watch};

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

fn set_settings(desk: &mut Desk, settings: Settings) -> Receiver<Outcome> {
    let (request, answer) = command(Command::Settings(Box::new(settings)));
    desk.serve(request, 0, nothing);
    answer
}

fn command(command: Command) -> (Request, Receiver<Outcome>) {
    let (reply, answer) = oneshot::channel();
    (Request::Command { command, reply }, answer)
}

#[test]
fn the_level_of_the_sound_is_taken_and_answered() {
    let mut desk = desk(None);
    let channel = ChannelLevel {
        peak_db: -18.4,
        held_db: -12.0,
    };
    let level = Level {
        channels: [channel; 2],
        lufs: None,
    };
    let (reply, answer) = oneshot::channel();
    let request = Request::Level { level, reply };
    desk.serve(request, 0, nothing);
    let Ok(Outcome::Done(done)) = answer.blocking_recv() else {
        panic!("it was not taken")
    };
    assert_eq!((done.ok, done.rev), (true, desk.switcher().rev()));
    assert_eq!(desk.switcher().level(), Some(&level));

    // Nobody waits for this one any more.
    let (reply, _) = oneshot::channel();
    let old = Level {
        lufs: Some(-9.0),
        ..level
    };
    desk.serve(Request::Level { level: old, reply }, 0, nothing);
    assert_eq!(desk.switcher().level(), Some(&level));
}

fn cut() -> Command {
    Command::Take(TakeArgs {
        kind: TransitionKind::Cut,
        duration_ms: None,
    })
}

fn done(answer: Receiver<Outcome>) -> Done {
    match answer.blocking_recv().unwrap() {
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
    desk.set_health(Health {
        missed: 2,
        missed_at_start: Some(1),
    });
    let missed = watch.changes.try_recv().unwrap();
    assert_eq!(missed.set["health"]["missed"], 2);
}

#[test]
fn what_changed_holds_from_the_picture_that_is_made_then() {
    let mut desk = desk(None);
    let ms = |slot: i64| 1_798_362_000_000 + slot * 1000 / 30;
    let start = |slot: i64| 1_798_362_000_000_000_000 + slot * 1_000_000_000 / 30;
    let at = |ms: i64| Some(ms as u64);
    // Nothing was made yet for which it could hold.
    desk.set_card_failed(true);
    assert_eq!(watch(&mut desk).state.at_ms, None);
    desk.set_time(start(0));
    let Watch { state, mut changes } = watch(&mut desk);
    assert_eq!(state.at_ms, at(ms(0)));

    // The whole ms before the picture: 33.3 and 66.7 ms after the first one.
    let fade = Command::Take(TakeArgs {
        kind: TransitionKind::Fade,
        duration_ms: Some(33),
    });
    let (request, answer) = command(fade);
    desk.set_time(start(1));
    desk.serve(request, 1, nothing);
    done(answer);
    let begins = changes.try_recv().unwrap();
    assert_eq!(begins.at_ms, at(1_798_362_000_033));
    desk.set_time(start(2));
    desk.step(2);
    let ends = changes.try_recv().unwrap();
    assert_eq!(ends.set["transition"]["active"], false);
    assert_eq!(ends.at_ms, at(1_798_362_000_066));

    // The pictures go on, and the state is still the one from then.
    desk.set_time(start(9));
    desk.step(9);
    assert_eq!(watch(&mut desk).state.at_ms, ends.at_ms);
    assert_eq!(desk.state().at_ms, ends.at_ms);
}

#[test]
fn what_the_logic_cannot_do_is_told() {
    let mut desk = desk(None);
    let nowhere = Command::Preview(PreviewArgs {
        source: "cam99".into(),
    });
    let (request, answer) = command(nowhere);
    desk.serve(request, 1, nothing);
    let outcome = answer.blocking_recv().unwrap();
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
    // What waits for the disk is there at the end.
    drop(first);

    let mut second = desk(Some(folder.store()));
    assert_eq!(settings(&mut second), wanted);
    let state = second.switcher().state();
    assert_eq!(state.views[&ViewId::Multiview], layout);
    assert_eq!(state.alerts, []);
}

/// The engine can end in the middle of a service.
#[test]
fn what_is_on_air_is_there_after_a_start() {
    let folder = Folder::new("on-air");
    let mut first = desk(Some(folder.store()));
    for command in [
        Command::Program(ProgramArgs {
            source: "cam5".into(),
            kind: TransitionKind::Cut,
            duration_ms: None,
        }),
        Command::Cg(CgArgs {
            layer: SourceId::from("presenter"),
            on: Switch::Set(true),
            fade_ms: None,
        }),
    ] {
        let (request, answer) = self::command(command);
        first.serve(request, 0, |effect| panic!("nobody else does {effect:?}"));
        done(answer);
    }
    drop(first);
    let state = desk(Some(folder.store())).switcher().state();
    assert_eq!(state.program, "cam5".into());
    assert_eq!(state.cg[&SourceId::from("presenter")].state, CgPhase::On);
}

fn kept(desk: &mut Desk) -> Kept {
    let settings = settings(desk);
    let scenes = desk.switcher().state().scenes;
    Kept { settings, scenes }
}

fn replace(desk: &mut Desk, read: &Kept, commands: Vec<Command>) -> Option<Outcome> {
    let (reply, mut answer) = oneshot::channel();
    let request = Request::Replace {
        read: Box::new(read.clone()),
        commands,
        reply,
    };
    desk.serve(request, 0, |effect| panic!("nobody else does {effect:?}"));
    answer.try_recv().unwrap()
}

fn fades(settings: &Settings, ms: u32) -> Command {
    let mut settings = settings.clone();
    settings.fade_ms = ms;
    Command::Settings(Box::new(settings))
}

#[test]
fn settings_are_replaced_only_when_they_are_those_that_were_read() {
    let mut desk = desk(None);
    let read = kept(&mut desk);
    let to = |ms| vec![fades(&read.settings, ms)];
    let done = replace(&mut desk, &read, to(700));
    assert!(matches!(done, Some(Outcome::Done(_))), "{done:?}");
    assert_eq!(settings(&mut desk).fade_ms, 700);
    assert_eq!(replace(&mut desk, &read, to(500)), None);
    assert_eq!(settings(&mut desk).fade_ms, 700);
    let now = kept(&mut desk);
    let refused = replace(&mut desk, &now, to(99_999));
    assert!(matches!(refused, Some(Outcome::Failed(_))), "{refused:?}");
    assert_eq!(kept(&mut desk), now);
    // Somebody has changed only a scene meanwhile.
    let (request, answer) = command(Command::DeleteSceneItem(DeleteSceneItemArgs {
        scene: "cam1".into(),
        source: "cg".into(),
    }));
    desk.serve(request, 0, |effect| panic!("nobody else does {effect:?}"));
    self::done(answer);
    assert_eq!(replace(&mut desk, &now, to(500)), None);
}

#[test]
fn nobody_is_told_of_a_step_between_several_commands() {
    let mut desk = desk(None);
    let Watch { state, mut changes } = watch(&mut desk);
    let program = state.program;
    let on_air = state.tally.program;
    assert!(!on_air.is_empty());
    let read = kept(&mut desk);
    let items = |items: Vec<SceneItem>| {
        Command::Scene(SceneArgs {
            scene: program.clone(),
            name: None,
            items,
            new: false,
        })
    };
    // Empty for a moment, to make room.
    let camera = SceneItem::on(program.clone());
    let commands = vec![items(Vec::new()), items(vec![camera])];
    let done = replace(&mut desk, &read, commands);
    assert!(matches!(done, Some(Outcome::Done(_))), "{done:?}");
    let change = changes.try_recv().unwrap();
    assert_eq!(change.set.get("tally"), None);
    assert!(changes.try_recv().is_err(), "it comes in steps");
    assert_eq!(watch(&mut desk).state.tally.program, on_air);
}

#[test]
fn of_several_commands_all_are_done_or_none() {
    let folder = Folder::new("several");
    let mut desk = desk(Some(folder.store()));
    let mut changes = watch(&mut desk).changes;
    let before = kept(&mut desk);
    let guests = |items: &[&str]| {
        Command::Scene(SceneArgs {
            scene: "guests".into(),
            name: Some("Hostia".into()),
            items: items.iter().map(|id| SceneItem::on(*id)).collect(),
            new: true,
        })
    };
    let fade = || fades(&before.settings, 700);
    let refused = replace(&mut desk, &before, vec![fade(), guests(&["nobody"])]);
    assert!(matches!(refused, Some(Outcome::Failed(_))), "{refused:?}");
    assert_eq!(kept(&mut desk), before);
    assert!(changes.try_recv().is_err(), "nobody is told of it");

    let done = replace(&mut desk, &before, vec![fade(), guests(&["cam2"])]);
    let Some(Outcome::Done(done)) = done else {
        panic!("{done:?}");
    };
    // Whoever follows the state gets it as one change.
    assert_eq!(changes.try_recv().unwrap().rev, done.rev);
    assert!(changes.try_recv().is_err(), "it comes in steps");
    let now = kept(&mut desk);
    assert_eq!(now.settings.fade_ms, 700);
    assert_eq!(now.scenes[&"guests".into()], [SceneItem::on("cam2")]);
    drop(desk);
    let stored = Stored::load(&folder.store()).unwrap().unwrap();
    assert_eq!(stored.settings.fade_ms, 700);
    assert!(stored.scenes.unwrap().contains_key(&"guests".into()));
}

#[test]
fn a_store_that_cannot_be_read_is_told() {
    let folder = Folder::new("unreadable");
    fs::write(folder.store(), "no json").unwrap();
    let desk = desk(Some(folder.store()));
    let alerts = desk.switcher().state().alerts;
    assert_eq!(alerts[0].code, AlertCode::SettingsIncomplete);
}

/// Every colour becomes this one.
fn table(colour: [f32; 3]) -> LutTable {
    LutTable::of(|_| colour)
}

fn give_lut(desk: &mut Desk, id: &str, table: LutTable) -> Outcome {
    let (reply, answer) = oneshot::channel();
    let lut = Lut {
        id: id.into(),
        name: "Look".into(),
        points: 33,
    };
    let new = true;
    let request = Request::SetLut {
        lut,
        table,
        new,
        reply,
    };
    desk.serve(request, 0, |effect| panic!("nobody else does {effect:?}"));
    answer.blocking_recv().unwrap()
}

fn lut_ids(desk: &Desk) -> Vec<String> {
    let luts = desk.switcher().state().luts.into_iter();
    luts.map(|lut| lut.id).collect()
}

#[test]
fn an_own_lut_is_there_after_a_start_until_it_is_deleted() {
    let folder = Folder::new("luts");
    let file = |id: &str| folder.0.join(format!("vswitcher.luts/{id}.json"));
    let mut first = desk(Some(folder.store()));
    let mut changes = watch(&mut first).changes;
    let given = give_lut(&mut first, "warm", table([0.5; 3]));
    assert!(matches!(given, Outcome::Done(_)), "{given:?}");
    let change = changes.try_recv().unwrap();
    assert_eq!(change.set["luts"][0]["id"], "warm", "everybody hears of it");
    let again = give_lut(&mut first, "warm", table([0.1; 3]));
    assert!(matches!(again, Outcome::Failed(_)), "{again:?}");
    give_lut(&mut first, "cold", table([0.7; 3]));
    drop(first);

    let mut second = desk(Some(folder.store()));
    assert_eq!(lut_ids(&second), ["warm", "cold"]);
    assert_eq!(second.switcher().lut_tables()["warm"], table([0.5; 3]));
    assert_eq!(second.switcher().state().alerts, []);
    // What is there is not written with every cut.
    let written = fs::metadata(file("cold")).unwrap().modified().unwrap();
    let lut = "warm".into();
    for command in [Command::DeleteLut(DeleteLutArgs { lut }), cut()] {
        let (request, answer) = self::command(command);
        second.serve(request, 0, nothing);
        done(answer);
    }
    drop(second);
    assert!(!file("warm").exists());
    let now = fs::metadata(file("cold")).unwrap().modified().unwrap();
    assert_eq!(now, written);
    assert_eq!(lut_ids(&desk(Some(folder.store()))), ["cold"]);
}

#[test]
fn a_lut_whose_file_is_damaged_is_written_down_and_left_out() {
    let folder = Folder::new("damaged-lut");
    let log = folder.0.join("log");
    let to_log = Arc::new(fs::File::create(&log).unwrap());
    tracing_subscriber::fmt().with_writer(to_log).init();
    let mut first = desk(Some(folder.store()));
    give_lut(&mut first, "warm", table([0.5; 3]));
    give_lut(&mut first, "cold", table([0.7; 3]));
    drop(first);
    fs::write(folder.0.join("vswitcher.luts/warm.json"), "[]").unwrap();

    let second = desk(Some(folder.store()));
    assert_eq!(lut_ids(&second), ["cold"]);
    let alerts = second.switcher().state().alerts;
    assert_eq!(alerts[0].code, AlertCode::SettingsIncomplete);
    let log = fs::read_to_string(&log).unwrap();
    assert!(log.contains("warm.json is damaged"), "{log}");
    assert!(log.contains("the LUT 'warm' has lost its colours"), "{log}");
}

/// Else a start after a power cut would miss what they speak of.
#[test]
fn the_settings_speak_only_of_luts_that_are_on_the_disk() {
    let folder = Folder::new("lut-first");
    let mut desk = desk(Some(folder.store()));
    rename(&mut desk, "First");
    // The tables cannot be in a folder that is a file.
    let place = folder.0.join("vswitcher.luts");
    fs::write(&place, "").unwrap();
    give_lut(&mut desk, "warm", table([0.5; 3]));
    wait_for_alert(&mut desk, true);
    let stored = Stored::load(&folder.store()).unwrap();
    assert_eq!(stored.map_or(0, |stored| stored.luts.len()), 0);
    fs::remove_file(&place).unwrap();
    wait_for_alert(&mut desk, false);
    let stored = Stored::load(&folder.store()).unwrap().unwrap();
    assert_eq!(stored.luts[0].id, "warm");
}

/// What is on air has to be right after a crash, whatever becomes of the LUT.
#[test]
fn a_lut_that_cannot_be_written_holds_nothing_else() {
    let folder = Folder::new("lut-alone");
    let mut desk = desk(Some(folder.store()));
    fs::write(folder.0.join("vswitcher.luts"), "").unwrap();
    give_lut(&mut desk, "warm", table([0.5; 3]));
    let args = FalseColorArgs {
        view: ViewId::Shading,
        area: 0,
        field: 0,
        false_color: FalseColorWish::Set(FalseColor::Lut("warm".into())),
    };
    for wanted in [Command::FalseColor(args), cut()] {
        let (request, answer) = command(wanted);
        desk.serve(request, 0, nothing);
        done(answer);
    }
    rename(&mut desk, "Afterwards");
    // The first try can have been before it.
    let end = Instant::now() + Duration::from_secs(10);
    while !folder.store().exists() || stored_name(&folder) != "Afterwards" {
        assert!(Instant::now() < end, "the other settings wait");
        thread::sleep(Duration::from_millis(10));
    }
    wait_for_alert(&mut desk, true);
    let stored = Stored::load(&folder.store()).unwrap().unwrap();
    let on_air = desk.switcher().state().program;
    assert_eq!(stored.chosen.unwrap().program, on_air);
    // It speaks nowhere of the LUT, so the next start takes all of it.
    assert_eq!(stored.luts, []);
    let field = &stored.views[&ViewId::Shading].areas[0].fields[0];
    assert_eq!(field.false_color, FalseColor::Off);

    fs::remove_file(folder.0.join("vswitcher.luts")).unwrap();
    wait_for_alert(&mut desk, false);
    let stored = Stored::load(&folder.store()).unwrap().unwrap();
    let field = &stored.views[&ViewId::Shading].areas[0].fields[0];
    assert_eq!(field.false_color, FalseColor::Lut("warm".into()));
}

#[test]
fn a_file_too_many_holds_nothing() {
    let folder = Folder::new("lut-stays");
    let mut desk = desk(Some(folder.store()));
    give_lut(&mut desk, "warm", table([0.5; 3]));
    let file = folder.0.join("vswitcher.luts/warm.json");
    while !file.exists() {
        thread::sleep(Duration::from_millis(5));
    }
    // A folder is no file that can be deleted.
    fs::rename(&file, folder.0.join("elsewhere")).unwrap();
    fs::create_dir(&file).unwrap();
    let lut = "warm".into();
    let (request, answer) = command(Command::DeleteLut(DeleteLutArgs { lut }));
    desk.serve(request, 0, nothing);
    done(answer);
    drop(desk);
    let stored = Stored::load(&folder.store()).unwrap().unwrap();
    assert_eq!(stored.luts, []);
}

/// Goes on with the frames until the alert of the disk is there, or is gone, and says how long that took.
fn wait_for_alert(desk: &mut Desk, wanted: bool) -> Duration {
    let start = Instant::now();
    loop {
        desk.step(1);
        let alerts = desk.switcher().state().alerts;
        if alerts.iter().any(|a| a.code == AlertCode::NotStored) == wanted {
            return start.elapsed();
        }
        assert!(start.elapsed() < Duration::from_secs(10), "{alerts:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn rename(desk: &mut Desk, name: &str) {
    let mut wanted = settings(desk);
    wanted.names[0].name = name.into();
    done(set_settings(desk, wanted));
}

fn stored_name(folder: &Folder) -> String {
    let stored = Stored::load(&folder.store()).unwrap().unwrap();
    stored.settings.names[0].name.clone()
}

/// Opening a pipe for writing waits until somebody reads it.
fn hang(folder: &Folder) -> PathBuf {
    let pipe = folder.0.join("vswitcher.new");
    let made = Process::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    pipe
}

#[test]
fn a_disk_that_hangs_holds_nothing_and_everybody_hears_of_it() {
    let folder = Folder::new("hang");
    let pipe = hang(&folder);
    let mut desk = desk(Some(folder.store()));
    let start = Instant::now();
    rename(&mut desk, "First");
    let (request, answer) = command(cut());
    desk.serve(request, 1, nothing);
    done(answer);
    assert!(start.elapsed() < Duration::from_secs(1));

    // A disk that is only busy is nothing to tell of.
    let told = wait_for_alert(&mut desk, true);
    assert!(told > Duration::from_secs(4), "{told:?}");
    rename(&mut desk, "Second");
    rename(&mut desk, "Third");

    // The write that hangs fails, because a pipe is no disk. The next one is a file.
    fs::rename(&pipe, folder.0.join("pipe")).unwrap();
    fs::read(folder.0.join("pipe")).unwrap();
    wait_for_alert(&mut desk, false);
    assert_eq!(stored_name(&folder), "Third");
}

#[test]
fn what_a_disk_did_not_take_is_stored_when_it_does() {
    let folder = Folder::new("full");
    // The settings cannot be in a folder that is a file.
    let place = folder.0.join("place");
    fs::write(&place, "").unwrap();
    let store = place.join("vswitcher.json");
    let log = folder.0.join("log");
    let to_log = Arc::new(fs::File::create(&log).unwrap());
    tracing_subscriber::fmt().with_writer(to_log).init();
    let mut desk = desk(Some(store.clone()));
    rename(&mut desk, "First");
    let told = wait_for_alert(&mut desk, true);
    assert!(told < Duration::from_secs(2), "{told:?}");
    thread::sleep(Duration::from_millis(500));
    let is_told = |text: &str| fs::read_to_string(&log).unwrap().contains(text);
    assert!(is_told("not stored"), "the first time is written down");
    // It is tried a second time.
    thread::sleep(Duration::from_millis(2000));
    fs::remove_file(&place).unwrap();
    wait_for_alert(&mut desk, false);
    // One line when it begins and one when it ends.
    let log = fs::read_to_string(&log).unwrap();
    let lines: Vec<_> = log.lines().filter(|l| l.contains("stored")).collect();
    assert_eq!(lines.len(), 2, "{log}");
    assert!(
        lines[0].contains("not stored") && lines[1].contains("again"),
        "{log}"
    );
    let stored = Stored::load(&store).unwrap().unwrap();
    assert_eq!(stored.settings.names[0].name, "First");
}

/// A disk that does not take the settings, and a change that waits for it.
fn full(name: &str) -> (Folder, Desk) {
    let folder = Folder::new(name);
    fs::write(folder.0.join("place"), "").unwrap();
    let mut desk = desk(Some(folder.0.join("place/vswitcher.json")));
    rename(&mut desk, "First");
    wait_for_alert(&mut desk, true);
    (folder, desk)
}

#[test]
fn the_end_tries_once_more_what_the_disk_did_not_take() {
    let (folder, desk) = full("last");
    let place = folder.0.join("place");
    fs::remove_file(&place).unwrap();
    drop(desk);
    let stored = Stored::load(&place.join("vswitcher.json"));
    assert_eq!(stored.unwrap().unwrap().settings.names[0].name, "First");
}

#[test]
fn what_is_lost_at_the_end_is_written_down() {
    let (folder, desk) = full("lost");
    let log = folder.0.join("log");
    let to_log = Arc::new(fs::File::create(&log).unwrap());
    tracing_subscriber::fmt().with_writer(to_log).init();
    drop(desk);
    let log = fs::read_to_string(&log).unwrap();
    assert!(log.contains("settings are lost"), "{log}");
}

/// Stores a name, and then the file is there, but not for us.
fn unread(folder: &Folder, name: &str) {
    let mut desk = desk(Some(folder.store()));
    rename(&mut desk, name);
    drop(desk);
    let nobody = fs::Permissions::from_mode(0o000);
    fs::set_permissions(folder.store(), nobody).unwrap();
}

fn name_in(path: &Path) -> String {
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    let stored = Stored::load(path).unwrap().unwrap();
    stored.settings.names[0].name.clone()
}

#[test]
fn settings_that_could_not_be_read_are_kept_every_time() {
    let folder = Folder::new("kept");
    let log = folder.0.join("log");
    let to_log = Arc::new(fs::File::create(&log).unwrap());
    tracing_subscriber::fmt().with_writer(to_log).init();
    unread(&folder, "Years of work");
    unread(&folder, "One more");
    let mut desk = desk(Some(folder.store()));
    rename(&mut desk, "New");
    rename(&mut desk, "Newer");
    drop(desk);
    assert_eq!(stored_name(&folder), "Newer");
    for (ending, name) in [("unread-1", "Years of work"), ("unread-2", "One more")] {
        let kept = folder.store().with_extension(ending);
        assert_eq!(name_in(&kept), name);
        let log = fs::read_to_string(&log).unwrap();
        let line = format!("could not be read are kept as {}", kept.display());
        assert!(log.contains(&line), "{log}");
    }
    assert!(!folder.store().with_extension("unread-3").exists());
}

/// Such as after the way back to an older version. Every cut is stored, and must not take the rest with it.
#[test]
fn settings_that_could_be_used_only_in_part_are_kept() {
    let folder = Folder::new("in-part");
    let mut first = desk(Some(folder.store()));
    rename(&mut first, "Years of work");
    drop(first);
    let mut stored = Stored::load(&folder.store()).unwrap().unwrap();
    let outputs = stored.settings.ndi.as_mut().unwrap();
    outputs[0].name = "My program".into();
    // A source of the newer version.
    outputs[1].show = "cam12".into();
    stored.save(&folder.store()).unwrap();
    let alerts = |desk: &Desk| -> Vec<_> {
        let alerts = desk.switcher().state().alerts.into_iter();
        alerts.map(|alert| alert.code).collect()
    };

    let mut second = desk(Some(folder.store()));
    assert_eq!(alerts(&second), [AlertCode::SettingsIncomplete]);
    for _ in 0..2 {
        let (request, answer) = command(cut());
        second.serve(request, 0, nothing);
        done(answer);
    }
    drop(second);
    let kept = Stored::load(&folder.store().with_extension("unread-1"));
    assert_eq!(kept.unwrap().unwrap(), stored);
    assert_eq!(stored_name(&folder), "Years of work");
    assert!(!folder.store().with_extension("unread-2").exists());
}

#[test]
fn settings_that_could_not_be_read_stay_until_the_new_ones_are_there() {
    let folder = Folder::new("stay");
    unread(&folder, "Years of work");
    let _pipe = hang(&folder);
    let mut desk = desk(Some(folder.store()));
    rename(&mut desk, "New");
    drop(desk);
    assert_eq!(name_in(&folder.store()), "Years of work");
}

#[test]
fn what_is_on_the_disk_is_nothing_to_tell_of() {
    let folder = Folder::new("good");
    let mut desk = desk(Some(folder.store()));
    rename(&mut desk, "First");
    // Longer than a disk may take.
    let end = Instant::now() + Duration::from_secs(6);
    while Instant::now() < end {
        desk.step(1);
        assert_eq!(desk.switcher().state().alerts, []);
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(stored_name(&folder), "First");
}

#[test]
fn the_end_waits_for_a_disk_but_not_for_ever() {
    let folder = Folder::new("end");
    hang(&folder);
    let mut desk = desk(Some(folder.store()));
    rename(&mut desk, "First");
    let start = Instant::now();
    drop(desk);
    let took = start.elapsed();
    let range = Duration::from_secs(1)..Duration::from_secs(4);
    assert!(range.contains(&took), "{took:?}");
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
    let refused = answer.blocking_recv().unwrap();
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
        left_out: None,
        has_signal: None,
        shown: 40,
        repeated: 3,
        dropped: 2,
        surplus: Some(1),
        off_clock: 1,
        latency_ms: Some(80),
        resends: None,
    };
    desk.set_cameras(vec![camera.clone()]);
    let (reply, answer) = oneshot::channel();
    desk.serve(Request::Cameras { reply }, 0, nothing);
    assert_eq!(answer.blocking_recv().unwrap(), [camera]);
}

#[test]
fn who_asks_whether_it_keeps_up_hears_the_numbers() {
    let mut desk = Desk::open(strih("test-box", "9.8.7"), None).unwrap();
    let performance = Performance {
        slot_ms: 33.3,
        missed: 7,
        ..Performance::default()
    };
    desk.set_performance(performance.clone());
    assert_eq!(**desk.performance(), performance);
    let (reply, answer) = oneshot::channel();
    desk.serve(Request::Performance { reply }, 0, nothing);
    assert_eq!(answer.blocking_recv().unwrap(), performance);
}

#[test]
fn who_asks_for_the_sound_hears_what_the_recorder_counts_while_it_runs() {
    let mut desk = Desk::open(strih("test-box", "9.8.7"), None).unwrap();
    let ask = |desk: &mut Desk, frame| {
        let (reply, answer) = oneshot::channel();
        desk.serve(Request::Sound { reply }, frame, nothing);
        let heard = answer.blocking_recv().unwrap();
        (heard.sound.signal, heard.counts)
    };
    let nobody = (Signal::Off, None);
    assert_eq!(ask(&mut desk, 0), nobody);
    let sound_counts = Some(SoundCounts {
        packets: 6000,
        lost: 32,
        gaps: 2,
        underruns: 1,
    });
    let report = Report {
        wanted: Vec::new(),
        with_program: Vec::new(),
        recordings: Vec::new(),
        disk: Disk::default(),
        old_stay: false,
        sound: Signal::Ok,
        sound_counts,
        troubles: Vec::new(),
        cut: Vec::new(),
        ndi: Default::default(),
    };
    let (request, _answer) = command(Command::Recorder(report));
    desk.serve(request, 0, nothing);
    assert_eq!(ask(&mut desk, 1), (Signal::Ok, sound_counts));
    assert_eq!(ask(&mut desk, 1000), nobody, "the recorder has ended");
}

/// Starts with a stored file that somebody has changed, and stores something. Whether the changed one is kept.
fn is_kept(name: &str, change: impl FnOnce(&mut serde_json::Value)) -> bool {
    let folder = Folder::new(name);
    let mut first = desk(Some(folder.store()));
    rename(&mut first, "Years of work");
    drop(first);
    let mut json = serde_json::from_slice(&fs::read(folder.store()).unwrap()).unwrap();
    change(&mut json);
    fs::write(folder.store(), json.to_string()).unwrap();
    let mut second = desk(Some(folder.store()));
    assert_eq!(second.switcher().state().alerts, []);
    rename(&mut second, "Another");
    drop(second);
    assert_eq!(stored_name(&folder), "Another");
    let kept = fs::read(folder.store().with_extension("unread-1"));
    kept.is_ok_and(|kept| {
        assert_eq!(kept, json.to_string().into_bytes());
        true
    })
}

#[test]
fn what_only_a_newer_vswitcher_knows_is_kept() {
    assert!(!is_kept("the-same", |_| {}));
    // From before the outputs.
    assert!(!is_kept("older", |json| {
        json.as_object_mut().unwrap().remove("outputs");
    }));
    assert!(is_kept("newer", |json| json["settings"]["newThing"] = 7.into()));
    assert!(is_kept("newer-name", |json| {
        json["settings"]["names"][0]["colour"] = "red".into();
    }));
}

/// A connector can be left out of the options for one start.
#[test]
fn what_an_output_showed_that_this_start_does_not_have_is_kept() {
    assert!(is_kept("output", |json| {
        json["outputs"]["HDMI-9"] = "multiview".into();
    }));
}
