use vs_api::*;
use vs_ui::layouts::*;

use crate::strih::{state, switcher};

fn names(area: &Area) -> Vec<&str> {
    let fields = area.fields.iter();
    fields
        .map(|it| it.source.as_ref().map_or("-", SourceId::as_str))
        .collect()
}

#[test]
fn a_field_stays_in_its_place_when_its_area_is_divided_again() {
    let shading = &state().views[&ViewId::Shading];
    let two_by_two = &shading.areas[2];
    assert_eq!(names(two_by_two), ["cam1", "cam2", "cam3", "program"]);
    let wider = divide(two_by_two, 3, 2);
    assert_eq!((wider.cols, wider.rows), (3, 2));
    assert_eq!(names(&wider), ["cam1", "cam2", "-", "cam3", "program", "-"]);
    assert_eq!(names(&divide(&wider, 1, 3)), ["cam1", "cam3", "-"]);
    assert_eq!(names(&divide(two_by_two, 1, 1)), ["cam1"]);
    let place = |area: &Area| (area.x, area.y, area.width, area.height);
    assert_eq!(place(&wider), place(two_by_two));
}

#[test]
fn the_picked_field_is_the_same_one_after_its_area_is_divided_again() {
    let layout = &state().views[&ViewId::Shading];
    let two_by_two = &layout.areas[2];
    for (cols, rows) in [(3, 2), (2, 3), (2, 2), (1, 2), (2, 1), (1, 1)] {
        let new = divide(two_by_two, cols, rows);
        for (field, name) in names(two_by_two).into_iter().enumerate() {
            let there = after_divide(two_by_two, field, cols, rows);
            assert_eq!(
                there.is_some(),
                names(&new).contains(&name),
                "{name}, {cols}x{rows}"
            );
            if let Some(there) = there {
                assert_eq!(names(&new)[there], name, "{cols}x{rows}");
            }
        }
    }
}

#[test]
fn vswitcher_takes_every_layout_that_can_be_made() {
    let mut switcher = switcher();
    let layout = switcher.state().views[&ViewId::Shading].clone();
    for (cols, rows) in [(1, 1), (MOST, MOST), (2, 3)] {
        let new = with_area(&layout, 2, divide(&layout.areas[2], cols, rows));
        switcher.set_view(ViewId::Shading, new.clone()).unwrap();
        assert_eq!(switcher.state().views[&ViewId::Shading], new);
    }
    let too_many = with_area(&layout, 2, divide(&layout.areas[2], MOST + 1, 1));
    assert!(switcher.set_view(ViewId::Shading, too_many).is_err());
}

#[test]
fn only_the_field_that_was_picked_changes() {
    let layout = &state().views[&ViewId::Shading];
    let bible = Field {
        source: Some("bible".into()),
        false_color: FalseColor::Arri,
    };
    let new = with_field(layout, 2, 1, bible.clone());
    assert_eq!(new.areas[2].fields[1], bible);
    let back = with_field(&new, 2, 1, layout.areas[2].fields[1].clone());
    assert_eq!(&back, layout);
    // It may be gone, when somebody else has divided the area.
    assert_eq!(&with_field(layout, 2, 99, bible.clone()), layout);
    assert_eq!(&with_field(layout, 99, 0, bible), layout);
    assert_eq!(&with_area(layout, 99, layout.areas[0].clone()), layout);
}

#[test]
fn an_area_is_drawn_where_it_is_in_the_picture() {
    let multiview = &state().views[&ViewId::Multiview];
    assert_eq!(
        place(multiview, &multiview.areas[1]),
        [50.0, 0.0, 50.0, 50.0]
    );
    assert_eq!(
        place(multiview, &multiview.areas[2]),
        [0.0, 50.0, 100.0, 50.0]
    );
}

#[test]
fn a_field_shows_a_source_or_what_vswitcher_makes_and_an_output_also_a_view() {
    let state = state();
    let pictures = pictures(&state);
    let own: Vec<_> = pictures.iter().take(4).map(|it| it.1.as_str()).collect();
    assert_eq!(own, ["Náhľad", "Program", "Grading", "CG"]);
    assert_eq!(pictures.len(), 4 + state.sources.len());
    assert_eq!(pictures[4], ("cam1".into(), "Cam 1".into()));
    let outputs = outputs(&state);
    assert_eq!(outputs[..pictures.len()], pictures);
    let views: Vec<_> = outputs[pictures.len()..]
        .iter()
        .map(|it| it.1.as_str())
        .collect();
    let expected = ["Multiview", "Obraz pre kameramanov", "Obraz pre shading"];
    assert_eq!(views, expected);
}
