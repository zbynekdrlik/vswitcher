//! The mixing logic, frame by frame. The grid has 30 frames a second, so 500 ms are 15 frames.

use serde_json::json;
use vs_api::*;
use vs_core::*;

pub(crate) fn setup() -> Setup {
    let mut sources: Vec<SourceDef> = (1..=7)
        .map(|n| SourceDef::new(&format!("cam{n}"), &format!("Cam {n}"), SourceKind::Camera))
        .collect();
    sources.push(SourceDef::new(
        "moderatori",
        "Moderatori",
        SourceKind::Composition,
    ));
    for (id, name) in [
        ("bible", "Bible"),
        ("camera-info", "Camera info"),
        ("ableset", "Ableset"),
        ("presenter", "Presenter"),
        ("moderatori-page", "Stránka"),
    ] {
        sources.push(SourceDef::new(id, name, SourceKind::Page));
    }
    let sp_program = SourceDef::new("sp-program", "SP-program", SourceKind::Ndi);
    sources.push(sp_program);
    Setup {
        box_name: "test".into(),
        version: "0.0.0".into(),
        rate: 30,
        sources,
        program: "cam5".into(),
        preview: "cam2".into(),
        moderatori: "cam3".into(),
        moderatori_over: "moderatori-page".into(),
        scenes: ["bible", "camera-info", "ableset"]
            .map(SourceId::from)
            .into(),
        cg: ["sp-program", "presenter"].map(SourceId::from).into(),
        grading: "cam3".into(),
        outputs: [("HDMI-1".to_string(), Show::Program)].into(),
        ndi: vec![NdiSetting {
            id: "program".into(),
            name: "2ME PGM".into(),
            show: "program".into(),
            on: false,
        }],
    }
}

pub(crate) fn switcher() -> Switcher {
    let mut m = Switcher::new(setup()).unwrap();
    for n in 1..=7 {
        m.set_signal(&SourceId::new(format!("cam{n}")), Signal::Ok)
            .unwrap();
    }
    m
}

pub(crate) fn send(m: &mut Switcher, frame: u64, name: &str, args: serde_json::Value) -> Applied {
    try_send(m, frame, name, args).unwrap()
}

pub(crate) fn try_send(
    m: &mut Switcher,
    frame: u64,
    name: &str,
    args: serde_json::Value,
) -> Result<Applied, CommandError> {
    let command = serde_json::from_value(json!({ "name": name, "args": args })).unwrap();
    m.apply(command, frame)
}

fn on_air(m: &Switcher) -> (String, String) {
    let s = m.state();
    (s.program.0, s.preview.0)
}

fn ids(list: &[SourceId]) -> Vec<&str> {
    list.iter().map(SourceId::as_str).collect()
}

fn source(m: &Switcher, id: &str) -> Source {
    let sources = m.state().sources;
    sources.into_iter().find(|s| s.id.as_str() == id).unwrap()
}

/// Gives the pages and the NDI sources these addresses.
fn give(m: &mut Switcher, addresses: &[(&str, &str)]) -> Result<Applied, CommandError> {
    let mut settings = m.settings();
    settings.addresses = addresses
        .iter()
        .map(|(id, address)| SourceAddress {
            id: (*id).into(),
            address: (*address).into(),
            zoom: None,
            transparent: None,
        })
        .collect();
    m.set_settings(settings)
}

fn pair(program: &str, preview: &str) -> (String, String) {
    (program.into(), preview.into())
}

#[test]
fn a_cut_swaps_program_and_preview() {
    let mut m = switcher();
    send(&mut m, 1, "take", json!({"kind": "cut"}));
    assert_eq!(on_air(&m), pair("cam2", "cam5"));
    let t = m.state().transition;
    assert!(!t.active);
    assert_eq!(t.kind, TransitionKind::Cut);
    assert_eq!(t.from, None);
}

#[test]
fn a_fade_lasts_exactly_its_frames() {
    let mut m = switcher();
    send(&mut m, 100, "take", json!({"kind": "fade"}));
    assert_eq!(on_air(&m), pair("cam2", "cam5"));
    let t = m.state().transition;
    assert_eq!((t.active, t.kind), (true, TransitionKind::Fade));
    assert_eq!((t.duration_ms, t.from), (500, Some("cam5".into())));
    assert_eq!(ids(&m.state().tally.program), ["cam2", "cam5"]);

    assert_eq!(m.step(114), None);
    assert!(m.state().transition.active);
    let change = m.step(115).unwrap();
    assert!(!m.state().transition.active);
    assert_eq!(ids(&m.state().tally.program), ["cam2"]);
    let mut parts: Vec<&String> = change.set.keys().collect();
    parts.sort();
    assert_eq!(parts, ["tally", "transition"]);
}

#[test]
fn a_fade_takes_the_length_it_is_given() {
    let mut m = switcher();
    send(
        &mut m,
        0,
        "take",
        json!({"kind": "fade", "durationMs": 1000}),
    );
    m.step(29);
    assert!(m.state().transition.active);
    m.step(30);
    assert!(!m.state().transition.active);
    assert_eq!(m.state().transition.duration_ms, 1000);
}

#[test]
fn a_fade_of_no_length_is_a_cut() {
    let mut m = switcher();
    send(&mut m, 1, "take", json!({"kind": "fade", "durationMs": 0}));
    assert_eq!(on_air(&m), pair("cam2", "cam5"));
    let t = m.state().transition;
    assert_eq!((t.active, t.kind), (false, TransitionKind::Cut));
}

#[test]
fn a_second_fade_waits_and_a_cut_ends_the_first() {
    let mut m = switcher();
    send(&mut m, 1, "take", json!({"kind": "fade"}));
    for (name, args) in [
        ("take", json!({"kind": "fade"})),
        ("program", json!({"source": "cam1", "kind": "fade"})),
    ] {
        let e = try_send(&mut m, 5, name, args).unwrap_err();
        assert_eq!(e, CommandError::TransitionActive);
    }
    assert_eq!(on_air(&m), pair("cam2", "cam5"));

    send(&mut m, 6, "take", json!({"kind": "cut"}));
    assert_eq!(
        on_air(&m),
        pair("cam2", "cam5"),
        "the cut must not swap back"
    );
    assert!(!m.state().transition.active);
}

