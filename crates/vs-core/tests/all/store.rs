//! Settings and layouts survive a stop.

use std::fs;
use std::path::PathBuf;

use serde_json::json;
use vs_api::*;
use vs_core::*;

fn setup() -> Setup {
    let camera = |n: u32| SourceDef::new(&format!("cam{n}"), "Cam", SourceKind::Camera);
    let page = |id: &str| SourceDef::new(id, id, SourceKind::Page);
    let mut sources: Vec<SourceDef> = (1..=7).map(camera).collect();
    let pages = ["bible", "camera-info", "ableset", "presenter", "page"];
    sources.extend(pages.map(page));
    sources.push(SourceDef::new("sp-program", "SP", SourceKind::Ndi));
    sources.push(SourceDef::new("moderatori", "M", SourceKind::Composition));
    Setup {
        box_name: "test".into(),
        version: "0.0.0".into(),
        rate: 30,
        sources,
        program: "cam1".into(),
        preview: "cam2".into(),
        moderatori: "cam3".into(),
        moderatori_over: "page".into(),
        scenes: ["bible", "camera-info"].map(SourceId::from).into(),
        cg: ["sp-program", "presenter"].map(SourceId::from).into(),
        grading: "program".into(),
        outputs: [("HDMI-1".to_string(), Show::Program)].into(),
        ndi: Vec::new(),
    }
}

/// A directory of its own for each test, gone at its end.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("vs-core-{name}-{}", std::process::id()));
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("deeper").join("vswitcher.json")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn what_was_set_comes_back() {
    let dir = Dir::new("back");
    let mut m = Switcher::new(setup()).unwrap();
    let mut s = m.settings();
    s.fade_ms = 700;
    s.names[0].name = "Ľavá".into();
    s.addresses[0].address = "http://bible.example/".into();
    s.addresses[0].zoom = Some(150);
    s.addresses.last_mut().unwrap().transparent = Some(false);
    s.cameras[1].zoom = 105;
    s.moderatori_over = Some("sp-program".into());
    (s.program_mbps, s.camera_mbps, s.sound_delay_ms) = (Some(30), Some(60), Some(-5));
    s.buttons = Some(vec!["moderatori".into(), "cam2".into()]);
    s.record_with_program = Some(vec!["cam3".into(), "cam1".into()]);
    m.set_settings(s).unwrap();
    let mut crew = m.state().views[&ViewId::Crew].clone();
    crew.areas[3].fields[0] = Field::of("cam4");
    m.set_view(ViewId::Crew, crew).unwrap();
    let show = Command::Output(OutputArgs {
        output: "HDMI-1".into(),
        show: Show::Multiview,
    });
    assert_eq!(m.apply(show, 1).unwrap().effects, [Effect::Store]);
    m.stored().save(&dir.file()).unwrap();
    m.stored().save(&dir.file()).unwrap();

    let mut again = Switcher::new(setup()).unwrap();
    let stored = Stored::load(&dir.file()).unwrap().unwrap();
    assert_eq!(again.restore(stored), []);
    assert_eq!(again.state().alerts, m.state().alerts);
    assert_eq!(again.stored(), m.stored());
    let bible = again.settings().addresses[0].clone();
    assert_eq!(bible.address, "http://bible.example/");
    assert_eq!(bible.zoom, Some(150));
    let addresses = again.settings().addresses;
    assert_eq!(addresses.last().unwrap().transparent, Some(false));
    assert_eq!(again.settings().cameras[1].zoom, 105);
    assert_eq!(again.settings().moderatori_over, Some("sp-program".into()));
    assert_eq!(again.state().sources[0].name, "Ľavá");
    let recorder = again.state().recorder;
    assert_eq!((recorder.program_mbps, recorder.camera_mbps), (30, 60));
    assert_eq!(again.state().sound.delay_ms, -5);
    let buttons = ["moderatori", "cam2"].map(SourceId::from);
    assert_eq!(again.state().buttons, buttons);
    assert_eq!(again.settings().buttons, Some(buttons.into()));
    let recorded = ["cam3", "cam1"].map(SourceId::from);
    assert_eq!(again.settings().record_with_program, Some(recorded.into()));
    assert_eq!(again.state().outputs["HDMI-1"].show, Show::Multiview);
    assert!(!dir.file().with_extension("new").exists());
}

