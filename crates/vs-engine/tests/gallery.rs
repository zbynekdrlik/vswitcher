//! The views that people look at: drawn from the program and the cameras of one slot, only when somebody
//! takes them, and never in the way of the program.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use vs_api::{Area, Field, Layout, Signal, State, ViewId};
use vs_core::Switcher;
use vs_engine::{Drawing, Gallery, Mixing, Moment, Shown, Subject, Taker};
use vs_gpu::{Choice, Kept, Plan, Setup, Share, Size};

const SIZE: Size = Size {
    width: 64,
    height: 36,
};
const LONG: Duration = Duration::from_secs(20);
const SHORT: Duration = Duration::from_millis(300);
const RED: [u8; 3] = [0xff, 0x3b, 0x30];
const GREEN: [u8; 3] = [0x36, 0xd6, 0x7a];

fn mixing(choice: Choice) -> Mixing {
    let setup = Setup {
        choice,
        size: SIZE,
        pictures: 24,
        slots: 1,
    };
    Mixing::start(setup, LONG, Duration::from_millis(50)).unwrap()
}

/// A strih whose multiview has one row of fields, each 100 x 60.
fn state(fields: &[&str]) -> State {
    let mut state = Switcher::new(vs_desk::strih("test", "0.0.0"))
        .unwrap()
        .state();
    state.views.insert(ViewId::Multiview, row(fields));
    state
}

/// Its multiview takes this card much longer than a handful of calls.
fn big() -> State {
    let mut state = state(&["cam1"]);
    let multiview = state.views.get_mut(&ViewId::Multiview).unwrap();
    (multiview.width, multiview.height) = (3840, 2160);
    (multiview.areas[0].width, multiview.areas[0].height) = (3840, 2160);
    state
}

fn row(fields: &[&str]) -> Layout {
    let width = 100 * fields.len() as u32;
    Layout {
        width,
        height: 60,
        areas: vec![Area {
            x: 0,
            y: 0,
            width,
            height: 60,
            cols: fields.len() as u32,
            rows: 1,
            fields: fields.iter().map(|id| Field::of(id)).collect(),
        }],
    }
}

fn grey(mixing: &Mixing, level: u8) -> Kept {
    let mut bytes = vec![128; SIZE.bytes()];
    bytes[..SIZE.bytes() / 2].fill(level);
    let picture = SIZE.split(&bytes).unwrap();
    mixing.shelf().keep(&picture).unwrap()
}

fn shown(camera: &str, picture: Option<Kept>) -> Shown {
    Shown {
        camera: camera.into(),
        picture,
        signal: Signal::Ok,
    }
}

/// Camera 1 is white and in program, camera 2 is grey and in preview, camera 3 has no picture.
fn moment(mixing: &Mixing, frame: u64, state: &Arc<State>) -> Moment {
    let white = grey(mixing, 235);
    Moment {
        frame,
        grid_ns: 0,
        state: Arc::clone(state),
        program: Plan::cut(white.clone()),
        shown: vec![
            shown("cam1", Some(white)),
            shown("cam2", Some(grey(mixing, 126))),
            shown("cam3", None),
        ],
        has_card: mixing.has_card(),
    }
}

/// The middle of a field, above the name and away from the frame.
fn level(drawing: &Drawing, field: u32) -> [u8; 3] {
    pixel(drawing, field * 100 + 20, 30)
}

fn pixel(drawing: &Drawing, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * drawing.width + x) * 4) as usize;
    drawing.pixels[at..at + 3].try_into().unwrap()
}