#[test]
fn a_cut_straight_to_program_works_during_a_fade() {
    let mut m = switcher();
    send(&mut m, 1, "take", json!({"kind": "fade"}));
    send(
        &mut m,
        5,
        "program",
        json!({"source": "cam1", "kind": "cut"}),
    );
    assert_eq!(on_air(&m), pair("cam1", "cam2"));
    assert!(!m.state().transition.active);
    assert_eq!(ids(&m.state().tally.program), ["cam1"]);
}

#[test]
fn a_preview_chosen_during_a_fade_stays() {
    let mut m = switcher();
    send(&mut m, 1, "take", json!({"kind": "fade"}));
    send(&mut m, 5, "preview", json!({"source": "cam7"}));
    m.step(50);
    assert_eq!(on_air(&m), pair("cam2", "cam7"));
}

#[test]
fn straight_to_program_can_fade() {
    let mut m = switcher();
    send(
        &mut m,
        1,
        "program",
        json!({"source": "cam1", "kind": "fade"}),
    );
    assert_eq!(on_air(&m), pair("cam1", "cam5"));
    assert_eq!(m.state().transition.from, Some("cam5".into()));
}

#[test]
fn the_same_command_twice_does_no_harm() {
    let mut m = switcher();
    let args = json!({"source": "cam1", "kind": "cut"});
    let first = send(&mut m, 1, "program", args.clone());
    let second = send(&mut m, 2, "program", args);
    assert_eq!(on_air(&m), pair("cam1", "cam5"));
    assert_eq!(second.change, None);
    assert_eq!(first.done.rev, second.done.rev);
}

#[test]
fn moderatori_counts_as_the_camera_in_it() {
    let mut m = switcher();
    send(&mut m, 1, "preview", json!({"source": "moderatori"}));
    assert_eq!(ids(&m.state().tally.preview), ["cam3"]);
    send(&mut m, 2, "take", json!({"kind": "cut"}));
    assert_eq!(ids(&m.state().tally.program), ["cam3"]);
    send(&mut m, 3, "moderatori", json!({"camera": "cam1"}));
    assert_eq!(ids(&m.state().tally.program), ["cam1"]);
}

#[test]
fn the_same_camera_twice_in_a_fade_is_listed_once() {
    let mut m = switcher();
    send(
        &mut m,
        1,
        "program",
        json!({"source": "cam3", "kind": "cut"}),
    );
    send(
        &mut m,
        2,
        "program",
        json!({"source": "moderatori", "kind": "fade"}),
    );
    assert!(m.state().transition.active);
    assert_eq!(ids(&m.state().tally.program), ["cam3"]);
}

#[test]
fn a_page_lights_no_lamp() {
    let mut m = switcher();
    send(
        &mut m,
        1,
        "program",
        json!({"source": "bible", "kind": "cut"}),
    );
    assert!(m.state().tally.program.is_empty());
}

fn cg(m: &Switcher, layer: SourceId) -> CgPhase {
    m.state().cg[&layer].state
}

#[test]
fn cg_layers_fade_on_their_own() {
    let mut m = switcher();
    send(&mut m, 10, "cg", json!({"layer": "presenter", "on": true}));
    assert_eq!(cg(&m, SourceId::from("presenter")), CgPhase::FadingIn);
    assert_eq!(cg(&m, SourceId::from("sp-program")), CgPhase::Off);
    m.step(24);
    assert_eq!(cg(&m, SourceId::from("presenter")), CgPhase::FadingIn);
    let change = m.step(25).unwrap();
    assert_eq!(cg(&m, SourceId::from("presenter")), CgPhase::On);
    assert_eq!(change.set.keys().collect::<Vec<_>>(), ["cg"]);

    send(
        &mut m,
        30,
        "cg",
        json!({"layer": "sp-program", "on": "toggle", "fadeMs": 0}),
    );
    assert_eq!(cg(&m, SourceId::from("sp-program")), CgPhase::On);
    assert_eq!(cg(&m, SourceId::from("presenter")), CgPhase::On);
}

#[test]
fn cg_turned_round_goes_back_from_where_it_is() {
    let mut m = switcher();
    let toggle = json!({"layer": "presenter", "on": "toggle"});
    send(&mut m, 100, "cg", toggle.clone());
    // After 5 of 15 frames a third is seen, so going back takes 5 frames.
    send(&mut m, 105, "cg", toggle);
    assert_eq!(cg(&m, SourceId::from("presenter")), CgPhase::FadingOut);
    m.step(109);
    assert_eq!(cg(&m, SourceId::from("presenter")), CgPhase::FadingOut);
    m.step(110);
    assert_eq!(cg(&m, SourceId::from("presenter")), CgPhase::Off);
}

#[test]
fn asking_twice_for_cg_does_not_start_the_fade_again() {
    let mut m = switcher();
    let on = json!({"layer": "presenter", "on": true});
    send(&mut m, 100, "cg", on.clone());
    send(&mut m, 110, "cg", on);
    m.step(115);
    assert_eq!(cg(&m, SourceId::from("presenter")), CgPhase::On);
}

#[test]
fn a_running_cg_fade_can_be_cut_short() {
    let mut m = switcher();
    let slowly = |on: bool| json!({"layer": "presenter", "on": on, "fadeMs": 10_000});
    let at_once = |on: bool| json!({"layer": "presenter", "on": on, "fadeMs": 0});
    send(&mut m, 100, "cg", slowly(true));
    send(&mut m, 130, "cg", at_once(true));
    assert_eq!(cg(&m, SourceId::from("presenter")), CgPhase::On);
    send(&mut m, 200, "cg", slowly(false));
    send(&mut m, 230, "cg", at_once(false));
    assert_eq!(cg(&m, SourceId::from("presenter")), CgPhase::Off);
}

