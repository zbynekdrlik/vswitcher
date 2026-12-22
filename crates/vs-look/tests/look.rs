//! What the operator sees in and around the fields.

use vs_api::{Area, FalseColor, Field, Layout, Signal, SourceId, State, ViewId};
use vs_core::Switcher;
use vs_look::{Caption, Face, Fill, Mark, Spot, faces, paint, spots};

const RED: [u8; 4] = [0xff, 0x3b, 0x30, 255];
const GREEN: [u8; 4] = [0x36, 0xd6, 0x7a, 255];
const ORANGE: [u8; 4] = [0xf5, 0xa6, 0x23, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];
const NOTHING: [u8; 4] = [0; 4];
/// The size of the pictures in the tests of the painter: a hundredth of the width is 10 pixels.
const WIDTH: u32 = 1000;
const HEIGHT: u32 = 600;

/// The strih with a signal from every camera.
fn state() -> State {
    let mut switcher = Switcher::new(vs_desk::strih("strih-test", "1.2.3")).unwrap();
    for n in 1..=7 {
        let camera = SourceId(format!("cam{n}"));
        switcher.set_signal(&camera, Signal::Ok).unwrap();
    }
    switcher.state()
}

fn spot(x: u32, y: u32, width: u32, height: u32, source: Option<&str>) -> Spot {
    Spot {
        x,
        y,
        width,
        height,
        source: source.map(SourceId::from),
        false_color: FalseColor::Off,
    }
}

/// The face of a field that shows `source`.
fn face_of(source: &str, state: &State) -> Face {
    let spots = [spot(0, 0, 10, 10, Some(source))];
    faces(&spots, state, |_| Fill::Picture).remove(0)
}

fn mark_of(source: &str, state: &State) -> Option<Mark> {
    face_of(source, state).mark
}

/// A painted field in the middle of a view.
struct Painted(Vec<u8>);

const FIELD: (u32, u32, u32, u32) = (200, 100, 400, 200);

fn painted(fill: Fill, mark: Option<Mark>, caption: Option<Caption>) -> Painted {
    let (x, y, width, height) = FIELD;
    let face = Face {
        spot: spot(x, y, width, height, None),
        fill,
        mark,
        caption,
    };
    Painted(paint(WIDTH, HEIGHT, &[face]))
}

impl Painted {
    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * WIDTH + x) * 4) as usize;
        self.0[at..at + 4].try_into().unwrap()
    }

    /// The smallest rectangle with all pixels for which `is` holds: left, top, right, bottom.
    fn bounds(&self, is: impl Fn([u8; 4]) -> bool) -> Option<[u32; 4]> {
        let all = (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y)));
        all.filter(|(x, y)| is(self.at(*x, *y)))
            .fold(None, |bounds, (x, y)| {
                let [left, top, right, bottom] = bounds.unwrap_or([x, y, x, y]);
                Some([left.min(x), top.min(y), right.max(x), bottom.max(y)])
            })
    }
}

#[test]
fn the_fields_of_an_area_leave_no_gap() {
    let mut fields = vec![Field::default(); 18];
    fields[7] = Field {
        source: Some("cam6".into()),
        false_color: FalseColor::Arri,
    };
    let layout = Layout {
        width: 2560,
        height: 1440,
        areas: vec![
            Area {
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
                cols: 1,
                rows: 1,
                fields: vec![Field::of("preview")],
            },
            Area {
                x: 3,
                y: 720,
                width: 2557,
                height: 719,
                cols: 6,
                rows: 3,
                fields,
            },
        ],
    };
    let spots = spots(&layout);
    assert_eq!(spots.len(), 19);
    assert_eq!(spots[0], spot(0, 0, 1280, 720, Some("preview")));
    // The second one in the second row.
    let eighth = Spot {
        false_color: FalseColor::Arri,
        ..spot(3 + 426, 720 + 239, 426, 240, Some("cam6"))
    };
    assert_eq!(spots[8], eighth);
    for row in spots[1..].chunks(6) {
        assert_eq!(row[0].x, 3);
        assert!(row.windows(2).all(|w| w[0].x + w[0].width == w[1].x));
        assert_eq!(row[5].x + row[5].width, 2560);
        assert!(
            row.iter()
                .all(|s| (s.y, s.height) == (row[0].y, row[0].height))
        );
    }
    let column: Vec<_> = spots[1..].iter().step_by(6).collect();
    assert_eq!(column[0].y, 720);
    assert!(column.windows(2).all(|w| w[0].y + w[0].height == w[1].y));
    assert_eq!(column[2].y + column[2].height, 1439);
}