/// Shows a slot at a moment when the thread of the gallery waits for one.
fn show(gallery: &mut Gallery, moment: impl Fn() -> Moment) {
    let end = Instant::now() + LONG;
    loop {
        let before = gallery.left_out();
        gallery.show(moment());
        if gallery.left_out() == before {
            return;
        }
        assert!(Instant::now() < end, "nobody waits for a slot");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Shows new slots until one of them is drawn. What was handed over before does not count.
fn until_drawn(
    gallery: &mut Gallery,
    taker: &mut Taker,
    next: impl Fn(u64) -> Moment,
) -> Arc<Drawing> {
    static FRAME: AtomicU64 = AtomicU64::new(100);
    let frame = || FRAME.fetch_add(1, Ordering::Relaxed);
    let first = frame();
    let end = Instant::now() + LONG;
    loop {
        gallery.show(next(frame()));
        match taker.next(SHORT) {
            Some(drawing) if drawing.frame > first => return drawing,
            _ => assert!(Instant::now() < end, "never drawn"),
        }
    }
}

#[test]
fn every_field_shows_its_source() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::Multiview);
    let mut state = state(&[
        "preview", "program", "cam1", "cam2", "cam3", "grading", "bible",
    ]);
    state.grading.source = "cam2".into();
    let state = Arc::new(state);

    show(&mut gallery, || moment(&mixing, 7, &state));
    let drawing = taker.next(LONG).unwrap();
    assert_eq!((drawing.frame, drawing.width, drawing.height), (7, 700, 60));
    assert_eq!(drawing.pixels.len(), 700 * 60 * 4);
    let (white, grey) = ([255; 3], [128; 3]);
    assert_eq!(level(&drawing, 0), grey);
    assert_eq!(level(&drawing, 1), white);
    assert_eq!(level(&drawing, 2), white);
    assert_eq!(level(&drawing, 3), grey);
    for dark in [level(&drawing, 4), level(&drawing, 6)] {
        assert!(dark.iter().all(|c| (1..50).contains(c)), "{dark:?}");
    }
    assert_eq!(level(&drawing, 5), grey);
    // The frames say what is on air.
    let left_edge = [0, 1, 2, 3, 4].map(|field| pixel(&drawing, field * 100, 30));
    assert_eq!(left_edge, [GREEN, RED, RED, GREEN, [0; 3]]);
    // It is given out once.
    assert!(taker.next(SHORT).is_none());
}

#[test]
fn the_program_field_shows_a_fade() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::Multiview);
    let mut state = state(&["program", "grading", "cam1"]);
    state.grading.source = "program".into();
    let state = Arc::new(state);
    let half = || {
        let (dark, white) = (grey(&mixing, 16), grey(&mixing, 235));
        let program = Plan::fade(dark, white, Share::of(1, 2));
        Moment {
            program,
            ..moment(&mixing, 1, &state)
        }
    };
    show(&mut gallery, half);
    let drawing = taker.next(LONG).unwrap();
    let levels = [0, 1, 2].map(|field| level(&drawing, field)[0]);
    assert_eq!(levels, [128, 128, 255]);
}

/// It is what the program is made of, pixel by pixel, without a name and a frame.
#[test]
fn the_program_itself_is_a_picture_too() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut program = gallery.wall().take(Subject::Program);
    let state = Arc::new(state(&["cam1"]));
    // Grey steps from the left to the right.
    let level = |x: usize| 20 + 3 * x as u8;
    let steps = || {
        let width = SIZE.width as usize;
        let mut bytes = vec![128; SIZE.bytes()];
        for (n, luma) in bytes[..SIZE.bytes() / 2].iter_mut().enumerate() {
            *luma = level(n % width);
        }
        let picture = SIZE.split(&bytes).unwrap();
        mixing.shelf().keep(&picture).unwrap()
    };
    show(&mut gallery, || Moment {
        program: Plan::cut(steps()),
        ..moment(&mixing, 7, &state)
    });
    let drawing = program.next(LONG).unwrap();
    let size = (drawing.width, drawing.height);
    assert_eq!((drawing.frame, size), (7, (SIZE.width, SIZE.height)));
    for (n, pixel) in drawing.pixels.as_chunks::<4>().0.iter().enumerate() {
        let luma = f64::from(level(n % SIZE.width as usize));
        let grey = ((luma - 16.0) * 255.0 / 219.0).round() as u8;
        let near = pixel[..3].iter().all(|c| c.abs_diff(grey) <= 1);
        assert!(near && pixel[3] == 255, "{n}: {pixel:?} is not {grey}");
    }

    let fade = || {
        let (dark, white) = (grey(&mixing, 16), grey(&mixing, 235));
        Moment {
            program: Plan::fade(dark, white, Share::of(1, 2)),
            ..moment(&mixing, 8, &state)
        }
    };
    show(&mut gallery, fade);
    let drawing = program.next(LONG).unwrap();
    assert_eq!(pixel(&drawing, 0, 0), [128; 3]);
}