#[test]
fn the_same_cg_fade_asked_twice_ends_at_the_same_frame() {
    let mut m = switcher();
    let on = json!({"layer": "presenter", "on": true, "fadeMs": 1000});
    send(&mut m, 100, "cg", on.clone());
    send(&mut m, 110, "cg", on);
    m.step(129);
    assert_eq!(cg(&m, SourceId::from("presenter")), CgPhase::FadingIn);
    m.step(130);
    assert_eq!(cg(&m, SourceId::from("presenter")), CgPhase::On);
}

#[test]
fn the_state_says_the_length_of_the_running_fade() {
    let mut m = switcher();
    let mut s = m.settings();
    (s.fade_ms, s.cg_fade_ms) = (700, 300);
    m.set_settings(s).unwrap();
    let lengths = |m: &Switcher| {
        let s = m.state();
        let cg = ["presenter", "sp-program"].map(|l| s.cg[&SourceId::from(l)].fade_ms);
        (s.transition.duration_ms, cg)
    };
    assert_eq!(lengths(&m), (700, [300, 300]), "the usual ones before any");
    let slow = json!({"layer": "presenter", "on": true, "fadeMs": 4000});
    send(&mut m, 1, "cg", slow);
    send(
        &mut m,
        1,
        "take",
        json!({"kind": "fade", "durationMs": 2000}),
    );
    assert_eq!(lengths(&m), (2000, [4000, 300]));
    m.step(500);
    send(
        &mut m,
        500,
        "cg",
        json!({"layer": "presenter", "on": false}),
    );
    send(&mut m, 500, "take", json!({"kind": "fade"}));
    assert_eq!(lengths(&m), (700, [300, 300]));
}

#[test]
fn crew_and_grading_change() {
    let mut m = switcher();
    send(&mut m, 1, "crew", json!({"cam4": true}));
    assert!(m.state().crew.cam4);
    send(&mut m, 2, "grading", json!({"source": "program"}));
    assert_eq!(m.state().grading.source, "program".into());
    send(&mut m, 3, "grading", json!({"source": "cam6"}));
    assert_eq!(m.state().grading.source, "cam6".into());
}

/// A test that ends badly must not leave it in the next service unseen.
#[test]
fn a_measurement_code_is_told_and_does_not_outlive_a_start() {
    let mut m = switcher();
    let told = |m: &Switcher| {
        let alerts = m.state().alerts;
        let own = alerts
            .iter()
            .filter(|a| a.code == AlertCode::MeasurementCode);
        own.map(|a| a.text.clone()).collect::<Vec<_>>()
    };
    assert!(!m.state().measurement_code && !m.has_measurement_code());
    assert_eq!(told(&m), [""; 0]);
    let applied = send(&mut m, 1, "measurement-code", json!({"active": true}));
    assert_eq!(applied.effects, []);
    assert!(m.state().measurement_code && m.has_measurement_code());
    assert_eq!(told(&m), ["V programe je meracia značka"]);

    let mut again = switcher();
    assert_eq!(again.restore(m.stored()), []);
    assert!(!again.has_measurement_code());

    send(&mut m, 2, "measurement-code", json!({"active": false}));
    assert!(!m.state().measurement_code);
    assert_eq!(told(&m), [""; 0]);
}

#[test]
fn an_output_shows_the_program_or_the_multiview() {
    let mut m = switcher();
    let shown = |m: &Switcher| m.state().outputs["HDMI-1"].show;
    assert_eq!(shown(&m), Show::Program);
    let multiview = json!({"output": "HDMI-1", "show": "multiview"});
    let applied = send(&mut m, 1, "output", multiview);
    assert_eq!(applied.effects, [Effect::Store]);
    let outputs = json!({"HDMI-1": {"show": "multiview"}});
    assert_eq!(applied.change.unwrap().set["outputs"], outputs);
    assert_eq!(shown(&m), Show::Multiview);
    let program = json!({"output": "HDMI-1", "show": "program"});
    send(&mut m, 2, "output", program);
    assert_eq!(shown(&m), Show::Program);
}

#[test]
fn only_a_page_can_be_loaded_again() {
    let mut m = switcher();
    for n in 1..=2 {
        let a = send(&mut m, n, "reload", json!({"source": "bible"}));
        assert_eq!(a.effects, [Effect::ReloadPage("bible".into())]);
        // Who loads the pages reads it from the state, also when it was away.
        assert_eq!(source(&m, "bible").reloads, Some(n as u32));
    }
    assert_eq!(source(&m, "ableset").reloads, Some(0));
    for (id, reloads) in [("cam1", None), ("sp-program", None)] {
        let e = try_send(&mut m, 3, "reload", json!({ "source": id })).unwrap_err();
        assert_eq!(e.to_string(), format!("'{id}' is not a page"));
        assert_eq!(source(&m, id).reloads, reloads);
    }
}