#[test]
fn the_multiview_says_what_is_where() {
    let state = state();
    let spots = spots(&state.views[&ViewId::Multiview]);
    let there = ["preview", "program", "cam1", "cam2", "cam3"];
    let fill = |id: &SourceId| match id.as_str() {
        id if there.contains(&id) => Fill::Picture,
        _ => Fill::Missing,
    };
    let faces = faces(&spots, &state, fill);
    let tag = |text: &str| Some(Caption::Tag(text.into()));
    let name = |text: &str| Some(Caption::Name(text.into()));
    let shown: Vec<_> = faces
        .iter()
        .map(|face| (face.fill, face.mark, face.caption.clone()))
        .collect();
    assert_eq!(shown.len(), 2 + 18);
    let (preview, program) = (Some(Mark::Preview), Some(Mark::Program));
    assert_eq!(shown[0], (Fill::Picture, preview, tag("NÁHĽAD · Cam 2")));
    assert_eq!(shown[1], (Fill::Picture, program, tag("PROGRAM · Cam 1")));
    assert_eq!(shown[2], (Fill::Picture, program, name("Cam 1")));
    assert_eq!(shown[3], (Fill::Picture, preview, name("Cam 2")));
    assert_eq!(shown[4], (Fill::Picture, None, name("Cam 3")));
    assert_eq!(shown[5], (Fill::Missing, None, name("Cam 4")));
    assert_eq!(shown[6], (Fill::Missing, None, name("Camera info")));
    assert_eq!(shown[13], (Fill::Missing, None, name("CG")));
    assert_eq!(shown[14], (Fill::Missing, None, name("Grading")));
    assert_eq!(shown[15], (Fill::Free, None, None));
    assert_eq!(faces[14].spot, spots[14]);
}

#[test]
fn everything_on_air_is_marked() {
    let mut state = state();
    state.program = "moderatori".into();
    state.preview = "cam5".into();
    state.transition.from = Some("cam2".into());
    // Cam 3 is the camera in Moderatori.
    state.tally.program = vec!["cam3".into(), "cam2".into()];
    state.tally.preview = vec!["cam5".into(), "cam6".into()];
    for source in ["moderatori", "cam2", "cam3"] {
        assert_eq!(mark_of(source, &state), Some(Mark::Program), "{source}");
    }
    for source in ["cam5", "cam6"] {
        assert_eq!(mark_of(source, &state), Some(Mark::Preview), "{source}");
    }
    assert_eq!(mark_of("cam1", &state), None);
    // On air counts more than in preview.
    state.preview = "cam3".into();
    assert_eq!(mark_of("cam3", &state), Some(Mark::Program));
}

#[test]
fn a_picture_that_stands_still_is_told() {
    let mut state = state();
    let signal = |state: &mut State, signal| {
        let source = state.sources.iter_mut().find(|s| s.id.as_str() == "cam4");
        source.unwrap().signal = signal;
        face_of("cam4", state).caption.unwrap()
    };
    let lost = Caption::Lost("Cam 4 · bez signálu".into());
    assert_eq!(signal(&mut state, Signal::Lost), lost);
    assert_eq!(
        face_of("cam5", &state).caption,
        Some(Caption::Name("Cam 5".into()))
    );
    for other in [Signal::Ok, Signal::Late, Signal::Off] {
        assert_eq!(signal(&mut state, other), Caption::Name("Cam 4".into()));
    }
}

#[test]
fn a_source_nobody_knows_is_called_by_its_id() {
    let face = face_of("cam12", &state());
    assert_eq!(face.caption, Some(Caption::Name("cam12".into())));
}

#[test]
fn only_the_frame_lies_over_a_picture() {
    let (x, y, width, height) = FIELD;
    let (right, bottom) = (x + width - 1, y + height - 1);
    // 0.18 and 0.3 hundredths of the width.
    for (mark, colour, thickness) in [
        (None, BLACK, 2),
        (Some(Mark::Preview), GREEN, 3),
        (Some(Mark::Program), RED, 3),
    ] {
        let painted = painted(Fill::Picture, mark, None);
        assert_eq!(
            painted.bounds(|p| p != NOTHING),
            Some([x, y, right, bottom])
        );
        for i in 0..thickness {
            let middle = (x + width / 2, y + height / 2);
            assert_eq!(painted.at(x + i, middle.1), colour);
            assert_eq!(painted.at(right - i, middle.1), colour);
            assert_eq!(painted.at(middle.0, y + i), colour);
            assert_eq!(painted.at(middle.0, bottom - i), colour);
        }
        let inside = (x + thickness..=right - thickness)
            .flat_map(|x| (y + thickness..=bottom - thickness).map(move |y| (x, y)));
        for (x, y) in inside {
            assert_eq!(painted.at(x, y), NOTHING, "{mark:?} at {x} {y}");
        }
    }
}

