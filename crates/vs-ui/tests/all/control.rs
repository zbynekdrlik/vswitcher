use vs_api::*;
use vs_ui::control::*;

use crate::strih::{ids, state, switcher};

fn names<'a>(choices: impl IntoIterator<Item = &'a Choice>) -> Vec<&'a str> {
    let chosen = choices.into_iter().filter(|it| it.is_chosen);
    chosen.map(|it| it.name.as_str()).collect()
}

#[test]
fn the_cameras_and_moderatori_have_a_button_until_people_choose() {
    let mut state = state();
    let cameras = ["cam1", "cam2", "cam3", "cam4", "cam5", "cam6", "cam7"];
    let mut usual = ids(&cameras);
    usual.push("moderatori".into());
    assert_eq!(shown(&state), usual);
    let hidden = |state: &State| {
        let hidden = without_button(state, &shown(state)).into_iter();
        hidden.map(|(id, _)| id).collect::<Vec<_>>()
    };
    let others = [
        "bible",
        "camera-info",
        "ableset",
        "presenter",
        "moderatori-page",
        "moderatori-ndi",
        "sp-program",
    ];
    assert_eq!(hidden(&state), ids(&others));

    state.buttons = ids(&["bible", "cam2"]);
    let tiles = tiles(&state);
    let seen: Vec<_> = tiles.iter().map(|it| (it.name.as_str(), it.look)).collect();
    assert_eq!(seen, [("Bible", Look::Plain), ("Cam 2", Look::Preview)]);
    assert_eq!(hidden(&state).len(), 13);
    let with = with_button(&state, &ids(&["cam2", "cam9", "bible"]));
    let named = [("cam2", "Cam 2"), ("bible", "Bible")];
    assert_eq!(with, named.map(|(id, name)| (id.into(), name.into())));
    assert_eq!(
        without_button(&state, &[])[0],
        ("cam1".into(), "Cam 1".into())
    );
}

#[test]
fn a_button_shows_program_and_preview_as_they_are_on_the_strih() {
    let mut switcher = switcher();
    let looks = |state: &State| {
        let looks = tiles(state).into_iter().map(|it| it.look.class());
        looks.take(3).collect::<Vec<_>>()
    };
    assert_eq!(looks(&switcher.state()), ["program", "preview", ""]);
    let fade = Command::Take(TakeArgs {
        kind: TransitionKind::Fade,
        duration_ms: None,
    });
    switcher.apply(fade, 1).unwrap();
    // Both are in the picture until the end of the fade.
    assert_eq!(looks(&switcher.state()), ["program", "program", ""]);
    for frame in 2..60 {
        switcher.step(frame);
    }
    assert_eq!(looks(&switcher.state()), ["preview", "program", ""]);
    assert_eq!(Look::On.class(), "on");
    let words = [Look::Program, Look::Preview, Look::Plain, Look::On].map(Look::words);
    assert_eq!(words, [Some("v programe"), Some("v náhľade"), None, None]);
}

#[test]
fn a_button_says_that_its_picture_does_not_come() {
    let mut switcher = switcher();
    for (signal, words) in [
        (Signal::Ok, None),
        (Signal::Late, Some("mešká")),
        (Signal::Lost, Some("bez obrazu")),
    ] {
        switcher.set_signal(&"cam3".into(), signal).unwrap();
        assert_eq!(tiles(&switcher.state())[2].trouble, words);
    }
}

#[test]
fn the_buttons_can_be_put_in_another_order() {
    let now = ids(&["cam1", "cam2", "cam3"]);
    let move_to = |id: &str, how| moved(&now, &id.into(), how);
    assert_eq!(
        move_to("cam2", Move::Before),
        Some(ids(&["cam2", "cam1", "cam3"]))
    );
    assert_eq!(
        move_to("cam2", Move::After),
        Some(ids(&["cam1", "cam3", "cam2"]))
    );
    assert_eq!(move_to("cam2", Move::Away), Some(ids(&["cam1", "cam3"])));
    let with_bible = ids(&["cam1", "cam2", "cam3", "bible"]);
    assert_eq!(move_to("bible", Move::Here), Some(with_bible));
    // The ends of the row, what is not in it, and what is there already.
    for (id, how) in [
        ("cam1", Move::Before),
        ("cam3", Move::After),
        ("bible", Move::Before),
        ("bible", Move::Away),
        ("cam1", Move::Here),
    ] {
        assert_eq!(move_to(id, how), None, "{id} {how:?}");
    }
    // An empty order would mean the usual one.
    assert_eq!(moved(&ids(&["cam1"]), &"cam1".into(), Move::Away), None);
}

