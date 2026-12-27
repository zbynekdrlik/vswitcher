//! What clicks, buttons and keys ask vswitcher for.

use std::time::Duration;

use serde_json::{Value, json};
use vs_api::{
    Area, CgPhase, Command, Field, Layout, SceneItem, SourceId, State, TransitionKind, ViewId,
};
use vs_core::Switcher;
use vs_hand::{Action, DOUBLE_CLICK, Hand, Key, field_at};

fn state() -> State {
    let setup = vs_desk::strih("test", "0.0.0");
    Switcher::new(setup).unwrap().state()
}

fn json(command: Option<Command>) -> Value {
    serde_json::to_value(command).unwrap()
}

fn preview(source: &str) -> Value {
    json!({"name": "preview", "args": {"source": source}})
}

fn cut_to(source: &str) -> Value {
    json!({"name": "program", "args": {"source": source, "kind": "cut"}})
}

#[test]
fn a_click_is_preview_and_a_double_click_is_program() {
    let (state, start) = (state(), Duration::from_secs(9));
    let mut hand = Hand::default();
    let mut click = |field, source: &str, ms| {
        let now = start + Duration::from_millis(ms);
        json(hand.field(field, &source.into(), &state, now, now))
    };
    assert_eq!(click(4, "cam3", 0), preview("cam3"));
    assert_eq!(click(4, "cam3", 300), cut_to("cam3"));
    // The third click starts anew.
    assert_eq!(click(4, "cam3", 400), preview("cam3"));
    // Too late for a double click, but it can be the first of the next one.
    assert_eq!(click(4, "cam3", 701), preview("cam3"));
    assert_eq!(click(4, "cam3", 900), cut_to("cam3"));
    // Two fields are not a double click, also when they show the same.
    assert_eq!(click(4, "cam3", 2000), preview("cam3"));
    assert_eq!(click(5, "cam4", 2100), preview("cam4"));
    assert_eq!(click(9, "cam4", 2200), preview("cam4"));
    // Every source can go to program, not only a camera.
    assert_eq!(click(3, "bible", 3000), preview("bible"));
    assert_eq!(click(3, "bible", 3100), cut_to("bible"));
    // Grading is the camera that shading looks at.
    assert_eq!(click(14, "grading", 4000), preview("cam1"));
    assert_eq!(click(14, "grading", 4100), cut_to("cam1"));
    // What always shows the preview or the program is no source, and CG is a layer.
    // Nor is there anything to choose in how vswitcher keeps up.
    for (field, source) in [(0, "preview"), (1, "program"), (13, "cg"), (15, "status")] {
        assert_eq!(click(field, source, 5000), Value::Null, "{source}");
    }
    assert_eq!(DOUBLE_CLICK, Duration::from_millis(300));
}

/// A page with titles has nothing under it. Nobody cuts from a camera to it by a click on its field.
#[test]
fn a_layer_of_cg_is_nothing_to_choose() {
    let (mut state, now) = (state(), Duration::from_secs(9));
    let mut hand = Hand::default();
    let mut click =
        |source: &str, state: &State| json(hand.field(13, &source.into(), state, now, now));
    for layer in ["presenter", "sp-program"] {
        assert_eq!(click(layer, &state), Value::Null, "{layer}");
        assert_eq!(click(layer, &state), Value::Null, "{layer}");
    }
    // With a scene of its own it is something to cut to.
    let items = vec![SceneItem::on("presenter"), SceneItem::on("cg")];
    state.scenes.insert("presenter".into(), items);
    assert_eq!(click("presenter", &state), preview("presenter"));
}

/// Shading looks at the program now and then.
#[test]
fn the_program_in_grading_is_nothing_to_choose() {
    let (mut state, now) = (state(), Duration::from_secs(9));
    state.grading.source = "program".into();
    let mut hand = Hand::default();
    for _ in 0..2 {
        let command = hand.field(14, &"grading".into(), &state, now, now);
        assert_eq!(json(command), Value::Null);
    }
}