#[test]
fn wrong_requests_change_nothing() {
    let mut m = switcher();
    let before = m.state();
    let cases = [
        (
            "preview",
            json!({"source": "cam9"}),
            ErrorCode::UnknownSource,
        ),
        (
            "program",
            json!({"source": "x", "kind": "cut"}),
            ErrorCode::UnknownSource,
        ),
        (
            "moderatori",
            json!({"camera": "bible"}),
            ErrorCode::WrongKind,
        ),
        (
            "grading",
            json!({"source": "moderatori"}),
            ErrorCode::WrongKind,
        ),
        (
            "take",
            json!({"kind": "fade", "durationMs": 10_001}),
            ErrorCode::BadRequest,
        ),
        (
            "cg",
            json!({"layer": "presenter", "on": true, "fadeMs": 10_001}),
            ErrorCode::BadRequest,
        ),
        (
            "cg",
            json!({"layer": "clock", "on": true}),
            ErrorCode::NotFound,
        ),
        ("take", json!({"kind": "wipe"}), ErrorCode::BadRequest),
        (
            "output",
            json!({"output": "HDMI-2", "show": "multiview"}),
            ErrorCode::NotFound,
        ),
        (
            "output",
            json!({"output": "HDMI-1", "show": "clock"}),
            ErrorCode::BadRequest,
        ),
        (
            "program",
            json!({"source": "cam1", "kind": "wipe"}),
            ErrorCode::BadRequest,
        ),
    ];
    for (name, args, code) in cases {
        let failed = Failed::from(try_send(&mut m, 1, name, args).unwrap_err());
        assert_eq!(failed.error.code, code, "{name}");
        assert!(!failed.ok);
    }
    assert_eq!(m.state(), before);
    send(
        &mut m,
        1,
        "take",
        json!({"kind": "fade", "durationMs": 10_000}),
    );
}

#[test]
fn a_source_without_a_picture_goes_on_air_with_a_warning() {
    let mut m = switcher();
    m.set_signal(&"cam2".into(), Signal::Lost).unwrap();
    let a = send(&mut m, 1, "take", json!({"kind": "cut"}));
    assert_eq!(a.done.warning, Some(Warning::NoSignal));
    let a = send(&mut m, 2, "take", json!({"kind": "cut"}));
    assert_eq!(a.done.warning, None);

    m.set_signal(&"cam3".into(), Signal::Lost).unwrap();
    let a = send(
        &mut m,
        3,
        "program",
        json!({"source": "moderatori", "kind": "cut"}),
    );
    assert_eq!(a.done.warning, Some(Warning::NoSignal));
}

#[test]
fn a_dead_camera_put_into_moderatori_on_air_comes_with_a_warning() {
    let mut m = switcher();
    m.set_signal(&"cam6".into(), Signal::Lost).unwrap();
    let dead = json!({"camera": "cam6"});
    let a = send(&mut m, 1, "moderatori", dead.clone());
    assert_eq!(a.done.warning, None, "not on air yet");
    send(&mut m, 2, "moderatori", json!({"camera": "cam1"}));
    let on_air = json!({"source": "moderatori", "kind": "cut"});
    send(&mut m, 3, "program", on_air);
    let a = send(&mut m, 4, "moderatori", dead);
    assert_eq!(a.done.warning, Some(Warning::NoSignal));
}

#[test]
fn alerts_name_the_source_and_go_away() {
    let mut m = Switcher::new(setup()).unwrap();
    assert!(m.state().alerts.is_empty(), "nothing connected, no alert");
    m.set_signal(&"cam6".into(), Signal::Ok).unwrap();
    m.set_signal(&"cam6".into(), Signal::Lost).unwrap();
    assert_eq!(
        m.state().alerts,
        [Alert {
            code: AlertCode::SourceLost,
            source: Some("cam6".into()),
            text: "Cam 6 nemá obraz".into(),
            reason: None,
        }]
    );
    m.set_signal(&"cam6".into(), Signal::Late).unwrap();
    assert_eq!(m.state().alerts[0].text, "Cam 6 mešká");
    let change = m.set_signal(&"cam6".into(), Signal::Ok).unwrap().unwrap();
    assert!(m.state().alerts.is_empty());
    let mut parts: Vec<&String> = change.set.keys().collect();
    parts.sort();
    assert_eq!(parts, ["alerts", "sources"]);
}

#[test]
fn a_composition_has_the_signal_of_its_camera() {
    let mut m = switcher();
    let signal = |m: &Switcher| {
        let s = m.state().sources;
        s.iter()
            .find(|s| s.id.as_str() == "moderatori")
            .unwrap()
            .signal
    };
    assert_eq!(signal(&m), Signal::Ok);
    m.set_signal(&"cam3".into(), Signal::Lost).unwrap();
    assert_eq!(signal(&m), Signal::Lost);
    let e = m.set_signal(&"moderatori".into(), Signal::Ok).unwrap_err();
    assert_eq!(
        e.to_string(),
        "'moderatori' is not a source with a picture of its own"
    );
    assert!(m.set_signal(&"cam9".into(), Signal::Ok).is_err());
}

#[test]
fn changes_rebuild_the_state_and_are_numbered_without_a_gap() {
    let mut m = switcher();
    let mut client = serde_json::to_value(m.state()).unwrap();
    let mut rev = m.state().rev;
    let mut take_in = |change: Option<Change>| {
        if let Some(c) = change {
            rev += 1;
            assert_eq!(c.rev, rev);
            client["rev"] = json!(c.rev);
            for (key, value) in c.set {
                client[key] = value;
            }
        }
    };
    take_in(send(&mut m, 1, "take", json!({"kind": "fade"})).change);
    take_in(send(&mut m, 2, "cg", json!({"layer": "presenter", "on": true})).change);
    for frame in 3..40 {
        take_in(m.step(frame));
    }
    take_in(m.set_signal(&"cam1".into(), Signal::Lost).unwrap());
    take_in(send(&mut m, 41, "preview", json!({"source": "cam1"})).change);
    assert_eq!(client, serde_json::to_value(m.state()).unwrap());
}

#[test]
fn a_frame_number_from_the_past_does_not_turn_time_back() {
    let mut m = switcher();
    send(&mut m, 100, "take", json!({"kind": "fade"}));
    m.step(115);
    m.step(105);
    assert!(!m.state().transition.active);
    send(&mut m, 90, "take", json!({"kind": "fade"}));
    m.step(129);
    assert!(
        m.state().transition.active,
        "the fade counts from frame 115"
    );
}

