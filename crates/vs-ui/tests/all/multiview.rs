//! The multiview of the control screen.

use vs_api::*;
use vs_ui::control::Look;
use vs_ui::multiview::{Field, multiview, shows_on_air};

use crate::strih::state;

fn field_with<'a>(fields: &'a [Field], source: &str) -> Vec<&'a Field> {
    let has = |field: &&Field| {
        field
            .source
            .as_ref()
            .is_some_and(|id| id.as_str() == source)
    };
    fields.iter().filter(has).collect()
}

#[test]
fn every_field_stands_where_the_picture_has_it() {
    let state = state();
    let layout = &state.views[&ViewId::Multiview];
    let shown = multiview(&state).unwrap();
    assert_eq!((shown.width, shown.height), (layout.width, layout.height));
    let spots = vs_look::spots(layout);
    assert_eq!(shown.fields.len(), spots.len());
    for (field, spot) in shown.fields.iter().zip(&spots) {
        let [x, y, width, height] = field.place;
        let is_near = |percent: f64, whole: u32, there: u32| {
            (percent * f64::from(whole) / 100.0 - f64::from(there)).abs() < 0.01
        };
        assert!(is_near(x, layout.width, spot.x), "{field:?}");
        assert!(is_near(y, layout.height, spot.y), "{field:?}");
        assert!(is_near(width, layout.width, spot.width), "{field:?}");
        assert!(is_near(height, layout.height, spot.height), "{field:?}");
        // What is clicked is what is seen there.
        let middle = (spot.x + spot.width / 2, spot.y + spot.height / 2);
        let hit = vs_hand::field_at(layout, middle.0.into(), middle.1.into());
        assert_eq!(
            hit.map(|(number, _)| number),
            spot.source.as_ref().map(|_| field.number)
        );
    }
}

#[test]
fn a_field_says_what_is_in_it_and_whether_it_is_on_air() {
    let state = state();
    let fields = multiview(&state).unwrap().fields;
    let program = state.program.as_str();
    let preview = state.preview.as_str();
    for field in field_with(&fields, program) {
        assert_eq!(field.look, Look::Program, "{field:?}");
    }
    for field in field_with(&fields, preview) {
        assert_eq!(field.look, Look::Preview, "{field:?}");
    }
    let cam5 = field_with(&fields, "cam5");
    assert!(!cam5.is_empty());
    assert!(cam5.iter().all(|field| field.name == "Cam 5"), "{cam5:?}");
    assert!(cam5.iter().all(|field| field.look == Look::Plain));
}

/// The program, the preview and the state of vswitcher are no sources that could be chosen.
#[test]
fn only_what_can_be_chosen_is_a_button() {
    let state = state();
    let fields = multiview(&state).unwrap().fields;
    let chosen = fields.iter().filter_map(|field| field.source.as_ref());
    for id in chosen {
        assert!(vs_hand::picked(id, &state).is_some(), "{id}");
    }
    for never in ["program", "preview"] {
        assert_eq!(field_with(&fields, never), Vec::<&Field>::new());
    }
    assert!(fields.iter().any(|field| field.source.is_none()));
}

#[test]
fn a_vswitcher_without_a_multiview_has_none_on_the_page() {
    let mut state = state();
    assert!(shows_on_air(&state));
    state.views.remove(&ViewId::Multiview);
    assert_eq!(multiview(&state), None);
    assert!(!shows_on_air(&state));
}

#[test]
fn program_and_preview_are_said_beside_a_multiview_that_lacks_one_of_them() {
    for lacks in ["program", "preview"] {
        let mut state = state();
        let layout = state.views.get_mut(&ViewId::Multiview).unwrap();
        for area in &mut layout.areas {
            for field in &mut area.fields {
                if field.source.as_ref().is_some_and(|id| id.as_str() == lacks) {
                    field.source = None;
                }
            }
        }
        assert!(!shows_on_air(&state), "{lacks}");
    }
}