#[test]
fn a_field_without_a_picture_hides_what_is_under_it() {
    for fill in [Fill::Missing, Fill::Unseen, Fill::Free] {
        let painted = painted(fill, None, None);
        let (x, y, width, height) = FIELD;
        let wanted = Some([x, y, x + width - 1, y + height - 1]);
        assert_eq!(painted.bounds(|p| p != NOTHING), wanted);
        let covered = (0..height).flat_map(|b| (0..width).map(move |a| (x + a, y + b)));
        assert!(covered.into_iter().all(|(x, y)| painted.at(x, y)[3] == 255));
    }
    // It says so in the middle.
    let missing = painted(Fill::Missing, None, None);
    let [left, top, right, bottom] = missing.bounds(|p| p[0] > 0x60).unwrap();
    assert!(right - left > 40 && bottom - top > 5);
    assert!((left + right).abs_diff(2 * 400) <= 3, "{left} to {right}");
    assert!((top + bottom).abs_diff(2 * 200) <= 6, "{top} to {bottom}");
    // The stripes: 7 pixels of one colour, then 7 of the other.
    let stripes: Vec<_> = (0..21).map(|i| missing.at(200 + 11 + i, 100 + 3)).collect();
    assert_ne!(stripes[0], stripes[7]);
    for (i, stripe) in stripes.iter().enumerate() {
        assert_eq!(*stripe, stripes[i / 7 % 2 * 7], "{i}");
    }
    // Nobody says that there is no picture when only this program does not see it.
    for fill in [Fill::Free, Fill::Unseen] {
        let quiet = painted(fill, None, None);
        assert_eq!(quiet.at(400, 200), [0x05, 0x05, 0x08, 255]);
        assert_eq!(quiet.bounds(|p| p[0] > 0x60), None);
    }
}

#[test]
fn a_name_stands_in_the_middle_of_the_lower_edge() {
    let name = |text: &str| painted(Fill::Picture, None, Some(Caption::Name(text.into())));
    let shade = |painted: &Painted| painted.bounds(|p| p == [0, 0, 0, 0x99]).unwrap();
    let short = name("Cam 1");
    let [left, top, right, bottom] = shade(&short);
    assert!(
        (left + right + 1).abs_diff(2 * 400) <= 1,
        "{left} to {right}"
    );
    // A line of 13 pixels, 5 % of the height above the edge.
    assert_eq!((top, bottom), (300 - 10 - 13, 300 - 10 - 1));
    let [text_left, text_top, text_right, text_bottom] =
        short.bounds(|p| p[0] > 0xa0 && p[3] > 0x99).unwrap();
    assert!((text_left - left).abs_diff(right - text_right) <= 2);
    assert!(
        text_top > top && text_bottom < bottom,
        "{text_top} to {text_bottom}"
    );

    let [longer_left, .., longer_right, _] = shade(&name("Moderatori"));
    assert!(longer_right - longer_left > right - left + 20);

    let lost = painted(Fill::Picture, None, Some(Caption::Lost("Cam 1".into())));
    assert!(lost.bounds(|p| p == ORANGE).is_some());
    assert!(short.bounds(|p| p == ORANGE).is_none());
}

#[test]
fn a_name_that_is_too_long_stays_in_its_field() {
    let name = |text: &str| painted(Fill::Picture, None, Some(Caption::Name(text.into())));
    // One more of these letters needs less than 3 pixels.
    let painted = name(&"i".repeat(300));
    let [left, _, right, _] = painted.bounds(|p| p == [0, 0, 0, 0x99]).unwrap();
    // Free of the frame of 3 pixels on both sides, and it uses the place there is.
    let width = right + 1 - left;
    assert!((391..=394).contains(&width), "{left} to {right}");
}

#[test]
fn a_tag_that_is_too_long_stays_in_its_field() {
    let text = Caption::Tag("i".repeat(300));
    let painted = painted(Fill::Picture, Some(Mark::Program), Some(text));
    let [left, _, right, _] = painted.bounds(|p| p[2] > 0x80).unwrap();
    // 6.9 pixels on both sides are free.
    assert!((206..=211).contains(&left), "{left}");
    assert!((587..=593).contains(&right), "{right}");
}