#[test]
fn settings_change_names_and_lengths() {
    let mut m = switcher();
    let mut s = m.settings();
    assert_eq!(s.names.len(), 14);
    s.names.retain(|n| n.id.as_str() == "cam1");
    s.names[0].name = "Pravá".into();
    let mut longest = s.clone();
    longest.names[0].name = "x".repeat(64);
    m.set_settings(longest).unwrap();
    s.fade_ms = 1000;
    s.cg_fade_ms = 200;
    let a = m.set_settings(s).unwrap();
    assert_eq!(a.effects, [Effect::Store]);
    let fades = json!({"sourcesMs": 1000, "cgMs": 200});
    assert_eq!(a.change.unwrap().set["fades"], fades);
    let state = m.state();
    assert_eq!(state.sources[0].name, "Pravá");
    assert_eq!(state.sources[1].name, "Cam 2");
    assert_eq!(state.cg[&SourceId::from("presenter")].fade_ms, 200);
    send(&mut m, 0, "take", json!({"kind": "fade"}));
    m.step(29);
    assert!(m.state().transition.active);
}

#[test]
fn wrong_settings_are_refused() {
    let mut m = switcher();
    let good = m.settings();
    let mut unknown = good.clone();
    unknown.names[0].id = "cam9".into();
    let mut empty = good.clone();
    empty.names[0].name = " ".into();
    let mut long_name = good.clone();
    long_name.names[0].name = "x".repeat(65);
    let mut long = good.clone();
    long.cg_fade_ms = 10_001;
    let mut long_too = good.clone();
    long_too.fade_ms = 10_001;
    for s in [unknown, empty, long_name, long, long_too] {
        assert!(m.set_settings(s).is_err());
    }
    assert_eq!(m.settings(), good);
}

#[test]
fn layouts_start_as_agreed_with_the_owner() {
    let state = switcher().state();
    let cameras = state.previews.as_ref().unwrap().areas[0].fields.iter();
    let cameras = cameras.map(|f| f.source.as_ref().map(SourceId::as_str));
    let expected = ["cam1", "cam2", "cam3", "cam4", "cam5", "cam6", "cam7"].map(Some);
    assert_eq!(
        cameras.collect::<Vec<_>>(),
        [&expected[..], &[None]].concat()
    );
    let v = state.views;
    let grid = &v[&ViewId::Multiview].areas[2];
    let shown: Vec<Option<&str>> = grid
        .fields
        .iter()
        .map(|f| f.source.as_ref().map(SourceId::as_str))
        .collect();
    assert_eq!((grid.cols, grid.rows), (6, 3));
    assert_eq!(shown[5], Some("bible"));
    assert_eq!(shown[11], Some("presenter"));
    assert_eq!(shown[12], Some("sp-program"));
    // Chosen by the owner on 24.12.2026 (#44, A).
    assert_eq!(shown[13..], [Some("status"); 5]);
    let shading = &v[&ViewId::Shading].areas;
    let colors: Vec<FalseColor> = shading
        .iter()
        .map(|a| a.fields[0].false_color.clone())
        .collect();
    assert_eq!(colors[..2], [FalseColor::Off, FalseColor::RedVideo]);
    assert_eq!((shading[2].cols, shading[3].cols), (2, 3));
    assert_eq!(v[&ViewId::Crew].areas.len(), 4);
    let big = &v[&ViewId::ShadingBig];
    assert_eq!((big.width, big.height), (1920, 1080));
    let [area] = &big.areas[..] else {
        panic!("{big:?}");
    };
    assert_eq!(
        (area.x, area.y, area.width, area.height),
        (0, 0, 1920, 1080)
    );
    assert_eq!(area.fields, [Field::of("grading")]);
}

#[test]
fn a_layout_can_be_split_again() {
    let mut m = switcher();
    let mut l = m.state().views[&ViewId::Shading].clone();
    let a = &mut l.areas[2];
    (a.cols, a.rows) = (1, 1);
    a.fields = vec![Field {
        source: Some("cam4".into()),
        false_color: FalseColor::Arri,
    }];
    let applied = m.set_view(ViewId::Shading, l.clone()).unwrap();
    assert_eq!(applied.effects, [Effect::Store]);
    assert!(applied.change.unwrap().set.contains_key("views"));
    assert_eq!(m.state().views[&ViewId::Shading], l);
}

#[test]
fn a_wrong_layout_says_what_is_wrong() {
    let mut m = switcher();
    let good = m.state().views[&ViewId::Shading].clone();
    let mut check = |change: fn(&mut Layout), text: &str| {
        let mut l = good.clone();
        change(&mut l);
        let e = m.set_view(ViewId::Shading, l).unwrap_err().to_string();
        assert!(e.contains(text), "{e}");
    };
    check(|l| l.width = 0, "side of the picture");
    check(|l| l.height = 7681, "side of the picture");
    // NDI and every encoder take two pixels together.
    check(|l| l.width += 1, "a side of the picture is odd");
    check(|l| l.height += 1, "a side of the picture is odd");
    check(|l| l.areas[1].x = 1281, "area 1 is empty or reaches out");
    check(|l| l.areas[2].y = 721, "area 2 is empty or reaches out");
    check(|l| l.areas[0].width = 0, "area 0 is empty or reaches out");
    check(
        |l| l.areas[0].x = u32::MAX,
        "area 0 is empty or reaches out",
    );
    check(|l| l.areas[3].cols = 0, "area 3 is not split");
    check(|l| l.areas[3].rows = 9, "area 3 is not split");
    check(|l| drop(l.areas[2].fields.pop()), "3 fields, 2 x 2 needs 4");
    check(
        |l| l.areas = vec![l.areas[0].clone(); 257],
        "257 fields are more than 256",
    );
    check(
        |l| l.areas[0].fields[0].false_color = FalseColor::Unknown,
        "false colour",
    );
    check(
        |l| l.areas[0].fields[0].source = Some("cam9".into()),
        "no source 'cam9'",
    );
    assert_eq!(m.state().views[&ViewId::Shading], good);
}

