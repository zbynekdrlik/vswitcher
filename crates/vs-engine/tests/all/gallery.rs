//! The views that people look at: drawn from the program and the cameras of one slot, only when somebody
//! takes them, and never in the way of the program.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use vs_api::{
    Area, ChannelLevel, FalseColor, Field, Layout, Level, Live, Lut, OnStream, Performance,
    SceneItem, Second, Signal, SourceId, State, ViewId,
};
use vs_core::{LutTable, Switcher};
use vs_engine::{Came, Drawing, Gallery, Mixing, Moment, Shown, Subject, Taker};
use vs_gpu::{Choice, Form, Kept, Layer, Plan, Setup, Share, Side, Size};
use vs_level::Hearing;
use vs_look::Cube;

use crate::common::CardsRest;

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
        layers: 6,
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

fn came<P>(source: &str, picture: Option<P>) -> Came<P> {
    Came {
        source: source.into(),
        picture,
        signal: Signal::Ok,
    }
}

/// A page that is white where `covers`, 0 to 255, and black under it.
fn page(mixing: &Mixing, covers: u8) -> Option<Layer> {
    let mut layers = mixing.shelf().now().layers(LONG).unwrap();
    let pixels = [covers; 4].repeat(SIZE.bytes() / 2);
    let stride = SIZE.width as usize * 4;
    Some(layers.make(SIZE, Form::Rgba, stride, &pixels).unwrap())
}

/// Camera 1 is white and in program, camera 2 is grey and in preview, camera 3 has no picture.
fn moment(mixing: &Mixing, frame: u64, state: &Arc<State>) -> Moment {
    let white = grey(mixing, 235);
    Moment {
        frame,
        grid_ns: 0,
        state: Arc::clone(state),
        level: None,
        performance: Arc::default(),
        lut_tables: Arc::default(),
        program: Plan::cut(white.clone()),
        black: grey(mixing, 16),
        shown: Shown {
            cameras: vec![
                came("cam1", Some(white)),
                came("cam2", Some(grey(mixing, 126))),
                came("cam3", None),
            ],
            ..Shown::default()
        },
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

#[test]
fn pages_lie_over_the_cameras_in_the_fields_too() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::Multiview);
    let mut state = state(&[
        "program",
        "preview",
        "moderatori",
        "moderatori-page",
        "cg",
        "bible",
        "ableset",
        "cam2",
        "grading",
    ]);
    let scene = |ids: [&str; 2]| ids.map(SceneItem::on).into();
    let moderatori = scene(["cam2", "moderatori-page"]);
    state.scenes.insert("moderatori".into(), moderatori);
    state.scenes.insert("cam2".into(), scene(["cam2", "bible"]));
    state.preview = "moderatori".into();
    state.grading.source = "cam2".into();
    let state = Arc::new(state);
    let whole = Share::of(1, 1);
    show(&mut gallery, || {
        let mut moment = moment(&mixing, 1, &state);
        let layers = [
            ("moderatori-page", 128),
            ("presenter", 128),
            ("sp-program", 64),
            ("bible", 32),
        ];
        moment.shown.layers = layers
            .map(|(id, covers)| came(id, page(&mixing, covers)))
            .into();
        moment.shown.layers.push(came("ableset", None));
        moment.program = Plan::cut(Side {
            picture: grey(&mixing, 16),
            over: vec![(moment.shown.layers[3].picture.clone().unwrap(), whole)],
        });
        moment
    });
    let drawing = taker.next(LONG).unwrap();
    let levels = [0, 1, 2, 3, 4, 5, 7, 8].map(|field| level(&drawing, field)[0]);
    // Half of white over grey, half of white over a quarter of it, and what is over black. The last one is what
    // shading looks at: the camera without its scene.
    let wanted: [u8; 8] = [32, 192, 192, 128, 160, 32, 144, 128];
    let near = |(level, wanted): (&u8, u8)| level.abs_diff(wanted) <= 2;
    assert!(levels.iter().zip(wanted).all(near), "{levels:?}");
    let empty = level(&drawing, 6);
    assert_eq!(empty, level_of_an_empty_field(), "it has no picture");
}

fn level_of_an_empty_field() -> [u8; 3] {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::Multiview);
    let state = Arc::new(state(&["cam3"]));
    show(&mut gallery, || moment(&mixing, 1, &state));
    level(&taker.next(LONG).unwrap(), 0)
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
    // The pictures of the last slot are let go when nobody has come for some seconds.
    let end = Instant::now() + LONG;
    while !are_let_go(&mixing) {
        assert!(Instant::now() < end, "the views keep their pictures");
        show(&mut gallery, || Moment {
            shown: Shown::default(),
            ..moment(&mixing, 3, &state)
        });
        std::thread::sleep(Duration::from_millis(33));
    }
}