/// Shading can choose another camera just then. Nobody has clicked that one.
#[test]
fn another_camera_in_grading_is_not_cut_to() {
    let (mut state, now) = (state(), Duration::from_secs(9));
    let mut hand = Hand::default();
    let grading = "grading".into();
    let mut click = |state: &State| json(hand.field(14, &grading, state, now, now));
    assert_eq!(click(&state), preview("cam1"));
    state.grading.source = "cam5".into();
    assert_eq!(click(&state), preview("cam5"));
    assert_eq!(click(&state), cut_to("cam5"));
}

/// The window was busy, and then it learns of both at once.
#[test]
fn two_clicks_that_waited_are_a_double_click_only_when_they_must_be() {
    let (state, start) = (state(), Duration::from_secs(9));
    let at = |ms| start + Duration::from_millis(ms);
    let mut hand = Hand::default();
    let mut click = |since, now| json(hand.field(4, &"cam3".into(), &state, at(since), at(now)));
    // The first one may have been pressed 301 ms before the second one.
    assert_eq!(click(0, 300), preview("cam3"));
    assert_eq!(click(0, 301), preview("cam3"));
    assert_eq!(click(1000, 1250), preview("cam3"));
    assert_eq!(click(1000, 1300), cut_to("cam3"));
    // A time from before the first one says nothing of how far apart they are.
    assert_eq!(click(5000, 5000), preview("cam3"));
    assert_eq!(click(4000, 4000), preview("cam3"));
}

#[test]
fn a_button_between_two_clicks_makes_them_two() {
    let (state, now) = (state(), Duration::from_secs(9));
    let mut hand = Hand::default();
    let take = Action::Take(TransitionKind::Cut);
    let camera = Key::Camera {
        number: 1,
        program: false,
    };
    type Between<'a> = &'a dyn Fn(&mut Hand) -> Option<Command>;
    let between: [Between; 2] = [&|h| h.action(take.clone(), &state), &|h| {
        h.key(camera.clone(), &state)
    }];
    for between in between {
        assert_eq!(
            json(hand.field(2, &"cam1".into(), &state, now, now)),
            preview("cam1")
        );
        assert!(between(&mut hand).is_some());
        assert_eq!(
            json(hand.field(2, &"cam1".into(), &state, now, now)),
            preview("cam1")
        );
        assert_eq!(
            json(hand.field(2, &"cam1".into(), &state, now, now)),
            cut_to("cam1")
        );
    }
}

#[test]
fn buttons_ask_for_what_the_operator_does_not_have() {
    let mut state = state();
    let mut hand = Hand::default();
    for (phase, wanted) in [
        (CgPhase::Off, true),
        (CgPhase::FadingOut, true),
        (CgPhase::On, false),
        (CgPhase::FadingIn, false),
    ] {
        state
            .cg
            .get_mut(&SourceId::from("sp-program"))
            .unwrap()
            .state = phase;
        let command = hand.action(Action::Cg(SourceId::from("sp-program")), &state);
        let args = json!({"layer": "sp-program", "on": wanted});
        assert_eq!(json(command), json!({"name": "cg", "args": args}));
    }
    for (kind, word) in [(TransitionKind::Cut, "cut"), (TransitionKind::Fade, "fade")] {
        let command = hand.action(Action::Take(kind), &state);
        assert_eq!(
            json(command),
            json!({"name": "take", "args": {"kind": word}})
        );
    }
    state.cg.clear();
    let command = hand.action(Action::Cg(SourceId::from("presenter")), &state);
    assert_eq!(command, None);
}

