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

#[test]
fn the_operator_sees_what_was_asked_for() {
    let mut views = state().views;
    let mut expected = views.clone();
    let mut ask = |command: Command| change(&mut views, &command);
    let divide = |view, area, cols| {
        Command::Divide(DivideArgs {
            view,
            area,
            cols,
            rows: 2,
        })
    };
    let show = |view, field, source: Option<&str>| {
        Command::Field(FieldArgs {
            view,
            area: 2,
            field,
            source: source.map(SourceId::from),
        })
    };
    let color = |field, false_color| {
        Command::FalseColor(FalseColorArgs {
            view: ViewId::Shading,
            area: 2,
            field,
            false_color,
        })
    };
    let arri = FalseColorWish::Set(FalseColor::Arri);
    ask(divide(ViewId::Shading, 2, 3));
    // After the division it is the one that was the third.
    ask(show(ViewId::Shading, 3, Some("cam6")));
    ask(color(3, arri));
    ask(show(ViewId::Shading, 0, None));
    ask(divide(ViewId::Crew, 0, 5));
    // Those that are not there, one that only vswitcher can count, and one of something else.
    ask(divide(ViewId::Shading, 99, 1));
    ask(show(ViewId::Shading, 99, Some("cam7")));
    ask(color(99, arri));
    ask(color(1, FalseColorWish::NEXT));
    ask(Command::Preview(PreviewArgs {
        source: "cam7".into(),
    }));
    let shading = &mut expected.get_mut(&ViewId::Shading).unwrap().areas[2];
    shading.divide(3, 2);
    shading.fields[0].source = None;
    shading.fields[3].source = Some("cam6".into());
    shading.fields[3].false_color = FalseColor::Arri;
    let crew = expected.get_mut(&ViewId::Crew).unwrap();
    crew.areas[0].divide(5, 2);
    assert_eq!(views, expected);
}
