use vs_api::*;
use vs_core::Switcher;
use vs_ui::layouts::*;

use crate::strih::{state, switcher};

#[test]
fn the_picked_field_is_the_same_one_after_its_area_is_divided_again() {
    let mut switcher = switcher();
    // Of 2 x 2: cam1 and cam2 over cam3 and the program.
    let picked = [0, 1, 2, 3].map(|field| Picked::new(2, field, 2));
    let shown = |switcher: &Switcher| {
        let layout = switcher.state().views[&ViewId::Shading].clone();
        picked.map(|picked| {
            let (area, field) = picked.find(&layout)?;
            Some(area.fields[field].source.clone()?.to_string())
        })
    };
    let all = ["cam1", "cam2", "cam3", "program"].map(|name| Some(name.to_string()));
    assert_eq!(shown(&switcher), all);
    for (cols, rows, there) in [
        (3, 2, [true, true, true, true]),
        (2, 3, [true, true, true, true]),
        (2, 1, [true, true, false, false]),
        (1, 1, [true, false, false, false]),
    ] {
        let divide = Command::Divide(DivideArgs {
            view: ViewId::Shading,
            area: 2,
            cols,
            rows,
        });
        switcher.apply(divide, 1).unwrap();
        for (n, shown) in shown(&switcher).into_iter().enumerate() {
            let expected = all[n].clone().filter(|_| there[n]);
            assert_eq!(shown, expected, "{cols}x{rows}");
        }
    }
    let layout = &state().views[&ViewId::Shading];
    assert_eq!(Picked::new(9, 0, 1).find(layout), None);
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