#[test]
fn a_layout_may_have_256_fields() {
    let mut m = switcher();
    let mut l = m.state().views[&ViewId::Shading].clone();
    l.areas = vec![l.areas[0].clone(); 256];
    m.set_view(ViewId::Shading, l.clone()).unwrap();
    let e = m.set_view(ViewId::Unknown, l).unwrap_err();
    assert_eq!(Failed::from(e).error.code, ErrorCode::NotFound);
}

#[test]
fn a_vswitcher_does_not_start_with_an_unknown_source() {
    let wrong: [fn(&mut Setup); 9] = [
        |s| s.program = "cam9".into(),
        |s| s.preview = "cam9".into(),
        |s| s.moderatori = "bible".into(),
        |s| s.grading = "bible".into(),
        |s| s.moderatori_over = "cam1".into(),
        // CG has to come from somewhere.
        |s| s.sources.retain(|s| s.id.as_str() != "presenter"),
        |s| s.cg.push("cam1".into()),
        |s| s.cg.push("cg".into()),
        |s| s.scenes.push("cam9".into()),
    ];
    for change in wrong {
        let mut s = setup();
        change(&mut s);
        assert!(Switcher::new(s).is_err());
    }
}

/// Its camera and the layers over it in percent, from below.
pub(crate) fn look(look: &Look) -> (Option<&str>, Vec<(&str, u32)>) {
    let over = look.over.iter();
    let percent = |o: &Over| (o.level * 100).div_ceil(Over::FULL);
    (
        look.camera.as_ref().map(SourceId::as_str),
        over.map(|o| (o.source.as_str(), percent(o))).collect(),
    )
}

#[test]
fn the_program_is_made_of_cameras_and_what_lies_over_them() {
    let mut m = switcher();
    let camera = |id: &str| Look::camera(id.into());
    let page = |id: &str| Look {
        camera: None,
        over: vec![Over::full(id.into())],
    };
    let moderatori = |id: &str| Look {
        camera: Some(id.into()),
        over: vec![Over::full("moderatori-page".into())],
    };
    let still = |program| OnAir {
        program,
        fade: None,
    };
    assert_eq!(m.on_air(), still(camera("cam5")));
    send(&mut m, 10, "take", json!({ "kind": "cut" }));
    assert_eq!(m.on_air(), still(camera("cam2")));

    let to_moderatori = json!({ "source": "moderatori", "kind": "cut" });
    send(&mut m, 11, "program", to_moderatori);
    assert_eq!(m.on_air(), still(moderatori("cam3")));

    // 200 ms are 6 frames.
    let bible = json!({ "source": "bible", "kind": "fade", "durationMs": 200 });
    send(&mut m, 20, "program", bible);
    for passed in 0..6 {
        m.step(20 + passed);
        let fade = Some(Fading {
            from: moderatori("cam3"),
            passed,
            frames: 6,
        });
        let program = page("bible");
        assert_eq!(m.on_air(), OnAir { program, fade });
    }
    m.step(26);
    assert_eq!(m.on_air(), still(page("bible")));
    let ndi = json!({ "source": "sp-program", "kind": "cut" });
    send(&mut m, 27, "program", ndi);
    assert_eq!(m.on_air(), still(page("sp-program")));
}

#[test]
fn cg_lies_over_every_scene_that_has_it() {
    let mut m = switcher();
    let on = |layer: &str, ms: u32| json!({ "layer": layer, "on": true, "fadeMs": ms });
    send(&mut m, 1, "cg", on("presenter", 0));
    // 333 ms are 10 frames.
    send(&mut m, 10, "cg", on("sp-program", 333));
    let program = m.on_air().program;
    assert_eq!(look(&program), (Some("cam5"), vec![("presenter", 100)]));
    m.step(14);
    // Presenter is above.
    let both = vec![("sp-program", 40), ("presenter", 100)];
    assert_eq!(look(&m.on_air().program), (Some("cam5"), both));
    m.step(20);
    let both = vec![("sp-program", 100), ("presenter", 100)];

    // Each side of a fade has its own layers, so CG leaves together with the camera.
    let moderatori = json!({ "source": "moderatori", "kind": "fade" });
    send(&mut m, 30, "program", moderatori);
    let OnAir { program, fade } = m.on_air();
    let own = vec![("moderatori-page", 100)];
    assert_eq!(look(&program), (Some("cam3"), own));
    assert_eq!(look(&fade.unwrap().from), (Some("cam5"), both.clone()));

    // Over a page it lies as well.
    let bible = json!({ "source": "bible", "kind": "cut" });
    send(&mut m, 60, "program", bible);
    let over = [vec![("bible", 100)], both].concat();
    assert_eq!(look(&m.on_air().program), (None, over));
}

#[test]
fn a_source_looks_the_same_wherever_it_is_shown() {
    let mut m = switcher();
    let on = json!({ "layer": "presenter", "on": true, "fadeMs": 0 });
    send(&mut m, 1, "cg", on);
    let state = m.state();
    let of = |id: &str| Look::of(&id.into(), &state);
    // CG belongs to the program, not to its source.
    assert_eq!(look(&of("cam5").unwrap()), (Some("cam5"), vec![]));
    let own = vec![("moderatori-page", 100)];
    assert_eq!(look(&of("moderatori").unwrap()), (Some("cam3"), own));
    assert_eq!(look(&of("bible").unwrap()), (None, vec![("bible", 100)]));
    assert_eq!(of("cam9"), None);
    // It can be looked at also when it is off.
    let cg = vec![("sp-program", 100), ("presenter", 100)];
    assert_eq!(look(&Look::cg(&state)), (None, cg));

    let mut state = state.clone();
    state.scenes.clear();
    let alone = Look::of(&"cam1".into(), &state).unwrap();
    assert_eq!(alone, Look::camera("cam1".into()), "without a scene");
    state.sources[0].kind = SourceKind::Unknown;
    assert_eq!(Look::of(&"cam1".into(), &state), Some(Look::default()));
}