#[test]
fn a_camera_for_moderatori_is_chosen_by_a_click() {
    let (state, now) = (state(), Duration::from_secs(9));
    let mut hand = Hand::default();
    assert_eq!(hand.action(Action::ChooseModeratori, &state), None);
    assert!(hand.is_choosing());
    // Only a camera can be in it.
    assert_eq!(hand.field(3, &"bible".into(), &state, now, now), None);
    assert!(hand.is_choosing());
    let command = hand.field(6, &"cam5".into(), &state, now, now);
    let wanted = json!({"name": "moderatori", "args": {"camera": "cam5"}});
    assert_eq!(json(command), wanted);
    assert!(!hand.is_choosing());
    // The next click is a click again, and not the second one of a double click.
    let command = hand.field(6, &"cam5".into(), &state, now, now);
    assert_eq!(json(command), preview("cam5"));

    for end in [Key::Action(Action::ChooseModeratori), Key::Cancel] {
        assert_eq!(
            hand.key(Key::Action(Action::ChooseModeratori), &state),
            None
        );
        assert!(hand.is_choosing());
        assert_eq!(hand.key(end.clone(), &state), None);
        assert!(!hand.is_choosing(), "{end:?}");
    }
}

#[test]
fn a_number_is_a_camera() {
    let state = state();
    let mut hand = Hand::default();
    let mut key = |number, program| json(hand.key(Key::Camera { number, program }, &state));
    assert_eq!(key(1, false), preview("cam1"));
    assert_eq!(key(7, false), preview("cam7"));
    assert_eq!(key(7, true), cut_to("cam7"));
    assert_eq!(key(0, true), Value::Null);
    assert_eq!(key(8, true), Value::Null, "there are seven");
}

/// The bar asks for a camera then.
#[test]
fn a_number_can_be_the_camera_for_moderatori() {
    let state = state();
    let mut hand = Hand::default();
    for (number, program) in [(6, false), (3, true)] {
        hand.action(Action::ChooseModeratori, &state);
        // There is none, so it still waits for one.
        let none = Key::Camera { number: 8, program };
        assert_eq!(hand.key(none, &state), None);
        let command = hand.key(Key::Camera { number, program }, &state);
        let camera = format!("cam{number}");
        let wanted = json!({"name": "moderatori", "args": {"camera": camera}});
        assert_eq!(json(command), wanted);
        assert!(!hand.is_choosing());
    }
}

#[test]
fn a_place_in_the_view_is_a_field() {
    let layout = Layout {
        width: 2560,
        height: 1440,
        areas: vec![Area {
            x: 1280,
            y: 720,
            width: 1280,
            height: 720,
            cols: 2,
            rows: 1,
            fields: vec![Field::of("cam1"), Field::default()],
        }],
    };
    let at = |x, y| field_at(&layout, x, y).map(|(number, id)| (number, id.0));
    let first = Some((0, "cam1".to_string()));
    assert_eq!(at(1280.0, 720.0), first);
    assert_eq!(at(1919.9, 1439.9), first);
    assert_eq!(at(1279.9, 720.0), None);
    assert_eq!(at(1280.0, 719.9), None);
    assert_eq!(at(1920.0, 800.0), None, "a free field");
    assert_eq!(at(1500.0, 1440.0), None);
}

/// The picture of the stream is seen small over the program, and nobody cuts to it by a click there.
#[test]
fn a_click_on_a_small_picture_over_the_program_does_nothing() {
    let mut state = state();
    let mut stream = state.sources[0].clone();
    stream.id = "stream".into();
    state.sources.push(stream);
    let layout = state.views.get_mut(&ViewId::Multiview).unwrap();
    layout.areas.push(Area {
        x: 2076,
        y: 496,
        width: 384,
        height: 216,
        cols: 1,
        rows: 1,
        fields: vec![Field::of("stream")],
    });
    let layout = state.views[&ViewId::Multiview].clone();
    let now = Duration::from_secs(9);
    for (x, y) in [(2076.0, 496.0), (2268.0, 604.0), (2459.0, 711.0)] {
        let (number, clicked) = field_at(&layout, x, y).unwrap();
        assert_eq!((number, clicked.as_str()), (1, "program"));
        let command = Hand::default().field(number, &clicked, &state, now, now);
        assert_eq!(command, None);
    }
    // Where it has a field of its own, it is a source like any other.
    let command = Hand::default().field(20, &"stream".into(), &state, now, now);
    assert_eq!(json(command), preview("stream"));
}