#[test]
fn the_previews_show_the_cameras_as_they_come_and_nothing_over_them() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut state = state(&["cam1"]);
    state.previews = Some(row(&["cam1", "cam2", "cam3", "cam4"]));
    let state = Arc::new(state);
    let mut previews = gallery.wall().take(Subject::Previews);
    // Camera 2 is made larger and grey, and this is how it came.
    let mut drawn = |frame, signal: Signal, as_it_came: Option<u8>| {
        show(&mut gallery, || {
            let mut moment = moment(&mixing, frame, &state);
            let as_it_came = as_it_came.map(|level| grey(&mixing, level));
            moment.shown.uncut.insert("cam2".into(), as_it_came);
            moment.shown.cameras[0].signal = signal;
            moment
        });
        let drawing = previews.next(LONG).unwrap();
        assert_eq!(drawing.frame, frame);
        // Camera 1 is in program: neither a frame at the edge nor its name at the bottom.
        let of_first = [(0, 0), (99, 0), (50, 30), (50, 55), (99, 59)];
        let first = of_first.map(|(x, y)| pixel(&drawing, x, y)[0]);
        (first, [1, 2, 3].map(|field| level(&drawing, field)[0]))
    };
    let white = Some(235);
    assert_eq!(drawn(1, Signal::Ok, white), ([255; 5], [255, 0, 0]));
    assert_eq!(drawn(7, Signal::Late, white), ([255; 5], [255, 0, 0]));
    // The larger one would look like the one that came.
    assert_eq!(drawn(13, Signal::Ok, None), ([255; 5], [0; 3]));
    // The last picture of a camera would look alive.
    assert_eq!(drawn(19, Signal::Lost, white), ([0; 5], [255, 0, 0]));
    assert_eq!(drawn(25, Signal::Off, white), ([0; 5], [255, 0, 0]));
}

#[test]
fn the_previews_are_drawn_five_times_a_second_and_the_others_in_every_slot() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut state = state(&["cam1"]);
    state.previews = Some(row(&["cam1", "cam2"]));
    let state = Arc::new(state);
    let mut previews = gallery.wall().take(Subject::Previews);
    let mut multiview = gallery.wall().take(ViewId::Multiview);
    let mut seen = Vec::new();
    // The slot 7 is left out, so the one after it has their turn.
    for frame in [1, 2, 5, 6, 8, 9, 13, 14, 15] {
        show(&mut gallery, || moment(&mixing, frame, &state));
        assert_eq!(multiview.next(LONG).unwrap().frame, frame);
        // They are there after the multiview of their slot, and before that of the next one.
        seen.extend(previews.next(Duration::ZERO).map(|p| p.frame));
    }
    assert_eq!(seen, [1, 8, 14]);
    // Alone they do not begin anew in every slot.
    drop(multiview);
    for frame in 16..=20 {
        show(&mut gallery, || moment(&mixing, frame, &state));
    }
    assert_eq!(previews.next(LONG).unwrap().frame, 20);
}

/// Waits until nobody has a picture any more.
fn are_let_go(mixing: &Mixing) -> bool {
    let all = (0..24).map(|_| grey_or_full(mixing));
    all.collect::<Option<Vec<_>>>().is_some()
}