/// A vswitcher that starts again in the middle of a service goes on with what was on air.
#[test]
fn what_was_on_air_comes_back() {
    let mut m = Switcher::new(setup()).unwrap();
    let start = m.stored().chosen.unwrap();
    let mut store = |name: &str, args: serde_json::Value| {
        let command = serde_json::from_value(json!({"name": name, "args": args})).unwrap();
        let effects = m.apply(command, 10).unwrap().effects;
        assert!(effects.len() <= 1, "{effects:?}");
        effects.contains(&Effect::Store)
    };
    for (name, args) in [
        ("preview", json!({"source": "moderatori"})),
        ("take", json!({"kind": "fade", "durationMs": 1000})),
        ("cg", json!({"layer": "presenter", "on": true})),
        ("moderatori", json!({"camera": "cam2"})),
        ("grading", json!({"source": "cam3"})),
        ("crew", json!({"cam4": true})),
    ] {
        assert!(store(name, args.clone()), "{name} is stored");
        // The same again is no news for the disk, and a cut in a fade only ends it.
        let args = if name == "take" {
            json!({"kind": "cut"})
        } else {
            args
        };
        assert!(!store(name, args), "{name} again");
    }
    let stored = m.stored();
    let stored: Stored = serde_json::from_value(serde_json::to_value(stored).unwrap()).unwrap();

    let mut again = Switcher::new(setup()).unwrap();
    assert_eq!(again.restore(stored.clone()), []);
    let state = again.state();
    assert_eq!(state.program, "moderatori".into());
    assert_eq!(state.preview, start.program);
    let cg = |layer| state.cg[&layer].state;
    // There is no fade from nothing.
    assert_eq!(cg(SourceId::from("presenter")), CgPhase::On);
    assert_eq!(cg(SourceId::from("sp-program")), CgPhase::Off);
    assert_eq!(state.moderatori.camera, "cam2".into());
    assert_eq!(state.grading.source, "cam3".into());
    assert!(state.crew.cam4);
    assert_eq!(again.stored(), stored);

    // Each of them that does not fit any more is left out alone.
    let mut wrong = stored.clone();
    // The camera is taken from here only when the file has no scenes.
    wrong.scenes = None;
    let chosen = wrong.chosen.as_mut().unwrap();
    (chosen.program, chosen.moderatori) = ("cam9".into(), "bible".into());
    let mut third = Switcher::new(setup()).unwrap();
    assert_eq!(third.restore(wrong).len(), 2);
    let kept = third.stored().chosen.unwrap();
    assert_eq!(
        (kept.program, kept.moderatori),
        (start.program.clone(), start.moderatori.clone())
    );
    assert_eq!(
        (kept.preview, kept.grading),
        (start.program.clone(), "cam3".into())
    );
    let mut wrong = stored.clone();
    let chosen = wrong.chosen.as_mut().unwrap();
    (chosen.preview, chosen.grading) = ("cam9".into(), "bible".into());
    let mut fourth = Switcher::new(setup()).unwrap();
    assert_eq!(fourth.restore(wrong).len(), 2);
    let kept = fourth.stored().chosen.unwrap();
    assert_eq!(
        (kept.program, kept.moderatori),
        ("moderatori".into(), "cam2".into())
    );
    assert_eq!(
        (kept.preview, kept.grading),
        (start.preview.clone(), start.grading.clone())
    );

    // A file from before it had none.
    let old = Stored {
        sources: None,
        scenes: None,
        chosen: None,
        ..stored
    };
    let mut fifth = Switcher::new(setup()).unwrap();
    assert_eq!(fifth.restore(old), []);
    assert_eq!(fifth.stored().chosen, Some(start));
}

#[test]
fn nothing_stored_is_no_error() {
    assert_eq!(Stored::load(&Dir::new("none").file()).unwrap(), None);
}

#[test]
fn a_damaged_file_is_named_and_put_aside() {
    let dir = Dir::new("damaged");
    fs::create_dir_all(dir.file().parent().unwrap()).unwrap();
    fs::write(dir.file(), "{").unwrap();
    let e = Stored::load(&dir.file()).unwrap_err();
    assert!(matches!(e, StoreError::Damaged { .. }));
    assert!(e.to_string().contains("vswitcher.json"));
    let aside = fs::read_to_string(dir.file().with_extension("damaged"));
    assert_eq!(aside.unwrap(), "{");
    assert_eq!(Stored::load(&dir.file()).unwrap(), None);
}

