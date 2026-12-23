//! The commands that change one thing of a view.

use serde_json::json;
use vs_api::*;
use vs_core::{CommandError, Effect, Switcher};

use crate::switcher::{send, switcher, try_send};

/// What the fields of the area of 2 x 2 in the shading view show.
fn names(m: &Switcher) -> Vec<String> {
    let state = m.state();
    let fields = state.views[&ViewId::Shading].areas[2].fields.iter();
    let name = |field: &Field| {
        field
            .source
            .as_ref()
            .map_or("-".into(), ToString::to_string)
    };
    fields.map(name).collect()
}

fn divide(area: usize, cols: u32, rows: u32) -> serde_json::Value {
    json!({ "view": "shading", "area": area, "cols": cols, "rows": rows })
}

#[test]
fn one_field_shows_something_else_and_it_is_stored() {
    let mut m = switcher();
    let mut expected = m.state().views;
    let arri = json!({ "view": "shading", "area": 2, "field": 1, "falseColor": "arri" });
    send(&mut m, 1, "false-color", arri);
    let field = json!({ "view": "shading", "area": 2, "field": 1, "source": "bible" });
    let applied = send(&mut m, 2, "field", field);
    assert_eq!(applied.effects, [Effect::Store]);
    let fields = &mut expected.get_mut(&ViewId::Shading).unwrap().areas[2].fields;
    fields[1] = Field {
        source: Some("bible".into()),
        // It belongs to the field.
        false_color: FalseColor::Arri,
    };
    assert_eq!(m.state().views, expected, "nothing else changed");
    let empty = json!({ "view": "shading", "area": 2, "field": 1, "source": null });
    send(&mut m, 3, "field", empty);
    assert_eq!(names(&m), ["cam1", "-", "cam3", "program"]);
}

#[test]
fn a_field_stays_in_its_place_when_its_area_is_divided_again() {
    let mut m = switcher();
    let before = m.state().views[&ViewId::Shading].clone();
    assert_eq!(names(&m), ["cam1", "cam2", "cam3", "program"]);
    let applied = send(&mut m, 1, "divide", divide(2, 3, 2));
    assert_eq!(applied.effects, [Effect::Store]);
    assert_eq!(names(&m), ["cam1", "cam2", "-", "cam3", "program", "-"]);
    let area = m.state().views[&ViewId::Shading].areas[2].clone();
    let expected = Area {
        cols: 3,
        rows: 2,
        fields: area.fields.clone(),
        ..before.areas[2].clone()
    };
    assert_eq!(area, expected);
    send(&mut m, 2, "divide", divide(2, 1, 3));
    assert_eq!(names(&m), ["cam1", "cam3", "-"]);
    send(&mut m, 3, "divide", divide(2, 8, 8));
    assert_eq!(names(&m).len(), 64);
}

#[test]
fn what_is_not_in_a_view_cannot_be_changed() {
    let mut m = switcher();
    let rev = m.rev();
    let field = |view: &str, area: usize, field: usize| {
        let args = json!({ "view": view, "area": area, "field": field, "source": "cam1" });
        ("field", args)
    };
    for (name, args) in [
        field("shading", 4, 0),
        field("shading", 2, 4),
        field("of-tomorrow", 0, 0),
        ("divide", divide(4, 1, 1)),
    ] {
        let refused = try_send(&mut m, 1, name, args);
        assert!(matches!(refused, Err(CommandError::NotFound(_))));
    }
    for (cols, rows) in [(0, 1), (1, 0), (9, 1), (1, 9), (u32::MAX, u32::MAX)] {
        let refused = try_send(&mut m, 1, "divide", divide(2, cols, rows)).unwrap_err();
        assert_eq!(refused.to_string(), "area 2 is not split into 1 to 8");
    }
    let nobody = json!({ "view": "shading", "area": 2, "field": 0, "source": "cam9" });
    let refused = try_send(&mut m, 1, "field", nobody).unwrap_err();
    assert_eq!(refused, CommandError::UnknownSource("cam9".into()));
    assert_eq!(m.rev(), rev);
}

#[test]
fn the_settings_are_changed_also_by_a_command() {
    let mut m = switcher();
    let mut wanted = m.settings();
    wanted.names[0].name = "Pódium".into();
    let applied = send(&mut m, 1, "settings", json!(wanted));
    assert_eq!(applied.effects, [Effect::Store]);
    assert_eq!(m.settings(), wanted);
}