fn all_let_go(mixing: &Mixing) {
    let end = Instant::now() + LONG;
    while !are_let_go(mixing) {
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
    let mut previews = gallery.wall().take(Subject::Previews);
    let mut state = state(&["program", "cam1", "cam2", "ableset", "bible"]);
    state.previews = Some(row(&["cam1", "cam2"]));
    let state = Arc::new(state);
    // Camera 1 is off and has its last picture from before.
    let last = grey(&old, 126);
    let mut moment = moment(&mixing, 1, &state);
    // The layers from before are not: what they come from makes new ones soon.
    let whole = Share::of(1, 1);
    let from = Side {
        picture: last.clone(),
        over: vec![(page(&old, 255).unwrap(), whole)],
    };
    moment.program = Plan::fade(from, grey(&mixing, 126), Share::of(1, 2));
    moment.black = grey(&old, 16);
    moment.shown.cameras[0].picture = Some(last);
    (moment.shown.uncut).insert("cam2".into(), Some(grey(&old, 235)));
    moment.shown.layers = vec![
        came("bible", page(&old, 255)),
        came("ableset", page(&mixing, 32)),
    ];
    show(&mut gallery, || Moment {
        state: Arc::clone(&moment.state),
        program: moment.program.clone(),
        shown: moment.shown.clone(),
        black: moment.black.clone(),
        performance: Arc::clone(&moment.performance),
        lut_tables: Arc::clone(&moment.lut_tables),
        ..moment
    });
    let drawing = taker.next(LONG).unwrap();
    let levels = [0, 1, 2, 3].map(|field| level(&drawing, field)[0]);
    assert_eq!(levels[..3], [128; 3]);
    assert!(levels[3].abs_diff(32) <= 1, "{levels:?}");
    assert_eq!(level(&drawing, 4), level_of_an_empty_field());
    let drawing = previews.next(LONG).unwrap();
    assert_eq!([0, 1].map(|field| level(&drawing, field)[0]), [128, 255]);
}

#[test]
fn without_a_card_there_are_no_views_until_it_is_back() {
    let _end = CardsRest;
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

#[test]
fn a_field_in_false_colour_shows_how_bright_it_is() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::Multiview);
    let mut state = state(&["cam1", "cam2", "cam2", "cam1", "cam2"]);
    let layout = state.views.get_mut(&ViewId::Multiview).unwrap();
    let types = [
        FalseColor::RedVideo,
        FalseColor::RedVideo,
        FalseColor::Arri,
        FalseColor::Spectrum,
        FalseColor::Off,
    ];
    for (field, of) in layout.areas[0].fields.iter_mut().zip(types) {
        field.false_color = of;
    }
    let state = Arc::new(state);
    show(&mut gallery, || moment(&mixing, 1, &state));
    let drawing = taker.next(LONG).unwrap();
    let levels = [0, 1, 2, 3, 4].map(|field| level(&drawing, field));
    // Camera 1 is white, camera 2 is at 50 %, which is grey in both types with bands.
    let (red, grey) = ([0xe8, 0x26, 0x1c], [128; 3]);
    let spectrum = vs_look::scale(&FalseColor::Spectrum).unwrap()[235];
    assert_eq!(levels, [red, grey, grey, spectrum, grey]);
}

#[test]
fn a_field_with_an_own_lut_shows_the_colours_that_the_file_says() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::Multiview);
    let mut program = gallery.wall().take(Subject::Program);
    let mut switcher = Switcher::new(vs_desk::strih("test", "0.0.0")).unwrap();
    let mut give = |id: &str, text: &str| {
        let cube = Cube::read(text).unwrap();
        let lut = Lut {
            id: id.into(),
            name: id.into(),
            points: cube.points() as u32,
        };
        let table = LutTable::of(|of| cube.colour(of));
        switcher.set_lut(lut, table, true).unwrap();
        Arc::clone(switcher.lut_tables())
    };
    // The first makes blue of dark and yellow of light, the second turns everything around.
    give("cold", "LUT_1D_SIZE 2\n0 0 1\n1 1 0\n");
    let luts = give("negative", "LUT_1D_SIZE 2\n1 1 1\n0 0 0\n");

    let mut state = state(&["cam1", "cam2", "cam1", "cam2", "cam2"]);
    let layout = state.views.get_mut(&ViewId::Multiview).unwrap();
    let ids = ["cold", "cold", "negative", "gone"];
    for (field, id) in layout.areas[0].fields.iter_mut().zip(ids) {
        field.false_color = FalseColor::Lut(id.into());
    }
    let state = Arc::new(state);
    let next = |frame| Moment {
        lut_tables: Arc::clone(&luts),
        ..moment(&mixing, frame, &state)
    };
    let drawing = until_drawn(&mut gallery, &mut taker, next);
    let levels = [0, 1, 2, 3, 4].map(|field| level(&drawing, field));
    // Camera 1 is white and camera 2 is in the middle.
    let grey = [128; 3];
    assert_eq!(levels, [[255, 255, 0], [128, 128, 127], [0; 3], grey, grey]);
    let drawing = program.next(LONG).unwrap();
    assert_eq!(
        pixel(&drawing, 9, 9),
        [255; 3],
        "the program stays as it is"
    );
}