#[test]
fn an_ndi_source_can_lie_over_moderatori() {
    let mut m = switcher();
    let mut settings = m.settings();
    assert_eq!(settings.moderatori_over, Some("moderatori-page".into()));
    settings.moderatori_over = Some("sp-program".into());
    let a = m.set_settings(settings.clone()).unwrap();
    let moderatori = json!({"camera": "cam3", "over": "sp-program"});
    assert_eq!(a.change.unwrap().set["moderatori"], moderatori);
    let to = json!({ "source": "moderatori", "kind": "cut" });
    send(&mut m, 1, "program", to);
    let program = m.on_air().program;
    assert_eq!(look(&program), (Some("cam3"), vec![("sp-program", 100)]));

    // Who does not know about it changes nothing.
    let mut older = settings.clone();
    older.moderatori_over = None;
    m.set_settings(older).unwrap();
    assert_eq!(m.settings(), settings);

    for (id, why) in [
        ("cam1", "'cam1' is not a page or an NDI source"),
        ("moderatori", "'moderatori' is not a page or an NDI source"),
        ("cam9", "no source 'cam9'"),
    ] {
        let mut wrong = settings.clone();
        wrong.moderatori_over = Some(id.into());
        assert_eq!(m.set_settings(wrong).unwrap_err().to_string(), why);
    }
    assert_eq!(m.settings(), settings);
}

#[test]
fn pages_and_ndi_sources_have_addresses() {
    let mut m = switcher();
    let addresses = |m: &Switcher| -> Vec<(String, String)> {
        let list = m.settings().addresses.into_iter();
        list.map(|a| (a.id.0, a.address)).collect()
    };
    let ids: Vec<String> = addresses(&m).into_iter().map(|a| a.0).collect();
    let all = [
        "bible",
        "camera-info",
        "ableset",
        "presenter",
        "moderatori-page",
        "sp-program",
    ];
    assert_eq!(ids, all);
    assert_eq!(source(&m, "bible").address, None);

    let bible = "https://bible.example/stream?big=1#top";
    let given = [("bible", bible), ("sp-program", "SP-program")];
    let a = give(&mut m, &given).unwrap();
    assert_eq!(a.effects, [Effect::Store]);
    assert!(a.change.unwrap().set.contains_key("sources"));
    assert_eq!(source(&m, "bible").address.as_deref(), Some(bible));
    // A source left out keeps its address.
    give(&mut m, &[("ableset", "http://10.0.0.1:8080/")]).unwrap();
    assert_eq!(source(&m, "bible").address.as_deref(), Some(bible));
    let sp_program = source(&m, "sp-program").address;
    assert_eq!(sp_program.as_deref(), Some("SP-program"));

    let before = m.settings();
    for (id, address, why) in [
        ("bible", "ftp://bible.example/", "is not a web address"),
        ("bible", "file:///etc/passwd", "is not a web address"),
        ("bible", "bible.example", "is not a web address"),
        ("bible", "http://me@bible.example/", "has a password in it"),
        (
            "bible",
            "http://:secret@bible.example/",
            "has a password in it",
        ),
        ("bible", " http://bible.example/", "has a space"),
        ("sp-program", "SP\nprogram", "has a space or a control"),
        ("sp-program", &"x".repeat(1025), "is too long"),
    ] {
        let e = give(&mut m, &[(id, address)]).unwrap_err().to_string();
        let start = format!("the address of '{id}' {why}");
        assert!(e.starts_with(&start), "{address}: {e}");
    }
    let e = give(&mut m, &[("cam1", "http://a.example/")]).unwrap_err();
    assert_eq!(e.to_string(), "'cam1' is not a page or an NDI source");
    assert_eq!(m.settings(), before);
    give(&mut m, &[("sp-program", &"x".repeat(1024))]).unwrap();
}

#[test]
fn a_page_can_be_drawn_larger() {
    let mut m = switcher();
    let mut zoom = |id: &str, zoom| {
        let mut settings = m.settings();
        settings.addresses = vec![SourceAddress {
            id: id.into(),
            address: "http://ableset.example/".into(),
            zoom,
            transparent: None,
        }];
        let answer = m.set_settings(settings).map(|_| ());
        let set = m.settings().addresses.into_iter();
        let set: Vec<_> = set.map(|a| (a.id.0, a.zoom)).collect();
        assert_eq!(set[5], ("sp-program".into(), None));
        (answer, set[2].1, source(&m, "ableset").zoom)
    };
    // A client that does not know it changes nothing.
    assert_eq!(zoom("ableset", None), (Ok(()), Some(100), Some(100)));
    for percent in [25, 500, 360] {
        let set = Some(percent);
        assert_eq!(zoom("ableset", set), (Ok(()), set, set));
    }
    assert_eq!(zoom("ableset", None), (Ok(()), Some(360), Some(360)));
    for (id, percent, why) in [
        ("ableset", 24, "has a zoom that is not between 25 and 500"),
        ("ableset", 501, "has a zoom that is not between 25 and 500"),
        ("sp-program", 100, "has a zoom, but is no page"),
    ] {
        let (answer, set, shown) = zoom(id, Some(percent));
        assert_eq!(answer.unwrap_err().to_string(), format!("'{id}' {why}"));
        assert_eq!((set, shown), (Some(360), Some(360)));
    }
    assert_eq!(source(&m, "sp-program").zoom, None);
}