#[test]
fn every_source_of_cg_has_a_button_that_says_how_it_goes() {
    let mut state = state();
    let seen = |state: &State| {
        let buttons = cg(state).into_iter();
        buttons
            .map(|it| (it.name, it.note, it.is_on))
            .collect::<Vec<_>>()
    };
    let of = |name: &str, note, is_on| (format!("CG {name}"), note, is_on);
    let mut names = seen(&state);
    names.sort();
    let presenter = of("Presenter", "vypnuté", false);
    assert_eq!(
        names,
        [presenter.clone(), of("SP-program", "vypnuté", false)]
    );
    for (phase, note, is_on) in [
        (CgPhase::FadingIn, "zapína sa", true),
        (CgPhase::On, "v programe", true),
        (CgPhase::FadingOut, "vypína sa", false),
    ] {
        state.cg.get_mut(&"sp-program".into()).unwrap().state = phase;
        let mut names = seen(&state);
        names.sort();
        assert_eq!(names, [presenter.clone(), of("SP-program", note, is_on)]);
    }
    // The one that lies above comes first.
    let ids = |state: &State| cg(state).into_iter().map(|it| it.id).collect::<Vec<_>>();
    let from_above = |state: &State| {
        let items = state.scenes[&"cg".into()].iter().rev();
        items.map(|it| it.source.clone()).collect::<Vec<_>>()
    };
    assert_eq!(ids(&state), from_above(&state));
    state.scenes.get_mut(&"cg".into()).unwrap().reverse();
    assert_eq!(ids(&state), from_above(&state));
    state.cg.remove(&"presenter".into());
    assert_eq!(ids(&state), [SourceId::from("sp-program")]);
}

#[test]
fn only_cameras_can_be_chosen_for_moderatori_shading_and_a_recording() {
    let mut state = state();
    assert_eq!(moderatori(&state).len(), 7);
    assert_eq!(names(&moderatori(&state)), ["Cam 3"]);
    // Shading looks at the program too.
    assert_eq!(grading(&state).len(), 8);
    assert_eq!(names(&grading(&state)), ["Cam 1"]);
    state.grading.source = SourceId::PROGRAM.into();
    assert_eq!(names(&grading(&state)), ["Program"]);

    assert_eq!(recorded(&state).len(), 7);
    assert_eq!(names(&recorded(&state)), [""; 0]);
    assert_eq!(recorded_too(&state), "");
    let recording = |active| Recording {
        active,
        ..state.recording.clone()
    };
    let recordings = [
        ("cam2".into(), recording(true)),
        ("cam4".into(), recording(false)),
    ];
    state.camera_recordings = recordings.into();
    assert_eq!(names(&recorded(&state)), ["Cam 2"]);
    assert_eq!(recorded_too(&state), "", "it has no file yet");
    let cam2 = state.camera_recordings.get_mut(&"cam2".into()).unwrap();
    cam2.file = Some("2026-12-24 10-05-07 cam2.mkv".into());
    assert_eq!(recorded_too(&state), " + Cam 2");
}

#[test]
fn it_is_said_which_cameras_begin_with_the_program() {
    let mut state = state();
    let row = |state: &State| says(&recorded(state), &begins(state));
    assert_eq!(row(&state), "žiadnu");
    state.recorder.with_program = vec!["cam7".into()];
    assert_eq!(row(&state), "začne s programom: Cam 7");
    state.recorder.with_program.push("cam6".into());
    assert_eq!(row(&state), "začnú s programom: Cam 6, Cam 7");
    let recording = Recording {
        active: true,
        ..state.recording.clone()
    };
    let recordings = &mut state.camera_recordings;
    recordings.insert("cam2".into(), recording.clone());
    recordings.insert("cam6".into(), recording);
    assert_eq!(row(&state), "Cam 2, Cam 6, začne s programom: Cam 7");
    // One that does not run while the program is recorded was stopped by somebody.
    state.recording.active = true;
    assert_eq!(row(&state), "Cam 2, Cam 6");
}

#[test]
fn the_button_of_the_recording_says_when_the_program_is_not_recorded() {
    let mut state = state();
    assert_eq!(recording(&state), ("Nahrávať program", "nie"));
    state.recording.active = true;
    assert_eq!(recording(&state), ("Program sa nahráva", "začína"));
    let alert = |source: Option<&str>| Alert {
        code: AlertCode::NotRecording,
        source: source.map(Into::into),
        text: "sa nenahráva".into(),
        reason: None,
    };
    state.alerts = vec![alert(Some("cam2"))];
    assert_eq!(recording(&state), ("Program sa nahráva", "začína"));
    state.alerts.push(alert(None));
    assert_eq!(recording(&state), ("Program sa nenahráva", "chyba"));
}
