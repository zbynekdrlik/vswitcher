//! The commands that change one thing of a view.

use serde_json::json;
use vs_api::*;
use vs_core::{CommandError, Effect, PutAside, Switcher};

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

/// It is no picture, so it can go neither on air nor out.
#[test]
fn a_field_can_show_the_status_and_nothing_else_can() {
    let mut m = switcher();
    let field = json!({ "view": "shading", "area": 2, "field": 1, "source": "status" });
    send(&mut m, 1, "field", field);
    assert_eq!(names(&m), ["cam1", "status", "cam3", "program"]);
    let to_program = json!({ "source": "status", "kind": "cut" });
    for (name, args) in [
        ("preview", json!({ "source": "status" })),
        ("program", to_program),
    ] {
        let refused = try_send(&mut m, 2, name, args).unwrap_err();
        assert!(matches!(refused, CommandError::UnknownSource(_)), "{name}");
    }
    let mut settings = m.settings();
    settings.ndi.as_mut().unwrap()[0].show = "status".into();
    assert!(m.set_settings(settings).is_err());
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
fn a_smaller_grid_keeps_what_the_larger_one_had() {
    const CHOSEN: [&str; 9] = [
        "cam1", "cam2", "cam3", "cam4", "cam5", "cam6", "cam7", "bible", "program",
    ];
    let field = |area: usize, field: usize, source: &str| json!({ "view": "shading", "area": area, "field": field, "source": source });
    let mut m = switcher();
    send(&mut m, 1, "divide", divide(2, 3, 3));
    for (n, source) in CHOSEN.into_iter().enumerate() {
        send(&mut m, 1, "field", field(2, n, source));
    }
    let arri = json!({ "view": "shading", "area": 2, "field": 8, "falseColor": "arri" });
    send(&mut m, 1, "false-color", arri);
    let whole = m.state().views;

    send(&mut m, 2, "divide", divide(2, 2, 2));
    assert_eq!(names(&m), ["cam1", "cam2", "cam4", "cam5"]);
    send(&mut m, 3, "divide", divide(2, 3, 3));
    assert_eq!(m.state().views, whole);
    // Through a single field, another shape and a restart.
    send(&mut m, 4, "divide", divide(2, 1, 1));
    send(&mut m, 4, "divide", divide(2, 2, 1));
    let mut again = switcher();
    assert_eq!(again.restore(m.stored()), []);
    send(&mut again, 1, "divide", divide(2, 3, 3));
    assert_eq!(again.state().views, whole);

    // What was chosen in the smaller one counts, also that a field is empty.
    send(&mut m, 5, "divide", divide(2, 2, 2));
    send(&mut m, 5, "field", field(2, 0, "moderatori"));
    let empty = json!({ "view": "shading", "area": 2, "field": 3, "source": null });
    send(&mut m, 5, "field", empty);
    send(&mut m, 5, "divide", divide(2, 3, 3));
    let mut expected = CHOSEN.map(str::to_owned);
    expected[0] = "moderatori".into();
    expected[4] = "-".into();
    assert_eq!(names(&m), expected);
}

#[test]
fn a_grid_that_is_refused_takes_nothing_from_what_was_kept() {
    let mut m = switcher();
    let mut layout = m.state().views[&ViewId::Shading].clone();
    layout.areas.push(layout.areas[3].clone());
    m.set_view(ViewId::Shading, layout).unwrap();
    send(&mut m, 1, "divide", divide(2, 8, 8));
    let bible = json!({ "view": "shading", "area": 2, "field": 63, "source": "bible" });
    send(&mut m, 1, "field", bible);
    send(&mut m, 1, "divide", divide(2, 2, 2));
    for area in [0, 1, 3] {
        send(&mut m, 1, "divide", divide(area, 8, 8));
    }
    let refused = try_send(&mut m, 2, "divide", divide(2, 8, 8)).unwrap_err();
    assert!(refused.to_string().contains("more than 256"), "{refused}");
    send(&mut m, 2, "divide", divide(3, 1, 1));
    send(&mut m, 2, "divide", divide(2, 8, 8));
    assert_eq!(names(&m)[63], "bible");
}

/// Somebody can have written into the file, and a source of an older version can be gone.
#[test]
fn what_no_grid_could_show_is_not_read() {
    let mut m = switcher();
    assert_eq!(m.state().views[&ViewId::Shading].areas[2].cols, 2);
    let one = |area, row, col, source: &str| PutAside {
        view: ViewId::Shading,
        area,
        row,
        col,
        field: Field::of(source),
    };
    let good = [
        one(2, 2, 0, "cam1"),
        one(2, 0, 2, "status"),
        one(2, 7, 7, "program"),
    ];
    let bad = [
        one(2, 1, 1, "cam1"),
        one(2, 8, 0, "cam1"),
        one(2, 0, 8, "cam1"),
        one(2, 2, 2, "cam9"),
        one(4, 2, 2, "cam1"),
    ];
    let mut stored = m.stored();
    stored.aside = [&good[..], &bad[..]].concat();
    assert_eq!(m.restore(stored), []);
    assert_eq!(m.stored().aside, good);
}

#[test]
fn a_smaller_grid_keeps_nothing_for_another_area_or_a_new_layout() {
    let mut m = switcher();
    let grid = |m: &Switcher, area: usize| m.state().views[&ViewId::Shading].areas[area].clone();
    let large = grid(&m, 3);
    send(&mut m, 1, "divide", divide(3, 1, 1));
    send(&mut m, 1, "divide", divide(2, 3, 3));
    assert_eq!(names(&m)[8], "-", "that was in the other one");
    // Whoever sends a whole layout says what is in it.
    let layout = m.state().views[&ViewId::Shading].clone();
    m.set_view(ViewId::Shading, layout).unwrap();
    send(&mut m, 2, "divide", divide(3, 3, 3));
    let now = grid(&m, 3);
    assert_eq!(now.fields[0], large.fields[0]);
    assert_eq!(now.fields[1..], vec![Field::default(); 8]);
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