#[test]
fn camera_4_lies_over_ableset_for_the_cameramen() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::Crew);
    let mut state = state(&["cam1"]);
    state.views.insert(ViewId::Crew, row(&["ableset", "cam2"]));
    let mut shown = |cam4: bool| {
        state.crew.cam4 = cam4;
        let state = Arc::new(state.clone());
        let next = |frame| {
            let mut moment = moment(&mixing, frame, &state);
            let grey = Some(grey(&mixing, 235));
            moment.shown.cameras.push(came("cam4", grey));
            moment
        };
        let drawing = until_drawn(&mut gallery, &mut taker, next);
        [0, 1].map(|field| level(&drawing, field))
    };
    let without = shown(false);
    assert_eq!(without, [level_of_an_empty_field(), [128; 3]]);
    assert_eq!(shown(true), [[255; 3], [128; 3]]);
}

#[test]
fn nothing_lies_over_the_large_picture_for_shading() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::ShadingBig);
    let mut state = state(&["cam1"]);
    let mut shown = |source: &str| {
        state.views.insert(ViewId::ShadingBig, row(&[source]));
        let state = Arc::new(state.clone());
        let next = |frame| moment(&mixing, frame, &state);
        until_drawn(&mut gallery, &mut taker, next)
    };
    for source in ["cam2", "grading", "program"] {
        let drawing = shown(source);
        let first = pixel(&drawing, 0, 0);
        let pixels = drawing.pixels.as_chunks::<4>().0;
        let is_same = pixels.iter().all(|pixel| pixel[..3] == first);
        assert!(is_same, "something lies over {source}");
    }
    let has_words = |drawing: &Drawing| {
        let pixels = drawing.pixels.as_chunks::<4>().0;
        pixels.iter().any(|pixel| pixel != &pixels[0])
    };
    assert!(has_words(&shown("cam7")), "there is no picture");
}

/// The words are about the camera that is seen, which can be another one than that of the scene.
#[test]
fn the_large_picture_for_shading_says_that_it_stands_still() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut taker = gallery.wall().take(ViewId::ShadingBig);
    let mut has_words = |state: &State, source: &str| {
        let mut state = state.clone();
        state.views.insert(ViewId::ShadingBig, row(&[source]));
        let state = Arc::new(state);
        let next = |frame| moment(&mixing, frame, &state);
        let drawing = until_drawn(&mut gallery, &mut taker, next);
        let pixels = drawing.pixels.as_chunks::<4>().0;
        pixels.iter().any(|pixel| pixel != &pixels[0])
    };
    let mut state = state(&["cam1"]);
    state.program = "cam1".into();
    state.preview = "cam3".into();
    let of_cam1 = ["cam1", "cam2"].map(SceneItem::on).into();
    state.scenes.insert("cam1".into(), of_cam1);
    let of_cam3 = ["cam3", "cam1"].map(SceneItem::on).into();
    state.scenes.insert("cam3".into(), of_cam3);
    let lost = |id: &str| {
        let mut state = state.clone();
        let source = state.sources.iter_mut().find(|s| s.id.as_str() == id);
        source.unwrap().signal = Signal::Lost;
        state
    };
    let expected = [
        ("program", [false, true]),
        ("preview", [true, false]),
        ("cam1", [false, true]),
        ("cam2", [false, true]),
    ];
    for (source, words) in expected {
        let is = ["cam1", "cam2"].map(|id| has_words(&lost(id), source));
        assert_eq!(is, words, "{source}");
    }
    // Shading looks at the camera itself, or at the program.
    for (looks_at, words) in [("cam1", [true, false]), ("program", [false, true])] {
        let is = ["cam1", "cam2"].map(|id| {
            let mut state = lost(id);
            state.grading.source = looks_at.into();
            has_words(&state, "grading")
        });
        assert_eq!(is, words, "{looks_at}");
    }
}