#[test]
fn a_tag_has_the_colour_of_its_frame() {
    let tag = |mark| {
        painted(
            Fill::Picture,
            Some(mark),
            Some(Caption::Tag("PROGRAM · 5".into())),
        )
    };
    for (mark, colour, letters) in [
        (Mark::Program, RED, [255; 4]),
        (Mark::Preview, GREEN, [7, 7, 12, 255]),
    ] {
        let painted = tag(mark);
        // A thin frame, so that it does not hide more of the big picture.
        assert_eq!(painted.at(201, 200), colour);
        assert_eq!(painted.at(202, 200), NOTHING);
        // 11.5 pixels high letters on 1.55 of that.
        assert_eq!(painted.at(204, 100 + 17), colour);
        assert_eq!(painted.at(204, 100 + 18), NOTHING);
        let [left, top, right, bottom] = painted.bounds(|p| p == letters).unwrap();
        assert!((206..212).contains(&left), "{left}");
        assert!(top > 102 && bottom < 116, "{top} to {bottom}");
        assert_eq!(painted.at(right + 6, 110), colour);
        assert_eq!(painted.at(right + 12, 110), NOTHING);
    }
}

#[test]
fn letters_of_slovak_are_in_the_fonts() {
    // A letter that a font lacks looks like any other letter it lacks.
    for caption in [Caption::Tag, Caption::Name] {
        let painted = |c: char| painted(Fill::Free, None, Some(caption(c.into()))).0;
        let missing = painted('\u{10FFFF}');
        for c in "áäčďéíĺľňóôŕšťúýžÁÄČĎÉÍĹĽŇÓÔŔŠŤÚÝŽ·…".chars()
        {
            assert!(painted(c) != missing, "{c}");
        }
    }
}

#[test]
fn a_view_of_another_size_looks_the_same() {
    let caption = |text: &str| Caption::Name(text.into());
    let tag = Caption::Tag("PROGRAM · Cam 1".into());
    // What to look at: the frame, the tag, the name, the text in an empty field.
    type Is = fn([u8; 4]) -> bool;
    let faces: [(_, _, Is); 4] = [
        (Fill::Picture, None, |p| p == RED),
        (Fill::Picture, Some(tag), |p| p == [255; 4]),
        (Fill::Picture, Some(caption("Moderatori")), |p| p[2] > 0x80),
        (Fill::Missing, None, |p| p[0] > 0x80 && p[1] > 0x50),
    ];
    for (fill, caption, is) in faces {
        // The width and the height of it, and where it starts, in a view that is `scale` times 100 wide.
        let measure = |scale: u32| {
            let face = Face {
                spot: spot(0, 0, 50 * scale, 30 * scale, None),
                fill,
                mark: Some(Mark::Program),
                caption: caption.clone(),
            };
            let (width, height) = (100 * scale, 60 * scale);
            let pixels = paint(width, height, &[face]);
            let all = pixels.chunks(4).enumerate();
            let found = all.filter(|(_, p)| is((*p).try_into().unwrap()));
            let places = found.map(|(i, _)| (i as u32 % width, i as u32 / width));
            let [left, right, top, bottom] = places
                .fold([u32::MAX, 0, u32::MAX, 0], |[l, r, t, b], (x, y)| {
                    [l.min(x), r.max(x), t.min(y), b.max(y)]
                });
            [left, right + 1, top, bottom + 1].map(|at| f64::from(at) / f64::from(scale))
        };
        let (small, big) = (measure(8), measure(40));
        for (small, big) in small.into_iter().zip(big) {
            // A pixel and a half of the small one.
            assert!(
                (small - big).abs() < 1.5 / 8.0,
                "{caption:?}: {small} and {big}"
            );
        }
    }
    // Never thinner than a pixel.
    let face = Face {
        spot: spot(0, 0, 50, 30, None),
        fill: Fill::Picture,
        mark: Some(Mark::Program),
        caption: None,
    };
    let pixels = paint(100, 60, &[face]);
    assert_eq!(pixels[15 * 100 * 4..][..8], [RED, NOTHING].concat());
}

#[test]
fn a_field_smaller_than_its_name_still_works() {
    let faces = [(1, 1), (3, 2), (12, 5), (40, 9)].map(|(width, height)| Face {
        spot: spot(990 - width, 590 - height, width, height, None),
        fill: Fill::Missing,
        mark: Some(Mark::Program),
        caption: Some(Caption::Name("Camera info".into())),
    });
    let painted = Painted(paint(WIDTH, HEIGHT, &faces));
    let bounds = painted.bounds(|p| p != NOTHING);
    assert_eq!(bounds, Some([950, 581, 989, 589]));
}