#[test]
fn an_ndi_source_can_cover_the_whole_camera() {
    let mut m = switcher();
    let mut set = |id: &str, transparent| {
        let mut settings = m.settings();
        settings.addresses = vec![SourceAddress {
            id: id.into(),
            address: "http://a.example/".into(),
            zoom: None,
            transparent,
        }];
        let answer = m.set_settings(settings).map(|_| ());
        let set = m.settings().addresses.into_iter();
        let set: Vec<_> = set.map(|a| (a.id.0, a.transparent)).collect();
        assert_eq!(set[2], ("ableset".into(), None), "it is a page");
        assert_eq!(set[5].0, "sp-program");
        (answer, set[5].1, source(&m, "sp-program").transparent)
    };
    let (seen, covered) = (Some(true), Some(false));
    // A client that does not know it changes nothing.
    assert_eq!(set("sp-program", None), (Ok(()), seen, seen));
    assert_eq!(set("sp-program", covered), (Ok(()), covered, covered));
    assert_eq!(set("sp-program", None), (Ok(()), covered, covered));
    for id in ["ableset", "presenter"] {
        let (answer, set, shown) = set(id, covered);
        let why = format!("'{id}' has a transparency, but is no NDI source");
        assert_eq!(answer.unwrap_err().to_string(), why);
        assert_eq!((set, shown), (covered, covered));
    }
    assert_eq!(set("sp-program", seen), (Ok(()), seen, seen));
    let others = ["ableset", "cam1", "moderatori"].map(|id| source(&m, id).transparent);
    assert_eq!(others, [None; 3]);
}

#[test]
fn a_camera_can_be_made_larger() {
    let mut m = switcher();
    let before = m.settings().cameras;
    assert_eq!(before.len(), 7);
    assert!(before.iter().all(|camera| camera.zoom == 100));
    let mut zoom = |cameras: &[(&str, u32)]| {
        let mut settings = m.settings();
        let one = |(id, zoom): &(&str, u32)| CameraSetting {
            id: (*id).into(),
            zoom: *zoom,
        };
        settings.cameras = cameras.iter().map(one).collect();
        let answer = m.set_settings(settings).map(|_| ());
        let set = m.settings().cameras.into_iter().map(|it| it.zoom);
        let set: Vec<_> = set.collect();
        let shown = m.state().sources.into_iter();
        let shown = shown.filter(|source| source.kind == SourceKind::Camera);
        let shown: Vec<_> = shown.filter_map(|source| source.zoom).collect();
        assert_eq!(set, shown);
        (answer.map_err(|e| e.to_string()), set)
    };
    let (answer, set) = zoom(&[("cam3", 105), ("cam7", 200)]);
    assert_eq!(
        (answer, set),
        (Ok(()), vec![100, 100, 105, 100, 100, 100, 200])
    );
    // The others keep what they have.
    let (answer, set) = zoom(&[("cam7", 100), ("cam1", 110)]);
    let there = vec![110, 100, 105, 100, 100, 100, 100];
    assert_eq!((answer, set), (Ok(()), there.clone()));
    let wrong = "has a zoom that is not between 100 and 200";
    for (id, percent, why) in [
        ("cam2", 99, wrong),
        ("cam2", 201, wrong),
        ("bible", 110, "is not a camera"),
    ] {
        let (answer, set) = zoom(&[("cam4", 150), (id, percent)]);
        assert_eq!(answer.unwrap_err(), format!("'{id}' {why}"));
        assert_eq!(set, there, "nothing of it is set");
    }
}

#[test]
fn a_page_with_an_address_is_missed_from_the_start() {
    let mut m = switcher();
    let bible = SourceId::from("bible");
    assert_eq!(m.state().alerts, []);
    // Something that is not used any more may still send.
    m.set_signal(&bible, Signal::Ok).unwrap();
    assert_eq!(source(&m, "bible").signal, Signal::Off);
    m.set_signal(&bible, Signal::Off).unwrap();

    give(&mut m, &[("bible", "http://bible.example/")]).unwrap();
    let missed = Alert {
        code: AlertCode::SourceLost,
        source: Some(bible.clone()),
        text: "Bible nemá obraz".into(),
        reason: None,
    };
    assert_eq!(m.state().alerts, [missed]);
    m.set_signal(&bible, Signal::Ok).unwrap();
    assert_eq!(m.state().alerts, []);
    assert_eq!(source(&m, "bible").signal, Signal::Ok);
    m.set_signal(&bible, Signal::Lost).unwrap();
    assert_eq!(m.state().alerts.len(), 1);
    give(&mut m, &[("bible", "")]).unwrap();
    assert_eq!(m.state().alerts, []);
    assert_eq!(source(&m, "bible").signal, Signal::Off);
}

#[test]
fn cg_without_a_picture_goes_on_with_a_warning() {
    let mut m = switcher();
    let cg = |on: bool| json!({ "layer": "presenter", "on": on });
    let a = send(&mut m, 1, "cg", cg(true));
    assert_eq!(a.done.warning, Some(Warning::NoSignal));
    let a = send(&mut m, 2, "cg", cg(false));
    assert_eq!(a.done.warning, None);
    give(&mut m, &[("presenter", "http://presenter.example/")]).unwrap();
    m.set_signal(&"presenter".into(), Signal::Ok).unwrap();
    let a = send(&mut m, 3, "cg", cg(true));
    assert_eq!(a.done.warning, None);
}

#[test]
fn a_card_that_fails_is_told_until_it_works() {
    let mut m = switcher();
    let change = m.set_card_failed(true).unwrap();
    assert_eq!(change.set["alerts"][0]["code"], "card_failed");
    assert_eq!(change.rev, m.rev());
    assert_eq!(m.state().rev, m.rev());
    assert_eq!(m.set_card_failed(true), None, "no news");
    m.set_card_failed(false).unwrap();
    assert_eq!(m.state().alerts, []);
}

#[test]
fn a_program_that_goes_nowhere_is_told_first() {
    let mut m = switcher();
    m.set_card_failed(true).unwrap();
    let change = m.set_program_unheard(true).unwrap();
    assert_eq!(change.set["alerts"][0]["code"], "program_unheard");
    assert_eq!(change.set["alerts"][1]["code"], "card_failed");
    assert_eq!(m.set_program_unheard(true), None, "no news");
    m.set_program_unheard(false).unwrap();
    assert_eq!(m.state().alerts.len(), 1);
}