/// The operator hears nothing at the strih, but sees it.
#[test]
fn the_sound_is_seen_in_the_field_of_the_program() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut multiview = gallery.wall().take(ViewId::Multiview);
    let mut crew = gallery.wall().take(ViewId::Crew);
    let mut state = state(&["program", "program", "cam1"]);
    state.views.insert(ViewId::Crew, row(&["program"]));
    state.sound.signal = Signal::Ok;
    let state = Arc::new(state);
    let level = |db| {
        let channel = ChannelLevel {
            peak_db: db,
            held_db: db,
        };
        Some(Level {
            channels: [channel; 2],
            lufs: None,
        })
    };
    // The meter is 10 wide and 58 high, and its right bar ends a pixel before it does.
    let row_of_meter = |drawing: &Drawing, field: u32, row| pixel(drawing, field * 100 + 96, row);
    let mut drawn = |level| {
        until_drawn(&mut gallery, &mut multiview, |frame| Moment {
            level,
            ..moment(&mixing, frame, &state)
        })
    };
    let loud = drawn(level(0.0));
    assert_eq!(row_of_meter(&loud, 0, 30), GREEN);
    assert_eq!(row_of_meter(&loud, 1, 30), [255; 3], "one is enough");
    assert_eq!(row_of_meter(&loud, 2, 30), [255; 3], "no sound of its own");
    assert_eq!(pixel(&loud, 80, 30), [255; 3]);
    // It follows the sound.
    let quiet = drawn(level(-50.0));
    assert_eq!(row_of_meter(&quiet, 0, 30), GREEN.map(|part| part / 5));
    let mut silent = State::clone(&state);
    silent.sound.signal = Signal::Lost;
    let silent = Arc::new(silent);
    let lost = until_drawn(&mut gallery, &mut multiview, |frame| {
        moment(&mixing, frame, &silent)
    });
    assert_eq!(pixel(&lost, 90, 57), [0xf5, 0xa6, 0x23]);

    // The first field with the program is too small for it.
    let mut small_first = State::clone(&state);
    let mut layout = row(&["cam1", "cam1", "program"]);
    let mut small = layout.areas[0].clone();
    (small.width, small.height, small.cols) = (30, 20, 1);
    small.fields = vec![Field::of("program")];
    layout.areas.insert(0, small);
    small_first.views.insert(ViewId::Multiview, layout);
    let small_first = Arc::new(small_first);
    let drawing = until_drawn(&mut gallery, &mut multiview, |frame| Moment {
        level: level(0.0),
        ..moment(&mixing, frame, &small_first)
    });
    assert_eq!(row_of_meter(&drawing, 2, 30), GREEN);

    let for_crew = until_drawn(&mut gallery, &mut crew, |frame| Moment {
        level: level(0.0),
        ..moment(&mixing, frame, &state)
    });
    let edge: Vec<_> = (90..99).map(|x| pixel(&for_crew, x, 10)).collect();
    assert_eq!(edge, [[255; 3]; 9]);
}

/// A view of one row of ten fields, a hundred wide each, with the status in some of them.
fn with_status(height: u32, status: std::ops::Range<usize>) -> Layout {
    let mut layout = row(&["cam1"; 10]);
    layout.height = height;
    layout.areas[0].height = height;
    for field in &mut layout.areas[0].fields[status] {
        *field = Field::of(SourceId::STATUS);
    }
    layout
}

#[test]
fn whether_vswitcher_keeps_up_is_seen_in_every_view_with_a_field_for_it() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut multiview = gallery.wall().take(ViewId::Multiview);
    let mut crew = gallery.wall().take(ViewId::Crew);
    let mut state = state(&["cam1"]);
    let performance = |longest_ms| {
        Arc::new(Performance {
            slot_ms: 33.3,
            seconds: vec![Second {
                longest_ms,
                missed: 0,
            }],
            ..Performance::default()
        })
    };
    let mut seen = |taker: &mut Taker, state: &State, performance: &Arc<Performance>| {
        let state = Arc::new(state.clone());
        until_drawn(&mut gallery, taker, |frame| Moment {
            performance: Arc::clone(performance),
            ..moment(&mixing, frame, &state)
        })
    };
    /// Whether the panel is in the view as it is painted for this place.
    fn is_there(drawing: &Drawing, state: &State, performance: &Performance, x: u32) -> bool {
        is_in([x, 0, 700, 100], drawing, state, performance)
    }

    fn is_in(place: [u32; 4], drawing: &Drawing, state: &State, told: &Performance) -> bool {
        let [x, y, width, height] = place;
        let spot = vs_look::Spot {
            x,
            y,
            width,
            height,
            source: Some(SourceId::STATUS.into()),
            false_color: FalseColor::Off,
            is_alone: false,
        };
        let panel = vs_look::Panel::of(state, told);
        let plate = panel.paint(drawing.width, &spot).unwrap();
        let row = |bytes: &[u8], whole: u32, x: u32, y: u32| {
            let start = ((y * whole + x) * 4) as usize;
            bytes[start..][..width as usize * 4].to_vec()
        };
        let mut lines = 0..height;
        lines.all(|n| {
            row(&drawing.pixels, drawing.width, x, y + n) == row(&plate.pixels, width, 0, n)
        })
    }

    state
        .views
        .insert(ViewId::Multiview, with_status(100, 2..9));
    state.views.insert(ViewId::Crew, with_status(100, 3..10));
    let (fast, slow) = (performance(6.0), performance(28.0));
    let drawing = seen(&mut multiview, &state, &fast);
    assert!(is_there(&drawing, &state, &fast, 200));
    assert_eq!(pixel(&drawing, 150, 30), [255; 3], "beside it is a camera");
    let drawing = seen(&mut multiview, &state, &slow);
    assert!(is_there(&drawing, &state, &slow, 200));
    assert!(!is_there(&drawing, &state, &fast, 200));
    state.recording.active = true;
    let drawing = seen(&mut multiview, &state, &slow);
    assert!(is_there(&drawing, &state, &slow, 200));
    let drawing = seen(&mut crew, &state, &slow);
    assert!(is_there(&drawing, &state, &slow, 300));
    state
        .views
        .insert(ViewId::Multiview, with_status(100, 0..7));
    let drawing = seen(&mut multiview, &state, &slow);
    assert!(is_there(&drawing, &state, &slow, 0));

    // The first field with it is too small.
    let mut layout = with_status(100, 3..10);
    layout.areas[0].fields[1] = Field::of(SourceId::STATUS);
    state.views.insert(ViewId::Multiview, layout);
    let drawing = seen(&mut multiview, &state, &slow);
    assert!(is_there(&drawing, &state, &slow, 300));

    // The card has no room for one as large as a whole big view, so it is in the middle of it.
    let big = with_status(700, 0..10);
    state.views.insert(ViewId::Multiview, big);
    let drawing = seen(&mut multiview, &state, &slow);
    assert!(is_in([0, 22, 1000, 655], &drawing, &state, &slow));
    assert_eq!(pixel(&drawing, 500, 10), [5, 5, 8]);
}

