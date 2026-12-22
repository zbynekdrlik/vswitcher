//! The JSON the clients see. Changing one of these breaks them.

use serde_json::{from_value, json, to_value};
use vs_api::*;

#[test]
fn a_switch_is_on_off_or_toggle() {
    let resolved = |v: serde_json::Value| {
        let s: Switch = from_value(v).unwrap();
        (s.resolve(false), s.resolve(true))
    };
    assert_eq!(resolved(json!(true)), (true, true));
    assert_eq!(resolved(json!(false)), (false, false));
    assert_eq!(resolved(json!("toggle")), (true, false));
    assert!(from_value::<Switch>(json!("maybe")).is_err());
    assert!(from_value::<Switch>(json!(1)).is_err());
}

#[test]
fn a_command_has_a_name_and_args() {
    let cases = [
        json!({"name": "preview", "args": {"source": "cam1"}}),
        json!({"name": "take", "args": {"kind": "fade", "durationMs": 500}}),
        json!({"name": "program", "args": {"source": "cam1", "kind": "cut"}}),
        json!({"name": "cg", "args": {"layer": "sp-program", "on": "toggle", "fadeMs": 0}}),
        json!({"name": "moderatori", "args": {"camera": "cam1"}}),
        json!({"name": "grading", "args": {"source": "program"}}),
        json!({"name": "crew", "args": {"cam4": true}}),
        json!({"name": "recording", "args": {"active": false}}),
        json!({"name": "reload", "args": {"source": "bible"}}),
    ];
    for case in cases {
        let command: Command = from_value(case.clone()).unwrap();
        assert_eq!(to_value(command).unwrap(), case);
    }
}

#[test]
fn a_command_may_carry_what_v1_does_not_know_yet() {
    let newer = json!({"type": "command", "id": "1", "name": "take",
        "args": {"kind": "cut", "sound": "follow"}, "sentAt": 5});
    let read: ClientMessage = from_value(newer).unwrap();
    let ClientMessage::Command { id, command } = read else {
        panic!("{read:?}");
    };
    assert_eq!(id, "1");
    assert_eq!(
        command,
        Command::Take(TakeArgs {
            kind: TransitionKind::Cut,
            duration_ms: None
        })
    );
}

#[test]
fn a_failure_says_why() {
    let failed = Failed::new(ErrorCode::UnknownSource, "no source 'cam9'");
    assert_eq!(
        to_value(Outcome::Failed(failed)).unwrap(),
        json!({"ok": false, "error": {"code": "unknown_source", "message": "no source 'cam9'"}})
    );
}

#[test]
fn an_id_is_plain_text() {
    let id = SourceId::new("cam1");
    assert_eq!((id.as_str(), id.to_string()), ("cam1", "cam1".into()));
    assert_eq!(to_value(&id).unwrap(), json!("cam1"));
    assert_eq!(id, SourceId::from("cam1"));
}

#[test]
fn a_field_without_a_word_about_colour_shows_the_picture_as_it_is() {
    let field: Field = from_value(json!({"source": "cam1"})).unwrap();
    assert_eq!(field, Field::of("cam1"));
    assert_eq!(field.false_color, FalseColor::Off);
    let empty: Field = from_value(json!({})).unwrap();
    assert_eq!(empty, Field::default());
}

#[test]
fn the_layers_of_cg_are_two() {
    assert_eq!(
        to_value(CgLayer::ALL).unwrap(),
        json!(["presenter", "sp-program"])
    );
}