#[test]
fn a_place_that_cannot_be_written_or_read_is_named() {
    let dir = Dir::new("place");
    fs::create_dir_all(dir.file()).unwrap();
    let stored = Switcher::new(setup()).unwrap().stored();
    assert!(matches!(
        stored.save(&dir.file()),
        Err(StoreError::Io { .. })
    ));
    assert!(matches!(
        Stored::load(&dir.file()),
        Err(StoreError::Io { .. })
    ));
}

#[test]
fn what_cannot_be_read_is_kept_beside_the_new_one_if_it_is_there() {
    let dir = Dir::new("beside");
    let stored = Switcher::new(setup()).unwrap().stored();
    assert_eq!(stored.save_beside(&dir.file()).unwrap(), None);
    for name in ["unread-1", "unread-2"] {
        let kept = dir.file().with_extension(name);
        assert_eq!(stored.save_beside(&dir.file()).unwrap(), Some(kept.clone()));
        assert!(kept.exists());
        assert_eq!(Stored::load(&dir.file()).unwrap().as_ref(), Some(&stored));
    }
}

#[test]
fn it_is_known_when_something_in_the_file_would_be_lost() {
    let dir = Dir::new("lose");
    let stored = Switcher::new(setup()).unwrap().stored();
    assert!(stored.would_lose(&dir.file()), "nobody knows what is there");
    stored.save(&dir.file()).unwrap();
    assert!(!stored.would_lose(&dir.file()));
    let mut newer = serde_json::to_value(&stored).unwrap();
    newer["settings"]["newThing"] = 7.into();
    fs::write(dir.file(), newer.to_string()).unwrap();
    assert!(stored.would_lose(&dir.file()));
}

/// A vswitcher that does not start is worse than one with a part of the settings.
#[test]
fn what_no_longer_fits_is_left_out_and_the_operator_is_told() {
    let mut old = Switcher::new(setup()).unwrap();
    let mut s = old.settings();
    s.names[0].name = "Ľavá".into();
    s.fade_ms = 700;
    old.set_settings(s).unwrap();
    let mut stored = old.stored();
    let start = Switcher::new(setup()).unwrap().stored();
    stored.settings.names[1].id = "cam9".into();
    let crew = stored.views.get_mut(&ViewId::Crew).unwrap();
    crew.areas[0].fields[0] = Field::of("cam9");
    let shading = stored.views.get_mut(&ViewId::Shading).unwrap();
    shading.areas[0].fields[0] = Field::of("cam7");
    let shading = shading.clone();

    let mut m = Switcher::new(setup()).unwrap();
    let unknown = || CommandError::UnknownSource("cam9".into());
    assert_eq!(m.restore(stored), [unknown(), unknown()]);
    let state = m.state();
    assert_eq!(state.sources[0].name, "Ľavá");
    assert_eq!(state.views[&ViewId::Shading], shading);
    assert_eq!(state.views[&ViewId::Crew], start.views[&ViewId::Crew]);
    assert_eq!(m.settings().fade_ms, 700);
    assert_eq!(state.alerts.len(), 1);
    assert_eq!(state.alerts[0].code, AlertCode::SettingsIncomplete);

    m.set_view(ViewId::Crew, shading).unwrap();
    assert_eq!(m.state().alerts, [], "the operator has set them again");
}

#[test]
fn everybody_hears_that_changes_do_not_get_to_the_disk() {
    let mut m = Switcher::new(setup()).unwrap();
    assert_eq!(m.set_not_stored(false), None);
    let change = m.set_not_stored(true).unwrap();
    assert_eq!(change.set["alerts"][0]["code"], "not_stored");
    assert_eq!(m.set_not_stored(true), None);
    let change = m.set_not_stored(false).unwrap();
    assert_eq!(change.set["alerts"], serde_json::json!([]));
}