#[test]
fn a_change_of_the_state_is_seen() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::Multiview);
    let before = state(&["cam1", "cam2"]);
    let mut on_air = before.clone();
    on_air.program = "cam2".into();
    on_air.preview = "cam1".into();
    on_air.tally.program = vec!["cam2".into()];
    on_air.tally.preview = vec!["cam1".into()];
    let mut wider = before.clone();
    wider
        .views
        .insert(ViewId::Multiview, row(&["cam2", "cam1", "cam2"]));
    for (state, edges) in [
        (&before, vec![RED, GREEN]),
        (&on_air, vec![GREEN, RED]),
        (&wider, vec![GREEN, RED, GREEN]),
        (&before, vec![RED, GREEN]),
    ] {
        let state = Arc::new(state.clone());
        let next = |frame| moment(&mixing, frame, &state);
        let drawing = until_drawn(&mut gallery, &mut taker, next);
        assert_eq!(drawing.width, edges.len() as u32 * 100);
        for (field, edge) in edges.iter().enumerate() {
            assert_eq!(pixel(&drawing, field as u32 * 100, 30), *edge, "{field}");
        }
    }
}

#[test]
fn what_nobody_takes_is_not_drawn() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let state = Arc::new(state(&["cam1"]));
    // No card can draw this one, so it would take a while before the next one is tried.
    let mut wrong = State::clone(&state);
    wrong.views.get_mut(&ViewId::Multiview).unwrap().width = u32::MAX;
    let wrong = Arc::new(wrong);
    show(&mut gallery, || moment(&mixing, 0, &wrong));
    all_let_go(&mixing);

    let mut multiview = gallery.wall().take(ViewId::Multiview);
    let mut again = gallery.wall().take(ViewId::Multiview);
    show(&mut gallery, || moment(&mixing, 1, &state));
    let (first, second) = (multiview.next(LONG).unwrap(), again.next(LONG).unwrap());
    assert!(Arc::ptr_eq(&first, &second), "one drawing for both");

    // One of the two is enough.
    drop(again);
    show(&mut gallery, || moment(&mixing, 2, &state));
    assert_eq!(multiview.next(LONG).unwrap().frame, 2);
    drop((multiview, first, second));
    // The pictures of the last slot are let go when the next one finds nobody.
    show(&mut gallery, || Moment {
        shown: Vec::new(),
        ..moment(&mixing, 3, &state)
    });
    all_let_go(&mixing);
}

/// Waits until nobody has a picture any more.
fn all_let_go(mixing: &Mixing) {
    let free = || {
        (0..24)
            .map(|_| grey_or_full(mixing))
            .collect::<Option<Vec<_>>>()
    };
    let end = Instant::now() + LONG;
    while free().is_none() {
        assert!(Instant::now() < end, "the views keep their pictures");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn grey_or_full(mixing: &Mixing) -> Option<Kept> {
    let bytes = vec![0; SIZE.bytes()];
    mixing.shelf().keep(&SIZE.split(&bytes).unwrap()).ok()
}

#[test]
fn a_new_taker_does_not_get_what_was_before_it() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let state = Arc::new(state(&["cam1"]));
    let mut taker = gallery.wall().take(ViewId::Multiview);
    show(&mut gallery, || moment(&mixing, 1, &state));
    taker.next(LONG).unwrap();
    drop(taker);
    let mut late = gallery.wall().take(ViewId::Multiview);
    assert!(late.next(SHORT).is_none());
}

#[test]
fn views_that_are_late_leave_slots_out_and_the_program_does_not_wait() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let state = Arc::new(big());
    let mut taker = gallery.wall().take(ViewId::Multiview);
    let moments: Vec<_> = (2..=5).map(|n| moment(&mixing, n, &state)).collect();
    show(&mut gallery, || moment(&mixing, 1, &state));
    std::thread::sleep(SHORT / 10);
    let before = gallery.left_out();
    let started = Instant::now();
    for moment in moments {
        gallery.show(moment);
    }
    let handed_over = started.elapsed();
    let drawing = taker.next(LONG).unwrap();
    assert!(handed_over < started.elapsed() / 2, "{handed_over:?}");
    assert_eq!(drawing.frame, 1);
    assert_eq!(gallery.left_out(), before + 4);
    // None of them waited: it would be drawn at any moment now, also together with the next program.
    assert!(taker.next(LONG / 10).is_none());
}

#[test]
fn pictures_of_a_card_that_was_open_before_are_taken_over() {
    let old = mixing(Choice::Software);
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::Multiview);
    let state = Arc::new(state(&["program", "cam1", "cam2"]));
    // Camera 1 is off and has its last picture from before.
    let last = grey(&old, 126);
    let mut moment = moment(&mixing, 1, &state);
    moment.program = Plan::fade(last.clone(), grey(&mixing, 126), Share::of(1, 2));
    moment.shown[0].picture = Some(last);
    show(&mut gallery, || Moment {
        state: Arc::clone(&moment.state),
        program: moment.program.clone(),
        shown: moment.shown.clone(),
        ..moment
    });
    let drawing = taker.next(LONG).unwrap();
    let levels = [0, 1, 2].map(|field| level(&drawing, field)[0]);
    assert_eq!(levels, [128; 3]);
}