/// The stream computer has a sound of its own, and the operator sees whether it sends any.
#[test]
fn the_sound_of_the_stream_is_seen_in_its_own_field() {
    let mixing = mixing(Choice::Software);
    let mut gallery = Gallery::start(mixing.shelf(), LONG, None).unwrap();
    let mut multiview = gallery.wall().take(ViewId::Multiview);
    let mut crew = gallery.wall().take(ViewId::Crew);
    let mut state = state(&["program", "stream", "cam1"]);
    state.views.insert(ViewId::Crew, row(&["stream"]));
    state.sound.signal = Signal::Ok;
    let mut stream = state.sources.last().unwrap().clone();
    (stream.id, stream.kind) = ("stream".into(), vs_api::SourceKind::Ndi);
    state.sources.push(stream);
    state.stream = Some(OnStream {
        source: "stream".into(),
        live: Live::No,
    });
    let state = Arc::new(state);
    let next = |heard: Option<Hearing>| {
        let (mixing, state) = (&mixing, &state);
        move |frame| {
            let mut moment = moment(mixing, frame, state);
            moment.shown.layers.push(came("stream", page(mixing, 255)));
            moment.shown.stream = heard;
            moment
        }
    };
    let level = |db| {
        let channel = ChannelLevel {
            peak_db: db,
            held_db: db,
        };
        Some(Hearing::Level([channel; 2]))
    };
    // It is 7 wide and ends before the frame, which has 1.
    let of_meter = |drawing: &Drawing, field: u32| pixel(drawing, field * 100 + 96, 50);
    let mut drawn = |heard| until_drawn(&mut gallery, &mut multiview, next(heard));
    let loud = drawn(level(0.0));
    assert_eq!(of_meter(&loud, 1), GREEN);
    assert_eq!(of_meter(&loud, 2), [255; 3], "a camera has none");
    assert_eq!(pixel(&loud, 190, 50), [255; 3], "beside the meter");
    // The one of the program is there too, and does not follow the stream.
    assert_eq!(pixel(&loud, 96, 30), GREEN.map(|part| part / 5));
    assert_eq!(
        of_meter(&drawn(level(-60.0)), 1),
        GREEN.map(|part| part / 5)
    );
    assert_eq!(
        pixel(&drawn(Some(Hearing::Nothing)), 193, 2),
        [0xf5, 0xa6, 0x23]
    );
    assert_eq!(of_meter(&drawn(None), 1), [255; 3]);

    let for_crew = until_drawn(&mut gallery, &mut crew, next(level(0.0)));
    assert_eq!(of_meter(&for_crew, 0), [255; 3]);
}