/// The connectors are said at the start, so an old file neither adds one nor takes one away.
#[test]
fn only_the_outputs_of_this_start_are_there() {
    let mut m = Switcher::new(setup()).unwrap();
    let mut stored = serde_json::to_value(m.stored()).unwrap();
    let mut restored = |outputs| {
        stored["outputs"] = outputs;
        let stored = serde_json::from_value(stored.clone()).unwrap();
        assert_eq!(m.restore(stored), []);
        serde_json::to_value(m.state().outputs).unwrap()
    };
    let multiview = json!({"HDMI-1": {"show": "multiview"}});
    let old = json!({"HDMI-0": "program", "HDMI-1": "multiview"});
    assert_eq!(restored(old), multiview);
    // A newer vswitcher could show more.
    assert_eq!(restored(json!({"HDMI-1": "clock"})), multiview);
    stored.as_object_mut().unwrap().remove("outputs");
    let before_outputs: Stored = serde_json::from_value(stored).unwrap();
    assert_eq!(before_outputs.outputs, Default::default());
}

#[test]
fn a_setting_that_no_longer_fits_is_left_out() {
    let mut m = Switcher::new(setup()).unwrap();
    let mut stored = m.stored();
    stored.settings.addresses[0].address = "bible".into();
    stored.settings.moderatori_over = Some("cam1".into());
    stored.settings.buttons = Some(vec!["cam9".into()]);
    stored.settings.cameras[0].zoom = 99;
    stored.settings.cameras[1].id = "cam9".into();
    assert_eq!(m.restore(stored).len(), 5);
    assert_eq!(m.state().buttons, []);
    assert_eq!(m.settings(), Switcher::new(setup()).unwrap().settings());

    let mut stored = m.stored();
    // The others keep their order.
    stored.settings.buttons = Some(["cam2", "cam9", "cam1"].map(SourceId::from).into());
    stored.settings.record_with_program =
        Some(["cam3", "bible", "cam1"].map(SourceId::from).into());
    assert_eq!(m.restore(stored.clone()).len(), 2);
    assert_eq!(m.state().buttons, ["cam2", "cam1"].map(SourceId::from));
    let recorded = ["cam3", "cam1"].map(SourceId::from);
    assert_eq!(m.settings().record_with_program, Some(recorded.into()));

    let mut m = Switcher::new(setup()).unwrap();
    stored.settings.buttons = None;
    stored.settings.record_with_program = Some(vec!["cam1".into(); 2]);
    stored.settings.program_mbps = Some(0);
    stored.settings.camera_mbps = Some(121);
    stored.settings.sound_delay_ms = Some(1001);
    assert_eq!(m.restore(stored).len(), 4);
    assert_eq!(m.settings(), Switcher::new(setup()).unwrap().settings());

    let mut stored = m.stored();
    (stored.settings.fade_ms, stored.settings.cg_fade_ms) = (99_999, 200);
    assert_eq!(m.restore(stored).len(), 1);
    assert_eq!((m.settings().fade_ms, m.settings().cg_fade_ms), (500, 200));
    m.set_settings(m.settings()).unwrap();
    assert_eq!(m.state().alerts, []);
}

#[test]
fn a_source_has_one_button_or_none() {
    let mut m = Switcher::new(setup()).unwrap();
    let mut set = |buttons: Option<&[&str]>| {
        let mut settings = m.settings();
        settings.buttons = buttons.map(|ids| ids.iter().map(|id| SourceId::from(*id)).collect());
        let answer = m.set_settings(settings).map(|_| ());
        let ids: Vec<String> = m.state().buttons.into_iter().map(|id| id.0).collect();
        (answer, ids.join(" "))
    };
    assert_eq!(set(Some(&["cam2", "cam1"])), (Ok(()), "cam2 cam1".into()));
    let (answer, buttons) = set(Some(&["cam3", "cam2", "cam3"]));
    let text = answer.unwrap_err().to_string();
    assert_eq!(text, "'cam3' has two buttons");
    assert_eq!(buttons, "cam2 cam1");
    let unknown = Err(CommandError::UnknownSource("cam9".into()));
    assert_eq!(set(Some(&["cam9"])), (unknown, "cam2 cam1".into()));
    // A client that does not know them changes nothing.
    assert_eq!(set(None), (Ok(()), "cam2 cam1".into()));
    assert_eq!(set(Some(&[])), (Ok(()), "".into()));
}