#[test]
fn without_a_card_there_are_no_views_until_it_is_back() {
    let nothing = mixing(Choice::Named("no such card".into()));
    let mut gallery = Gallery::start(nothing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::Multiview);
    let state = Arc::new(state(&["cam1"]));
    show(&mut gallery, || moment(&nothing, 1, &state));
    assert!(taker.next(SHORT).is_none());
    // Also when somebody believes that there is one. It goes on after that.
    for _ in 0..2 {
        show(&mut gallery, || Moment {
            has_card: true,
            ..moment(&nothing, 1, &state)
        });
        assert!(taker.next(SHORT).is_none());
    }
}

#[test]
fn a_card_that_was_given_up_gets_no_work() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::Multiview);
    let state = Arc::new(state(&["cam1"]));
    show(&mut gallery, || Moment {
        has_card: false,
        ..moment(&mixing, 1, &state)
    });
    assert!(taker.next(SHORT).is_none());
    show(&mut gallery, || moment(&mixing, 2, &state));
    assert_eq!(taker.next(LONG).unwrap().frame, 2);
}

#[test]
fn it_ends_when_it_is_dropped() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let _taker = gallery.wall().take(ViewId::Multiview);
    let state = Arc::new(big());
    show(&mut gallery, || moment(&mixing, 1, &state));
    drop(gallery);
    let all: Vec<_> = (0..24).filter_map(|_| grey_or_full(&mixing)).collect();
    assert_eq!(all.len(), 24, "nobody has a picture any more");
}

#[test]
fn a_view_that_fails_is_tried_again() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::Multiview);
    let mut wrong = state(&["cam1"]);
    // No card can do this.
    wrong.views.get_mut(&ViewId::Multiview).unwrap().width = u32::MAX;
    let (wrong, right) = (Arc::new(wrong), Arc::new(state(&["cam1"])));
    show(&mut gallery, || moment(&mixing, 1, &wrong));
    assert!(taker.next(SHORT).is_none());
    let started = Instant::now();
    until_drawn(&mut gallery, &mut taker, |frame| {
        moment(&mixing, frame, &right)
    });
    assert!(
        started.elapsed() > Duration::from_millis(500),
        "not at once"
    );
}

#[test]
fn views_that_break_are_made_anew() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::Multiview);
    let mut broken = state(&["cam1", "cam2", "cam1"]);
    // The places of its fields are too large to be counted.
    let multiview = broken.views.get_mut(&ViewId::Multiview).unwrap();
    multiview.areas[0].width = u32::MAX;
    let (broken, right) = (Arc::new(broken), Arc::new(state(&["cam1"])));
    show(&mut gallery, || moment(&mixing, 1, &broken));
    assert!(taker.next(SHORT).is_none());
    until_drawn(&mut gallery, &mut taker, |frame| {
        moment(&mixing, frame, &right)
    });
}

/// A layout that cannot be drawn must not make the screen in the hall black.
#[test]
fn the_program_for_screens_goes_on_without_the_views() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut program = gallery.wall().take(Subject::Program);
    let mut multiview = gallery.wall().take(ViewId::Multiview);
    let mut too_wide = state(&["cam1"]);
    too_wide.views.get_mut(&ViewId::Multiview).unwrap().width = u32::MAX;
    let mut broken = state(&["cam1", "cam2", "cam1"]);
    let areas = &mut broken.views.get_mut(&ViewId::Multiview).unwrap().areas;
    areas[0].width = u32::MAX;
    let right = Arc::new(state(&["cam1"]));
    let mut frame = 0;
    for wrong in [too_wide, broken].map(Arc::new) {
        // The views are tried again now and then, and such a slot is lost. Those between are not.
        let end = Instant::now() + LONG;
        let mut in_a_row = 0;
        while in_a_row < 3 {
            assert!(Instant::now() < end, "slots are lost all the time");
            frame += 1;
            show(&mut gallery, || moment(&mixing, frame, &wrong));
            in_a_row = match program.next(SHORT) {
                Some(drawing) if drawing.frame == frame => {
                    assert_eq!(pixel(&drawing, 0, 0), [255; 3]);
                    in_a_row + 1
                }
                _ => 0,
            };
        }
        let next = |frame| moment(&mixing, frame, &right);
        until_drawn(&mut gallery, &mut multiview, next);
    }
}
