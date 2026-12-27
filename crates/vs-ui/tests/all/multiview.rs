//! The multiview of the control screen.

use vs_api::*;
use vs_ui::control::Look;
use vs_ui::multiview::{Field, comes, delay_ms, is_live, multiview, shows_on_air, without_picture};
use wstack_view::page::{Shown, Stream};
use wstack_view::rules::{Numbers, Why};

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

/// For who does not see the picture. The field with the state has no name in the picture either.
#[test]
fn the_field_with_the_state_has_a_name_and_an_empty_one_has_none() {
    let mut state = state();
    let layout = state.views.get_mut(&ViewId::Multiview).unwrap();
    let field = |source: Option<&str>| vs_api::Field {
        source: source.map(SourceId::new),
        ..vs_api::Field::default()
    };
    layout.areas = vec![Area {
        cols: 2,
        rows: 1,
        fields: vec![field(Some(SourceId::STATUS)), field(None)],
        ..layout.areas[0].clone()
    }];
    let fields = multiview(&state).unwrap().fields;
    let names: Vec<_> = fields.iter().map(|field| field.name.as_str()).collect();
    assert_eq!(names, ["Stav", ""]);
}

/// The program, the preview and the state of vswitcher are no sources that could be chosen.
#[test]
fn only_what_can_be_chosen_is_a_button() {
    let state = state();
    let fields = multiview(&state).unwrap().fields;
    let spots = vs_look::spots(&state.views[&ViewId::Multiview]);
    for (field, spot) in fields.iter().zip(spots) {
        let own = spot.source;
        let own = own.filter(|id| vs_hand::picked(id, &state).is_some());
        assert_eq!(field.source, own, "a click is about what is seen there");
    }
    let chosen = fields.iter().filter_map(|field| field.source.as_ref());
    for id in chosen {
        assert!(vs_hand::picked(id, &state).is_some(), "{id}");
    }
    for never in ["program", "preview"] {
        assert_eq!(field_with(&fields, never), Vec::<&Field>::new());
    }
    assert!(fields.iter().any(|field| field.source.is_none()));
}

/// It lies over the program, and the program is no source that could be chosen.
#[test]
fn the_small_stream_over_the_program_says_whether_it_is_live_and_is_no_button() {
    let mut state = state();
    let before = multiview(&state).unwrap().fields;
    let small = |x: u32, y: u32| Area {
        x,
        y,
        width: 384,
        height: 216,
        cols: 1,
        rows: 1,
        fields: vec![vs_api::Field::of("sp-program")],
    };
    let layout = state.views.get_mut(&ViewId::Multiview).unwrap();
    // The second one begins over camera 1, and its middle is over camera 2, which gets the click, as in the window.
    layout.areas.extend([small(2076, 496), small(350, 740)]);
    for (live, words, class) in [
        (Live::Yes, "LIVE", "stream is-live"),
        (Live::No, "VÝSTUP STREAMU", "stream not-live"),
        (Live::Unknown, "VÝSTUP STREAMU · LIVE?", "stream maybe-live"),
    ] {
        state.stream = Some(OnStream {
            source: "sp-program".into(),
            live,
        });
        let fields = multiview(&state).unwrap().fields;
        let [others @ .., over_program, over_camera] = &fields[..] else {
            panic!("there are no fields");
        };
        assert_eq!(over_program.name, words);
        assert_eq!(
            (over_program.live, over_program.class()),
            (Some(live), class)
        );
        // This source has a field of its own as well, and the others have nothing to say.
        let says = others
            .iter()
            .filter(|field| field.class().starts_with("stream"));
        assert_eq!(says.count(), 1);
        assert_eq!(over_program.source, None);
        assert_eq!(over_camera.source, Some("cam2".into()));
        // What is under it is clicked as before.
        let sources = |fields: &[Field]| -> Vec<_> {
            fields.iter().map(|field| field.source.clone()).collect()
        };
        assert_eq!(sources(others), sources(&before));
    }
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
    for (lacks, there) in [
        ("program", None),
        ("preview", None),
        ("program", Some("cam1")),
        ("preview", Some("cam1")),
    ] {
        let mut state = state();
        let layout = state.views.get_mut(&ViewId::Multiview).unwrap();
        for area in &mut layout.areas {
            for field in &mut area.fields {
                if field.source.as_ref().is_some_and(|id| id.as_str() == lacks) {
                    field.source = there.map(SourceId::new);
                }
            }
        }
        assert!(!shows_on_air(&state), "{lacks} {there:?}");
    }
}

/// Only a field that is alone in its area says what it shows.
#[test]
fn program_and_preview_beside_each_other_in_one_area_do_not_say_what_they_show() {
    let mut state = state();
    let layout = state.views.get_mut(&ViewId::Multiview).unwrap();
    let field = |id: &str| vs_api::Field {
        source: Some(id.into()),
        ..vs_api::Field::default()
    };
    layout.areas = vec![Area {
        cols: 2,
        rows: 1,
        fields: vec![field("program"), field("preview")],
        ..layout.areas[0].clone()
    }];
    assert!(!shows_on_air(&state));
}

#[test]
fn a_picture_is_live_only_while_pictures_come() {
    let mut shown = Shown::default();
    assert!(!is_live(&shown), "nothing came yet");
    shown.stream = Some(Stream {
        codec: "avc1.640032".into(),
        width: 2560,
        height: 1440,
    });
    assert!(is_live(&shown));
    shown.why = Some(Why::Stalled);
    assert!(
        !is_live(&shown),
        "the last one is still there, but it is old"
    );
}

#[test]
fn people_are_told_why_there_is_no_picture_when_they_can_do_something_or_it_should_be_there() {
    for silent in [Why::Connecting, Why::Starting, Why::NotThere, Why::Off] {
        assert_eq!(without_picture(silent, "", false), None, "{silent:?}");
    }
    let told = |why| without_picture(why, "no key", false).unwrap();
    assert!(told(Why::NotSecure).contains("https://"));
    assert!(told(Why::Refused).ends_with(": no key"));
    let all = [
        Why::NotSecure,
        Why::NoDecoder,
        Why::NotThisCodec,
        Why::OtherVersion,
        Why::NoServer,
        Why::NotLoggedIn,
        Why::NoProgram,
        Why::NoWriter,
        Why::Refused,
        Why::Stalled,
    ];
    let different: std::collections::BTreeSet<_> = all.map(told).into();
    assert_eq!(different.len(), all.len());
}

#[test]
fn a_picture_that_does_not_come_for_long_is_missed() {
    for coming in [Why::Connecting, Why::Starting] {
        assert!(comes(Some(coming)));
        assert!(without_picture(coming, "", true).is_some(), "{coming:?}");
    }
    // Nothing is to come here, however long it takes.
    for never in [Why::NotThere, Why::Off] {
        assert!(!comes(Some(never)));
        assert_eq!(without_picture(never, "", true), None, "{never:?}");
    }
    assert!(!comes(None));
    let known = |is_long| without_picture(Why::NoWriter, "", is_long);
    assert_eq!(known(true), known(false));
}

#[test]
fn the_delay_is_the_usual_one_and_not_the_longest() {
    let mut shown = Shown::default();
    assert_eq!(delay_ms(&shown), None);
    shown.numbers = Some(Numbers {
        delay: Some((83.6, 140.2)),
        ..Numbers::default()
    });
    assert_eq!(delay_ms(&shown), Some(84.0));
}
