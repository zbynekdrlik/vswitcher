//! False colour in the fields of the views.

use serde_json::json;
use vs_api::*;
use vs_core::{CommandError, Effect, Switcher};

use crate::switcher::{send, switcher, try_send};

/// The type of a field of the shading view.
fn colour(m: &Switcher, area: usize, field: usize) -> FalseColor {
    m.state().views[&ViewId::Shading].areas[area].fields[field]
        .false_color
        .clone()
}

fn args(area: usize, field: usize, wish: &str) -> serde_json::Value {
    json!({ "view": "shading", "area": area, "field": field, "falseColor": wish })
}

#[test]
fn one_field_changes_its_false_colour_and_it_is_stored() {
    let mut m = switcher();
    let before = m.state().views;
    let applied = send(&mut m, 1, "false-color", args(3, 7, "arri"));
    assert_eq!(applied.effects, [Effect::Store]);
    assert_eq!(colour(&m, 3, 7), FalseColor::Arri);
    send(&mut m, 2, "false-color", args(3, 7, "off"));
    assert_eq!(m.state().views, before, "nothing else changed");

    let seen = [(); 4].map(|()| {
        send(&mut m, 3, "false-color", args(1, 0, "next"));
        colour(&m, 1, 0)
    });
    use FalseColor::*;
    assert_eq!(seen, [Arri, Spectrum, Off, RedVideo]);
}

#[test]
fn a_field_that_is_not_there_has_no_false_colour() {
    let mut m = switcher();
    let rev = m.rev();
    for (area, field) in [(4, 0), (0, 1), (3, 9)] {
        let refused = try_send(&mut m, 1, "false-color", args(area, field, "arri"));
        assert!(matches!(refused, Err(CommandError::NotFound(_))));
    }
    let refused = try_send(&mut m, 1, "false-color", args(1, 0, "of-tomorrow"));
    assert!(matches!(refused, Err(CommandError::BadValue(_))));
    let nowhere = json!({ "view": "of-tomorrow", "area": 0, "field": 0, "falseColor": "off" });
    let refused = try_send(&mut m, 1, "false-color", nowhere);
    assert!(matches!(refused, Err(CommandError::NotFound(_))));
    assert_eq!(m.rev(), rev);
}

#[test]
fn the_state_says_how_the_program_goes() {
    let mut m = switcher();
    let health = |missed| Health {
        missed,
        ..Health::default()
    };
    assert_eq!(m.state().health, health(0));
    assert_eq!(m.set_health(health(0)), None, "no news");
    let change = m.set_health(health(3)).unwrap();
    assert_eq!(change.set["health"], json!({ "missed": 3 }));
    assert_eq!(m.state().health.missed, 3);
}
