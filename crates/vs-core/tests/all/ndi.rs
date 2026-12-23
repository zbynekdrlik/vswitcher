//! The pictures that go out over NDI. They are the work of the recorder's program, so its report is about them, too.

use serde_json::{Value, json};
use vs_api::*;
use vs_core::*;

use crate::switcher::{send, switcher, try_send};

/// What the program for the media says of its outputs.
fn report(ndi: Value) -> Value {
    json!({
        "wanted": [], "recordings": [], "disk": {"freeGb": 100, "minutesLeft": 700}, "sound": "ok", "ndi": ndi
    })
}

fn alerts(m: &Switcher) -> Vec<String> {
    let alerts = m.state().alerts.into_iter();
    let ndi = alerts.filter(|alert| alert.code == AlertCode::NdiLost);
    ndi.map(|alert| alert.text).collect()
}

/// Whether it is on, how it is with it and who takes it.
fn program(m: &Switcher) -> (bool, Signal, u32) {
    let output = &m.state().ndi["program"];
    (output.on, output.signal, output.receivers)
}

#[test]
fn an_output_is_turned_on_and_off() {
    let mut m = switcher();
    assert_eq!(program(&m), (false, Signal::Off, 0));
    let on = json!({"output": "program", "on": true});
    let applied = send(&mut m, 1, "ndi", on);
    assert_eq!(applied.effects, [Effect::Store]);
    let set = &applied.change.unwrap().set["ndi"];
    let shown =
        json!({"name": "2ME PGM", "show": "program", "on": true, "signal": "off", "receivers": 0});
    assert_eq!(set["program"], shown);
    send(
        &mut m,
        2,
        "ndi",
        json!({"output": "program", "on": "toggle"}),
    );
    assert_eq!(program(&m), (false, Signal::Off, 0));
    let unknown = json!({"output": "clock", "on": true});
    let refused = Failed::from(try_send(&mut m, 3, "ndi", unknown).unwrap_err());
    assert_eq!(refused.error.code, ErrorCode::NotFound);
}

#[test]
fn how_it_goes_with_an_output_is_told() {
    let mut m = switcher();
    let told = |signal: &str, receivers: u32| {
        let one = json!({"signal": signal, "receivers": receivers});
        report(json!({"program": one, "crew": one}))
    };
    send(&mut m, 1, "recorder", told("ok", 2));
    assert_eq!(program(&m), (false, Signal::Off, 0), "it is not on");
    send(&mut m, 2, "ndi", json!({"output": "program", "on": true}));
    assert_eq!(program(&m), (true, Signal::Ok, 2));
    assert_eq!(alerts(&m), [""; 0]);
    send(&mut m, 3, "recorder", told("lost", 1));
    assert_eq!(program(&m), (true, Signal::Lost, 1));
    assert_eq!(alerts(&m), ["NDI výstup 2ME PGM nejde"]);
    // One that was turned on a moment ago is not in the report yet.
    send(&mut m, 4, "recorder", report(json!({})));
    assert_eq!(program(&m), (true, Signal::Off, 0));
    assert_eq!(alerts(&m), [""; 0]);
}

#[test]
fn without_the_program_for_them_no_output_goes() {
    let mut m = switcher();
    // Nothing was heard of it since the start.
    assert_eq!(m.step(89), None);
    m.step(90);
    assert_eq!(alerts(&m), [""; 0], "nothing is on");
    send(&mut m, 91, "ndi", json!({"output": "program", "on": true}));
    let silent = ["NDI výstupy nejdú, ich program nebeží"];
    assert_eq!(alerts(&m), silent);
    let ok = json!({"program": {"signal": "ok", "receivers": 1}});
    send(&mut m, 100, "recorder", report(ok));
    assert_eq!(alerts(&m), [""; 0]);
    assert_eq!(m.step(189), None);
    assert!(m.step(190).is_some());
    assert_eq!(program(&m), (true, Signal::Off, 0));
    assert_eq!(alerts(&m), silent);
}

fn output(id: &str, name: &str, show: &str) -> NdiSetting {
    NdiSetting {
        id: id.into(),
        name: name.into(),
        show: show.into(),
        on: true,
    }
}

#[test]
fn the_list_of_outputs_is_set_as_a_whole() {
    let mut m = switcher();
    let mut settings = m.settings();
    let before = settings.ndi.clone().unwrap();
    settings.ndi = None;
    m.set_settings(settings.clone()).unwrap();
    assert_eq!(m.settings().ndi.unwrap(), before, "left out, they stay");

    let shows = [
        "program",
        "preview",
        "grading",
        "cg",
        "multiview",
        "crew",
        "shading",
        "cam1",
        "moderatori",
    ];
    // In the order of their ids, as they come back.
    let named = shows.iter().enumerate();
    let all: Vec<_> = named
        .map(|(n, show)| output(&format!("out-{n}"), &format!("Číslo {n}"), show))
        .collect();
    settings.ndi = Some(all.clone());
    let applied = m.set_settings(settings.clone()).unwrap();
    assert_eq!(applied.effects, [Effect::Store]);
    assert_eq!(m.settings().ndi.unwrap(), all);
    let ids: Vec<_> = m.state().ndi.into_keys().collect();
    assert_eq!(ids.len(), shows.len(), "the ones before are gone: {ids:?}");

    // They come back after a stop, and one list that cannot be used is left out as a whole.
    let mut stored = m.stored();
    let mut again = switcher();
    assert_eq!(again.restore(stored.clone()), []);
    assert_eq!(again.settings().ndi.unwrap(), all);
    stored.settings.ndi = Some(vec![output("a", "A", "cam9")]);
    let mut again = switcher();
    assert_eq!(again.restore(stored).len(), 1);
    assert_eq!(again.settings().ndi.unwrap(), before);
}

#[test]
fn a_list_that_cannot_be_is_refused() {
    let mut m = switcher();
    let before = m.settings();
    let long = "x".repeat(65);
    let many = |count: usize| {
        let one = |n| output(&format!("o{n}"), &format!("O{n}"), "program");
        (0..count).map(one).collect::<Vec<_>>()
    };
    let one = |id: &str, name: &str| vec![output(id, name, "program")];
    let bad = [
        one("", "A"),
        one("A", "A"),
        one("a b", "A"),
        one("č", "A"),
        one(&long, "A"),
        one("a", ""),
        one("a", &long),
        one("a", "A\n"),
        [one("a", "A"), one("a", "B")].concat(),
        [one("a", "A"), one("b", "A")].concat(),
        many(33),
    ];
    for ndi in bad {
        let text = format!("{ndi:?}");
        let settings = Settings {
            ndi: Some(ndi),
            ..before.clone()
        };
        let refused = Failed::from(m.set_settings(settings).unwrap_err());
        assert_eq!(refused.error.code, ErrorCode::BadRequest, "{text}");
    }
    let nobody = Settings {
        ndi: Some(vec![output("a", "A", "cam9")]),
        ..before.clone()
    };
    let refused = Failed::from(m.set_settings(nobody).unwrap_err());
    assert_eq!(refused.error.code, ErrorCode::UnknownSource);
    assert_eq!(m.settings(), before);
    let longest = "x".repeat(64);
    for ndi in [many(32), one("a-1", &longest), one(&longest, "A"), vec![]] {
        let settings = Settings {
            ndi: Some(ndi),
            ..before.clone()
        };
        m.set_settings(settings).unwrap();
    }
}
