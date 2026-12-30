//! The screen that shows one camera large.

use vs_api::*;
use vs_ui::camera::{
    address, asked, cameras, chosen, is_any, nothing_comes, of, picture, without_picture,
};
use vs_ui::control::Look;
use wstack_view::rules::Why;

use crate::strih::{ids, state};

fn set(state: &mut State, id: &str, signal: Signal) {
    let mut sources = state.sources.iter_mut();
    sources.find(|one| one.id.as_str() == id).unwrap().signal = signal;
}

fn names(state: &State) -> Vec<SourceId> {
    cameras(state).into_iter().map(|one| one.id).collect()
}

#[test]
fn only_cameras_are_there_in_the_order_of_the_buttons() {
    let mut state = state();
    let all = ["cam1", "cam2", "cam3", "cam4", "cam5", "cam6", "cam7"];
    assert_eq!(names(&state), ids(&all));
    state.buttons = ids(&["cam6", "bible", "moderatori", "cam4"]);
    assert_eq!(names(&state), ids(&["cam6", "cam4"]));
    // A screen without a camera would be of no use.
    state.buttons = ids(&["bible"]);
    assert_eq!(names(&state), ids(&all));
}

#[test]
fn a_camera_says_whether_people_see_it() {
    let mut state = state();
    state.tally = Tally {
        program: ids(&["cam3"]),
        preview: ids(&["cam3", "cam4"]),
    };
    let look = |id: &str| of(&state, &id.into()).unwrap().look;
    assert_eq!(look("cam3"), Look::Program, "it is in both");
    assert_eq!(look("cam4"), Look::Preview);
    assert_eq!(look("cam5"), Look::Plain);
    assert_eq!(of(&state, &"cam4".into()).unwrap().name, "Cam 4");
    assert_eq!(of(&state, &"moderatori".into()), None);
    assert_eq!(of(&state, &"cam99".into()), None);
}

#[test]
fn the_address_goes_before_the_last_one_and_that_before_the_first_with_a_picture() {
    let mut state = state();
    let of = |state: &State, asked, last| chosen(state, asked, last).unwrap().to_string();
    assert_eq!(of(&state, Some("cam4"), Some("cam5")), "cam4");
    assert_eq!(of(&state, None, Some("cam5")), "cam5");
    assert_eq!(of(&state, None, None), "cam1");
    // What is no camera here does not count.
    assert_eq!(of(&state, Some("bible"), Some("cam5")), "cam5");
    assert_eq!(of(&state, Some("cam99"), Some("cam98")), "cam1");
    set(&mut state, "cam1", Signal::Off);
    set(&mut state, "cam2", Signal::Lost);
    assert_eq!(of(&state, None, None), "cam3");
    // Who wants one that gives nothing waits for it.
    assert_eq!(of(&state, Some("cam1"), None), "cam1");
    for source in &mut state.sources {
        source.signal = Signal::Off;
    }
    assert_eq!(of(&state, None, None), "cam1");
    state.sources.clear();
    assert_eq!(chosen(&state, Some("cam4"), None), None);
}

#[test]
fn the_address_of_the_page_has_the_camera() {
    let cam4 = SourceId::from("cam4");
    assert_eq!(address(&cam4), "#kamera/cam4");
    assert_eq!(asked(&address(&cam4)), Some("cam4"));
    for none in ["", "#", "#kamera", "#kamera/", "#stav/cam4", "kamera/cam4"] {
        assert_eq!(asked(none), None, "{none}");
    }
    assert!(is_any("#kamera") && is_any("#kamera/"));
    for not in ["", "#", "#stav", "#kamera/cam4", "kamera"] {
        assert!(!is_any(not), "{not}");
    }
    assert_eq!(picture(&cam4), "/api/v1/cameras/cam4/live");
}

#[test]
fn a_camera_that_gives_nothing_is_named() {
    let mut state = state();
    let mut told = |signal| {
        set(&mut state, "cam4", signal);
        nothing_comes(&of(&state, &"cam4".into()).unwrap())
    };
    for comes in [Signal::Ok, Signal::Late] {
        assert_eq!(told(comes), None);
    }
    for gone in [Signal::Lost, Signal::Off] {
        assert_eq!(told(gone).unwrap(), "Cam 4 nedáva obraz.");
    }
}

#[test]
fn it_is_said_why_there_is_no_picture() {
    let told = |why, is_long| without_picture(why, "no key", is_long);
    assert_eq!(told(Why::Starting, false), None, "it comes");
    assert!(told(Why::Starting, true).is_some());
    let words = told(Why::NoWriter, false).unwrap();
    assert_eq!(words, "vswitcher teraz túto kameru nedáva.");
    assert!(told(Why::Refused, false).unwrap().ends_with(": no key"));
    // There is nothing else on this screen that would say it.
    for off in [Why::Off, Why::NotThere] {
        let words = told(off, false).unwrap();
        assert_eq!(words, "Živý obraz je teraz vypnutý.");
    }
}
