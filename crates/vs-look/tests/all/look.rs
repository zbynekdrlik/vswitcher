//! What the operator sees in and around the fields.

use vs_api::{
    Area, CgPhase, ChannelLevel, FalseColor, Field, Layout, Level, Live, Lut, OnStream, SceneItem,
    Signal, SourceId, State, ViewId,
};
use vs_core::Switcher;
use vs_level::Hearing;
use vs_look::{
    Caption, FALSE_COLOURS, Face, Fill, Mark, Meter, Plate, SmallMeter, Spot, bare, faces,
    is_layer, paint, scale, spots, spots_now,
};

const RED: [u8; 4] = [0xff, 0x3b, 0x30, 255];
const GREEN: [u8; 4] = [0x36, 0xd6, 0x7a, 255];
const ORANGE: [u8; 4] = [0xf5, 0xa6, 0x23, 255];
const GREY: [u8; 4] = [0x5a, 0x5a, 0x6e, 255];
const WHITE: [u8; 4] = [255; 4];
const DARK: [u8; 4] = [7, 7, 12, 255];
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
        is_alone: false,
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
    Painted(paint(ViewId::Multiview, WIDTH, HEIGHT, &[face]))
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
    let first = Spot {
        is_alone: true,
        ..spot(0, 0, 1280, 720, Some("preview"))
    };
    assert_eq!(spots[0], first);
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
    assert_eq!(shown.len(), 2 + 13 + 1);
    let (preview, program) = (Some(Mark::Preview), Some(Mark::Program));
    assert_eq!(shown[0], (Fill::Picture, preview, tag("NÁHĽAD · Cam 2")));
    assert_eq!(shown[1], (Fill::Picture, program, tag("PROGRAM · Cam 1")));
    assert_eq!(shown[2], (Fill::Picture, program, name("Cam 1")));
    assert_eq!(shown[3], (Fill::Picture, preview, name("Cam 2")));
    assert_eq!(shown[4], (Fill::Picture, None, name("Cam 3")));
    assert_eq!(shown[5], (Fill::Missing, None, name("Cam 4")));
    assert_eq!(shown[6], (Fill::Missing, None, name("Camera info")));
    assert_eq!(shown[13], (Fill::Missing, None, name("CG Presenter")));
    assert_eq!(shown[14], (Fill::Missing, None, name("CG SP-program")));
    // How vswitcher keeps up is one panel in the five that are left of the last row. It is laid over them.
    assert_eq!(shown[15], (Fill::Free, None, None));
    let panel = &faces[15].spot;
    assert_eq!(panel, &spots[15]);
    assert_eq!((panel.x, panel.x + panel.width), (426, 2560));
    assert_eq!((panel.y, panel.height), (1200, 240));
}

#[test]
fn neighbours_with_the_status_in_a_row_are_one() {
    let fields = |fields: &[&str], cols| {
        let area = Area {
            x: 10,
            y: 0,
            width: 100 * cols,
            height: 100,
            cols,
            rows: fields.len() as u32 / cols,
            fields: fields.iter().map(|id| Field::of(id)).collect(),
        };
        let spots = spots(&Layout {
            width: 1000,
            height: 100,
            areas: vec![area],
        });
        let spots = spots.iter();
        spots.map(|s| (s.x, s.y, s.width)).collect::<Vec<_>>()
    };
    let row = fields(&["status", "status", "cam1", "cam1", "status"], 5);
    assert_eq!(
        row,
        [(10, 0, 200), (210, 0, 100), (310, 0, 100), (410, 0, 100)]
    );
    // The end of a row and the beginning of the next one are no neighbours.
    let rows = fields(&["cam1", "status", "status", "cam1"], 2);
    assert_eq!(
        rows,
        [(10, 0, 100), (110, 0, 100), (10, 50, 100), (110, 50, 100)]
    );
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

fn put(state: &mut State, scene: &str, items: &[&str]) {
    let items = items.iter().map(|id| SceneItem::on(*id)).collect();
    state.scenes.insert(scene.into(), items);
}

fn turn(state: &mut State, layer: &str, phase: CgPhase) {
    state.cg.get_mut(&layer.into()).unwrap().state = phase;
}

#[test]
fn a_layer_of_cg_is_marked_as_long_as_it_is_seen_in_the_program() {
    let mut state = state();
    state.preview = "presenter".into();
    for (phase, mark) in [
        (CgPhase::Off, Some(Mark::Preview)),
        (CgPhase::FadingIn, Some(Mark::Program)),
        (CgPhase::On, Some(Mark::Program)),
        (CgPhase::FadingOut, Some(Mark::Program)),
        (CgPhase::Unknown, Some(Mark::Preview)),
    ] {
        turn(&mut state, "presenter", phase);
        assert_eq!(mark_of("presenter", &state), mark, "{phase:?}");
        assert_eq!(mark_of("sp-program", &state), None, "{phase:?}");
    }
}

/// CG can be on, and the scene of the program shows none of it.
#[test]
fn a_layer_of_cg_that_the_program_does_not_show_is_not_marked() {
    let mut state = state();
    turn(&mut state, "presenter", CgPhase::On);
    let seen = |state: &State| mark_of("presenter", state) == Some(Mark::Program);
    assert!(seen(&state));
    state.program = "moderatori".into();
    put(&mut state, "moderatori", &["cam3", "moderatori-page"]);
    assert!(!seen(&state), "it is not in the scene");
    put(&mut state, "moderatori", &["cg", "cam3"]);
    assert!(!seen(&state), "it is under the camera");
    put(&mut state, "moderatori", &["cam3", "cg", "moderatori-page"]);
    assert!(seen(&state));
    let off = |id: &str| SceneItem {
        on: false,
        ..SceneItem::on(id)
    };
    let mut only = |items| {
        state.scenes.insert("moderatori".into(), items);
        seen(&state)
    };
    let (camera, cg) = (SceneItem::on("cam3"), SceneItem::on("cg"));
    let is_seen = only(vec![camera.clone(), off("cg")]);
    assert!(!is_seen, "it is switched off in the scene");
    let is_seen = only(vec![camera, cg, off("cam4")]);
    assert!(is_seen, "the camera over it is switched off");
    // Something of the scene before is still seen.
    put(&mut state, "moderatori", &["cam3"]);
    state.transition.from = Some("cam2".into());
    assert!(seen(&state));
    // A source without a scene of its own is seen with CG over it.
    state.transition.from = None;
    state.program = "sp-program".into();
    assert!(seen(&state));
}

#[test]
fn a_layer_of_cg_says_so_unless_it_has_a_scene_of_its_own() {
    let mut state = state();
    let name = |id: &str, state: &State| match face_of(id, state).caption {
        Some(Caption::Name(name) | Caption::Lost(name)) => name,
        other => panic!("{other:?}"),
    };
    assert!(is_layer(&"presenter".into(), &state));
    assert_eq!(name("presenter", &state), "CG Presenter");
    assert_eq!(name("bible", &state), "Bible");
    // One that people cut to lies in CG as well.
    put(&mut state, "cg", &["sp-program", "presenter", "bible"]);
    assert!(!is_layer(&"bible".into(), &state));
    assert_eq!(name("bible", &state), "Bible");
    // And one that was taken out of CG is a source like any other.
    put(&mut state, "cg", &["presenter"]);
    assert!(!is_layer(&"sp-program".into(), &state));
    assert_eq!(name("sp-program", &state), "SP-program");
    let source = state
        .sources
        .iter_mut()
        .find(|s| s.id == "presenter".into());
    source.unwrap().signal = Signal::Lost;
    assert_eq!(name("presenter", &state), "CG Presenter · bez signálu");
}

const LIVES: [Live; 3] = [Live::Yes, Live::No, Live::Unknown];

/// The same strih, on which `source` is the stream.
fn with_stream(source: &str, live: Live) -> State {
    let source = source.into();
    State {
        stream: Some(OnStream { source, live }),
        ..state()
    }
}

#[test]
fn the_field_of_the_stream_says_whether_it_is_live() {
    let words = LIVES.map(|live| {
        // Without the stream it would be `CG SP-program`.
        let state = with_stream("sp-program", live);
        assert_eq!(
            face_of("cam1", &state).caption,
            Some(Caption::Name("Cam 1".into()))
        );
        match face_of("sp-program", &state).caption {
            Some(Caption::Stream(said, text)) if said == live => text,
            other => panic!("{live:?}: {other:?}"),
        }
    });
    assert_eq!(words, ["LIVE", "VÝSTUP STREAMU", "VÝSTUP STREAMU · LIVE?"]);
}

#[test]
fn the_field_of_the_stream_says_also_what_every_other_says() {
    let mut state = with_stream("sp-program", Live::Yes);
    let in_false_colour = Spot {
        false_color: FalseColor::Arri,
        ..spot(0, 0, 10, 10, Some("sp-program"))
    };
    let caption = |state: &State| {
        let faces = faces(std::slice::from_ref(&in_false_colour), state, |_| {
            Fill::Picture
        });
        faces[0].caption.clone().unwrap()
    };
    let live = |text: &str| Caption::Stream(Live::Yes, text.into());
    assert_eq!(caption(&state), live("LIVE · FC"));
    // Its picture stands still, but the people may see another one.
    let source = state
        .sources
        .iter_mut()
        .find(|s| s.id.as_str() == "sp-program");
    source.unwrap().signal = Signal::Lost;
    assert_eq!(caption(&state), live("LIVE · FC · bez signálu"));
}

/// The big fields of the preview and the program say what is in them. A page alone in its area says itself what it is,
/// but not whether it is live.
#[test]
fn the_stream_is_told_in_a_big_field_too() {
    let mut state = with_stream("bible", Live::No);
    state.preview = "bible".into();
    let alone = ["preview", "bible", "ableset"].map(|source| Spot {
        is_alone: true,
        ..spot(0, 0, 10, 10, Some(source))
    });
    let captions = faces(&alone, &state, |_| Fill::Picture).into_iter();
    let captions: Vec<_> = captions.map(|face| face.caption).collect();
    let wanted = [
        Some(Caption::Tag("NÁHĽAD · Bible".into())),
        Some(Caption::Stream(Live::No, "VÝSTUP STREAMU".into())),
        None,
    ];
    assert_eq!(captions, wanted);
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
fn the_name_in_a_low_field_leaves_the_frame_whole() {
    let face = Face {
        spot: spot(100, 100, 80, 40, None),
        fill: Fill::Picture,
        mark: Some(Mark::Program),
        caption: Some(Caption::Name("Cam 1".into())),
    };
    let painted = Painted(paint(ViewId::Multiview, WIDTH, HEIGHT, &[face]));
    for y in 137..140 {
        assert!((100..180).all(|x| painted.at(x, y) == RED), "{y}");
    }
    // And it is not higher than that.
    let [.., bottom] = painted.bounds(|p| p == [0, 0, 0, 0x99]).unwrap();
    assert_eq!(bottom, 136);
}

/// In a field of 384x216 in the multiview of 2560x1440, as it lies over the program.
#[test]
fn the_stream_has_a_frame_and_a_small_tag_that_say_whether_it_is_live() {
    const SIZE: (usize, usize) = (384, 216);
    let picture = |caption: Caption, mark: Option<Mark>| {
        let face = Face {
            spot: spot(2076, 496, 384, 216, Some("sp-program")),
            fill: Fill::Picture,
            mark,
            caption: Some(caption),
        };
        let whole = paint(ViewId::Multiview, 2560, 1440, &[face]);
        let rows = whole.as_chunks::<4>().0.chunks(2560);
        // Its rows, only as wide as the field.
        let rows = rows.skip(496).take(SIZE.1);
        rows.map(|row| row[2076..2076 + SIZE.0].to_vec())
            .collect::<Vec<_>>()
    };
    /// How high the letters of this colour are.
    fn height(picture: &[Vec<[u8; 4]>], letters: [u8; 4]) -> usize {
        let has = |row: &&Vec<[u8; 4]>| row.contains(&letters);
        picture.iter().filter(has).count()
    }
    let program = picture(Caption::Tag("LIVE".into()), Some(Mark::Program));
    for (live, text, ground, letters) in [
        (Live::Yes, "LIVE", RED, WHITE),
        (Live::No, "VÝSTUP STREAMU", GREY, WHITE),
        (Live::Unknown, "VÝSTUP STREAMU · LIVE?", ORANGE, DARK),
    ] {
        // Also when the stream itself is in program: red would say that we are live.
        for mark in [None, Some(Mark::Program), Some(Mark::Preview)] {
            let picture = picture(Caption::Stream(live, text.into()), mark);
            // The frame has 8 pixels, and below the tag there is nothing but the frame.
            for (y, row) in picture.iter().enumerate().skip(40) {
                for (x, pixel) in row.iter().enumerate() {
                    let is_frame = x < 8 || x >= SIZE.0 - 8 || y >= SIZE.1 - 8;
                    let wanted = if is_frame { ground } else { NOTHING };
                    assert_eq!(*pixel, wanted, "{text} at {x} {y}");
                }
            }
            assert!(picture[0].iter().all(|pixel| *pixel == ground), "{text}");
        }
        let picture = picture(Caption::Stream(live, text.into()), None);
        // The tag is in the corner and ends before the picture does.
        let tag = picture[20].iter().take_while(|p| **p != NOTHING).count();
        assert!((40..SIZE.0 * 2 / 3).contains(&tag), "{text}: {tag}");
        assert_eq!(picture[30][tag / 2], ground);
        assert_eq!(picture[40][tag / 2], NOTHING);
        assert!(height(&picture, letters) >= 14, "{text}");
    }
    // The frame lies under the letters: what is over the Y stays, though its edges are not wholly white.
    let first = |text: &str| {
        let picture = picture(Caption::Stream(Live::No, text.into()), None);
        let is_bright = |pixel: &[u8; 4]| pixel[0] > 0xa0;
        picture.iter().position(|row| row.iter().any(is_bright))
    };
    let (with, without) = (first("VÝSTUP").unwrap(), first("VYSTUP").unwrap());
    assert!(with + 4 <= without, "{with} and {without}");
    // Smaller than what is said of the program, and still read.
    let live = picture(Caption::Stream(Live::Yes, "LIVE".into()), None);
    let (small, large) = (height(&live, WHITE), height(&program, WHITE));
    assert!(small >= 14 && small < large, "{small} and {large}");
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
        for c in "áäčďéíĺľňóôŕšťúýžÁÄČĎÉÍĹĽŇÓÔŔŠŤÚÝŽ·…−–".chars()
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
            let pixels = paint(ViewId::Multiview, width, height, &[face]);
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
    let pixels = paint(ViewId::Multiview, 100, 60, &[face]);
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
    let painted = Painted(paint(ViewId::Multiview, WIDTH, HEIGHT, &faces));
    let bounds = painted.bounds(|p| p != NOTHING);
    assert_eq!(bounds, Some([950, 581, 989, 589]));
}

/// How bright a level is, as the meters of a camera say it, in percent.
fn percent(level: usize) -> f64 {
    ((level as f64 - 16.0) / 219.0 * 100.0).clamp(0.0, 100.0)
}

/// The colours of the mockup with their bounds: from the first number to below the second one.
fn every_level(of: FalseColor, bands: &[(f64, f64, [u8; 3])]) {
    let scale = scale(&of).unwrap();
    for (level, colour) in scale.into_iter().enumerate() {
        let percent = percent(level);
        let band = (bands.iter()).find(|(from, to, _)| (*from..*to).contains(&percent));
        match band {
            Some((.., wanted)) => assert_eq!(colour, *wanted, "{of:?}, level {level}"),
            None => {
                let [red, green, blue] = colour;
                assert!(red == green && green == blue, "{of:?}, level {level}");
                assert!((f64::from(red) - percent * 2.55).abs() < 1.0, "{level}");
            }
        }
    }
}

#[test]
fn the_bands_of_false_colour_are_where_they_were_agreed() {
    const PURPLE: [u8; 3] = [0x7a, 0x2f, 0xb5];
    const BLUE: [u8; 3] = [0x24, 0x56, 0xd9];
    const GREEN: [u8; 3] = [0x2f, 0xae, 0x4e];
    const PINK: [u8; 3] = [0xf0, 0x8f, 0xb4];
    const YELLOW: [u8; 3] = [0xf2, 0xd9, 0x1f];
    const RED: [u8; 3] = [0xe8, 0x26, 0x1c];
    // "0 to 4 %" ends where 5 % begins.
    let red_video = [
        (0.0, 5.0, PURPLE),
        (5.0, 6.0, BLUE),
        (10.0, 13.0, [0x1f, 0xa7, 0xa7]),
        (41.0, 49.0, GREEN),
        (61.0, 71.0, PINK),
        (92.0, 94.0, [0xef, 0xe3, 0xa0]),
        (94.0, 96.0, YELLOW),
        (96.0, 99.0, [0xf2, 0x8c, 0x1f]),
        (99.0, 101.0, RED),
    ];
    every_level(FalseColor::RedVideo, &red_video);
    let arri = [
        (0.0, 2.5, PURPLE),
        (2.5, 4.0, BLUE),
        (38.0, 42.0, GREEN),
        (52.0, 56.0, PINK),
        (97.0, 99.0, YELLOW),
        (99.0, 101.0, RED),
    ];
    every_level(FalseColor::Arri, &arri);
    assert_eq!(scale(&FalseColor::Off), None);
    assert_eq!(scale(&FalseColor::Unknown), None);
    assert_eq!(scale(&FalseColor::Lut("night".into())), None);
}

#[test]
fn the_spectrum_goes_from_purple_to_red() {
    let scale = scale(&FalseColor::Spectrum).unwrap();
    // From the table in the mockup: the step of half a percent, and red, green and blue there.
    for (step, wanted) in [
        (0, [0.250, 0.036, 0.356]),
        (20, [0.167, 0.060, 0.596]),
        (50, [0.095, 0.524, 0.950]),
        (70, [0.095, 0.924, 0.950]),
        (100, [0.095, 0.950, 0.376]),
        (150, [0.815, 0.950, 0.095]),
        (180, [0.950, 0.485, 0.095]),
        (199, [0.950, 0.105, 0.095]),
    ] {
        // The middle of the step.
        let level = 16.0 + (f64::from(step) + 0.5) / 200.0 * 219.0;
        let colour = scale[level.round() as usize];
        for (got, wanted) in colour.into_iter().zip(wanted) {
            let off = (f64::from(got) - wanted * 255.0).abs();
            assert!(off < 5.0, "step {step}: {colour:?}");
        }
    }
    // Below black and above white it stays.
    assert_eq!(scale[0], scale[16]);
    assert_eq!(scale[255], scale[235]);
    assert_ne!(scale[17], scale[16]);
}

#[test]
fn the_shading_view_says_what_is_in_false_colour() {
    let mut state = state();
    state.grading.source = "cam3".into();
    let layout = state.views.get_mut(&ViewId::Shading).unwrap();
    layout.areas[2].fields[1].false_color = FalseColor::Arri;
    let captions = |state: &State| -> Vec<_> {
        let faces = faces(&spots_now(ViewId::Shading, state), state, |_| Fill::Picture);
        faces.into_iter().map(|f| (f.mark, f.caption)).collect()
    };
    let shown = captions(&state);
    let tag = |text: &str| (None, Some(Caption::Tag(text.into())));
    assert_eq!(shown[0], tag("GRADING · Cam 3"));
    assert_eq!(shown[1], tag("GRADING · Cam 3 · FC RED Video"));
    let name = |mark, text: &str| (mark, Some(Caption::Name(text.into())));
    let (preview, program) = (Some(Mark::Preview), Some(Mark::Program));
    assert_eq!(shown[2], name(program, "Cam 1"));
    assert_eq!(shown[3], name(preview, "Cam 2 · FC"));
    assert_eq!(shown[5], name(program, "PGM"));
    assert_eq!(shown[14], name(None, "Grading"));

    state.grading.source = "program".into();
    let layout = state.views.get_mut(&ViewId::Shading).unwrap();
    layout.areas[0].fields[0].false_color = FalseColor::Spectrum;
    layout.areas[1].fields[0].false_color = FalseColor::Arri;
    layout.areas[2].fields[0].source = Some("preview".into());
    let shown = captions(&state);
    assert_eq!(shown[0], tag("GRADING · PGM · FC Spektrum"));
    assert_eq!(shown[1], tag("GRADING · PGM · FC ARRI"));
    assert_eq!(shown[2], name(preview, "PVW"));

    state.luts = ["day", "night"]
        .map(|id| Lut {
            id: id.into(),
            name: format!("The {id}"),
            points: 33,
        })
        .into();
    let layout = state.views.get_mut(&ViewId::Shading).unwrap();
    layout.areas[0].fields[0].false_color = FalseColor::Lut("night".into());
    layout.areas[1].fields[0].false_color = FalseColor::Lut("gone".into());
    layout.areas[2].fields[0].false_color = FalseColor::Lut("day".into());
    let shown = captions(&state);
    assert_eq!(shown[0], tag("GRADING · PGM · LUT The night"));
    assert_eq!(shown[1], tag("GRADING · PGM · LUT gone"));
    assert_eq!(shown[2], name(preview, "PVW · LUT"));
}

#[test]
fn a_big_field_in_false_colour_has_a_legend() {
    let painted = |false_color, fill, width, height| {
        let face = Face {
            spot: Spot {
                false_color,
                ..spot(200, 100, width, height, None)
            },
            fill,
            mark: None,
            caption: Some(Caption::Tag("G".into())),
        };
        Painted(paint(ViewId::Multiview, WIDTH, HEIGHT, &[face]))
    };
    let first = [0x7a, 0x2f, 0xb5, 255];
    for (of, count) in [(FalseColor::RedVideo, 9), (FalseColor::Arri, 6)] {
        let painted = painted(of, Fill::Picture, 400, 200);
        // Each colour is 15 x 9 pixels, 10 from the edges of the field.
        let (left, top) = (600 - 10 - count * 15, 300 - 10 - 9);
        let purple = painted.bounds(|p| p == first);
        assert_eq!(purple, Some([left, top, left + 14, top + 8]));
        let red = painted.bounds(|p| p == [0xe8, 0x26, 0x1c, 255]);
        assert_eq!(red, Some([575, top, 589, top + 8]));
    }
    let spectrum = painted(FalseColor::Spectrum, Fill::Picture, 400, 200);
    let colours: Vec<_> = (0..10).map(|n| spectrum.at(447 + n * 15, 285)).collect();
    assert_eq!(spectrum.at(439, 285), NOTHING);
    // Purple, then blue, green and red.
    assert!(colours[0][2] > colours[0][0] && colours[0][0] > colours[0][1]);
    assert!(colours[4][1] > 0xe0 && colours[4][0] < 0x20);
    assert!(colours[9][0] > 0xe0 && colours[9][2] < 0x20);
    assert!(colours.windows(2).all(|two| two[0] != two[1]));

    for (of, fill, width, height) in [
        (FalseColor::Off, Fill::Picture, 400, 200),
        (FalseColor::Lut("night".into()), Fill::Picture, 400, 200),
        (FalseColor::Arri, Fill::Missing, 400, 200),
        // 6 colours and the room beside them.
        (FalseColor::Arri, Fill::Picture, 109, 200),
        (FalseColor::Arri, Fill::Picture, 400, 28),
    ] {
        let painted = painted(of.clone(), fill, width, height);
        assert_eq!(painted.bounds(|p| p == first), None, "{of:?} {width}");
    }
    for (width, height) in [(110, 200), (400, 29)] {
        let painted = painted(FalseColor::Arri, Fill::Picture, width, height);
        assert!(painted.bounds(|p| p == first).is_some(), "{width} {height}");
    }
}

#[test]
fn nothing_is_over_the_large_picture_for_shading() {
    let mut state = state();
    let big = |state: &State, fill: Fill| {
        let spots = spots_now(ViewId::ShadingBig, state);
        // Camera 1 is in program, and shading looks at the program.
        let seen = |id: &SourceId| match id.as_str() {
            "grading" | "program" => Some("cam1".into()),
            "preview" => Some("cam2".into()),
            "nothing" => None,
            _ => Some(id.clone()),
        };
        bare(faces(&spots, state, |_| fill), state, seen)
    };
    let painted = |faces: &[Face]| Painted(paint(ViewId::ShadingBig, WIDTH, HEIGHT, faces));
    let show = |state: &mut State, source: &str| {
        let layout = state.views.get_mut(&ViewId::ShadingBig).unwrap();
        let field = Field {
            false_color: FalseColor::Arri,
            ..Field::of(source)
        };
        let area = &mut layout.areas[0];
        (area.width, area.height) = (WIDTH, HEIGHT);
        area.fields = vec![field];
    };
    for source in ["grading", "program", "preview", "cam1", "cam2", "cam3"] {
        show(&mut state, source);
        let faces = big(&state, Fill::Picture);
        assert_eq!((faces[0].mark, &faces[0].caption), (None, &None));
        assert_eq!(faces[0].spot.false_color, FalseColor::Arri);
        assert_eq!(painted(&faces).bounds(|p| p != [0; 4]), None, "{source}");
        let faces = big(&state, Fill::Missing);
        let words = painted(&faces).bounds(|p| p == ORANGE);
        assert!(words.is_some(), "{source}");
    }

    let camera = |s: &&mut vs_api::Source| s.id.as_str() == "cam1";
    state.sources.iter_mut().find(camera).unwrap().signal = Signal::Lost;
    let words = Some(Caption::Lost("Cam 1 · bez signálu".into()));
    for source in ["grading", "program", "cam1"] {
        show(&mut state, source);
        let faces = big(&state, Fill::Picture);
        assert_eq!(faces[0].caption, words, "{source}");
        assert!(painted(&faces).bounds(|p| p != [0; 4]).is_some());
    }
    for source in ["preview", "cam2", "nothing"] {
        show(&mut state, source);
        assert_eq!(big(&state, Fill::Picture)[0].caption, None, "{source}");
    }
    let layout = state.views.get_mut(&ViewId::ShadingBig).unwrap();
    layout.areas[0].fields = vec![Field::default()];
    assert_eq!(big(&state, Fill::Picture)[0].caption, None);
}

#[test]
fn a_tag_without_a_frame_of_its_own_is_dark() {
    let painted = painted(Fill::Picture, None, Some(Caption::Tag("GRADING".into())));
    let veil = painted.bounds(|p| p[3] == 0xcc && p[0] < 0x20).unwrap();
    assert_eq!(veil[1], 102, "under the frame");
    assert!(painted.bounds(|p| p[0] > 0xc0).is_some(), "light letters");
}

#[test]
fn the_cameramen_have_big_letters_and_pages_without_a_name() {
    let mut state = state();
    let crew = |state: &State, fill: Fill| {
        let faces = faces(&spots_now(ViewId::Crew, state), state, |_| fill);
        faces.into_iter().map(|f| f.caption).collect::<Vec<_>>()
    };
    let name = |text: &str| Some(Caption::Name(text.into()));
    let shown = crew(&state, Fill::Picture);
    assert_eq!(shown[0], Some(Caption::Tag("NÁHĽAD · Cam 2".into())));
    assert_eq!(shown[2..], [None, None]);
    // Without its picture nobody would know what is missing.
    let shown = crew(&state, Fill::Missing);
    assert_eq!(shown[2..], [name("Camera info"), name("Ableset")]);

    // One that stands still has its last picture, and says that it does.
    let ableset = |s: &&mut vs_api::Source| s.id.as_str() == "ableset";
    let ableset = state.sources.iter_mut().find(ableset).unwrap();
    ableset.signal = Signal::Lost;
    let lost = Some(Caption::Lost("Ableset · bez signálu".into()));
    assert_eq!(crew(&state, Fill::Picture)[2..], [None, lost]);

    state.crew.cam4 = true;
    let shown = crew(&state, Fill::Picture);
    assert_eq!(shown[2..], [None, name("Cam 4")]);
    let multiview = spots_now(ViewId::Multiview, &state);
    assert_eq!(multiview, spots(&state.views[&ViewId::Multiview]));

    let height = |view, caption: Caption, colour: [u8; 4]| {
        let face = Face {
            spot: spot(200, 100, 700, 400, None),
            fill: Fill::Picture,
            mark: Some(Mark::Program),
            caption: Some(caption),
        };
        let painted = Painted(paint(view, WIDTH, HEIGHT, &[face]));
        let [_, top, _, bottom] = painted.bounds(|p| p == colour).unwrap();
        bottom + 1 - top
    };
    let shade = [0, 0, 0, 0x99];
    let name = || Caption::Name("Cam 4".into());
    assert_eq!(height(ViewId::Multiview, name(), shade), 13);
    assert_eq!(height(ViewId::Crew, name(), shade), 28);
    let tag = || Caption::Tag("H".into());
    let (small, big) = (
        height(ViewId::Multiview, tag(), [255; 4]),
        height(ViewId::Crew, tag(), [255; 4]),
    );
    assert!(big > 3 * small / 2, "{small} and {big}");
}

#[test]
fn every_type_of_false_colour_has_a_scale() {
    for of in FALSE_COLOURS {
        let scale = scale(&of).unwrap();
        assert_ne!(scale[16], scale[126], "{of:?}");
    }
}

fn channel(peak_db: f64) -> ChannelLevel {
    ChannelLevel {
        peak_db,
        held_db: peak_db,
    }
}

const LEVEL: Level = Level {
    channels: [
        ChannelLevel {
            peak_db: -30.0,
            held_db: -30.0,
        },
        ChannelLevel {
            peak_db: -45.0,
            held_db: -45.0,
        },
    ],
    lufs: Some(-23.0),
};

#[test]
fn the_meter_says_when_no_sound_comes() {
    let mut state = state();
    let mut meter = |signal, with_recorder: bool, level| {
        state.sound.signal = signal;
        state.recorder.disk = with_recorder.then_some(vs_api::Disk {
            free_gb: 1,
            may_go_gb: 0,
            minutes_left: 1,
        });
        Meter::of(&state, level)
    };
    let level = Some(&LEVEL);
    assert_eq!(meter(Signal::Ok, true, level), Some(Meter::Level(LEVEL)));
    // It comes, only how loud it is did not get here: the server is started anew.
    let silent = ChannelLevel {
        peak_db: -60.0,
        held_db: -60.0,
    };
    let empty = Level {
        channels: [silent; 2],
        lufs: None,
    };
    assert_eq!(meter(Signal::Ok, true, None), Some(Meter::Level(empty)));
    assert_eq!(meter(Signal::Lost, true, level), Some(Meter::Lost));
    // It is set to take none.
    assert_eq!(meter(Signal::Off, true, level), None);
    // Nobody takes it.
    assert_eq!(meter(Signal::Off, false, None), Some(Meter::Lost));
}

/// The meter in a field of a view where a hundredth of the width is 20 pixels.
fn plate(meter: Meter) -> Plate {
    meter.paint(2000, &spot(1000, 0, 1000, 562, None)).unwrap()
}

/// Both are at the right edge.
#[test]
fn the_meter_does_not_cover_the_legend_of_false_colour() {
    let legend = |view, source: &str| {
        let mut spot = spot(1000, 0, 1000, 562, None);
        spot.source = Some(source.into());
        spot.false_color = FalseColor::RedVideo;
        let meter = Meter::Level(LEVEL).paint(2000, &spot).unwrap();
        let face = Face {
            spot,
            fill: Fill::Picture,
            mark: None,
            caption: Some(Caption::Tag("PROGRAM".into())),
        };
        let pixels = paint(view, 2000, 1125, &[face]);
        let red = [0xe8, 0x26, 0x1c, 255];
        let is_red = |x: &u32| pixels[((530 * 2000 + x) * 4) as usize..][..4] == red;
        ((1000..2000).rfind(is_red).unwrap(), meter.x)
    };
    let (last, meter) = legend(ViewId::Multiview, "program");
    assert_eq!(last, 2000 - 68 - 20 - 1);
    assert!(last < meter);
    // There is no meter over another source, nor in the other views.
    assert_eq!(legend(ViewId::Multiview, "cam1").0, 1979);
    assert_eq!(legend(ViewId::Shading, "program").0, 1979);
}

/// The smallest rectangle with all pixels of this colour inside the rows, relative to the plate.
fn ink(plate: &Plate, rows: std::ops::Range<u32>, is: impl Fn([u8; 4]) -> bool) -> [u32; 4] {
    let all = rows.flat_map(|y| (0..plate.width).map(move |x| (x, y)));
    let found = all.filter(|(x, y)| {
        let at = ((y * plate.width + x) * 4) as usize;
        is(plate.pixels[at..at + 4].try_into().unwrap())
    });
    found.fold([u32::MAX, u32::MAX, 0, 0], |[l, t, r, b], (x, y)| {
        [l.min(x), t.min(y), r.max(x), b.max(y)]
    })
}

#[test]
fn the_meter_stands_at_the_right_edge_inside_the_frame() {
    let field = |x, y, width, height, is_alone| Spot {
        is_alone,
        ..spot(x, y, width, height, None)
    };
    let place = |field: Spot| {
        let plate = Meter::Lost.paint(2000, &field)?;
        assert_eq!(plate.pixels.len() as u32, plate.width * plate.height * 4);
        assert!(plate.pixels.chunks(4).all(|p| p[3] >= 0xcc));
        Some([plate.x, plate.y, plate.width, plate.height])
    };
    // The frame is 6 thick, and 4 with a tag.
    let plain = place(field(100, 50, 400, 300, false));
    assert_eq!(plain, Some([500 - 6 - 68, 56, 68, 288]));
    let tagged = place(field(100, 50, 400, 300, true));
    assert_eq!(tagged, Some([500 - 4 - 68, 54, 68, 292]));
    // In a high field it is at the bottom.
    let high = place(field(0, 100, 1000, 900, true));
    assert_eq!(high, Some([1000 - 4 - 68, 1000 - 4 - 600, 68, 600]));
    // It would cover a small one.
    assert!(place(field(0, 0, 272, 200, true)).is_some());
    assert_eq!(place(field(0, 0, 271, 200, true)), None);
    assert_eq!(place(field(0, 0, 272, 199, true)), None);
    let in_view = |width| Meter::Lost.paint(width, &field(0, 0, 41, 30, true));
    assert!(in_view(300).is_some());
    assert_eq!(in_view(299), None, "nobody could read it");
}

#[test]
fn the_bars_stand_beside_their_scale() {
    let plate = plate(Meter::Level(LEVEL));
    let is_green = |[r, g, b, _]: [u8; 4]| [r, g, b] == GREEN[..3];
    let [left, top, right, bottom] = ink(&plate, 0..plate.height, is_green);
    // Two bars 15 wide, 4 apart, 6 from the edge.
    assert_eq!([left, right], [plate.width - 6 - 34, plate.width - 7]);
    // From -30 to -60 is a half of the bar, and from -45 a quarter.
    let half = bottom + 1 - top;
    let full = Meter::Level(Level {
        channels: [channel(-60.0), channel(0.0)],
        ..LEVEL
    });
    let is_red = |[r, g, b, _]: [u8; 4]| [r, g, b] == RED[..3];
    let full = self::plate(full);
    let [_, start, _, _] = ink(&full, 0..full.height, is_red);
    assert!((bottom + 1 - start).abs_diff(2 * half) <= 1);
    let is_second = |plate: &Plate, y: u32| {
        let at = ((y * plate.width + plate.width - 8) * 4) as usize;
        plate.pixels[at..at + 3] == GREEN[..3]
    };
    let second = (0..plate.height).filter(|y| is_second(&plate, *y)).count() as u32;
    assert!(half.abs_diff(2 * second) <= 1, "{half} {second}");

    // The numbers of the scale are to the left of the bars, 0 at their top and 60 at their bottom.
    let is_letter = |[r, g, b, _]: [u8; 4]| r > 120 && g > 120 && b > 120;
    let long = bottom + 1 - start;
    for db in [0, 10, 20, 30, 40, 50, 60] {
        let row = start + long * db / 60;
        let [l, t, r, b] = ink(&plate, row.saturating_sub(12)..row + 12, is_letter);
        assert!(r < left && r > left - 8 && l >= 2, "{db}: {l} to {r}");
        assert!((t + b).abs_diff(2 * row) <= 4, "{db}: {t} to {b} at {row}");
    }
}

/// Rows and columns of the letters and the lines at a hundredth of 20 pixels.
#[test]
fn the_meter_can_be_read() {
    let with = plate(Meter::Level(LEVEL));
    let is_light = |[r, g, b, _]: [u8; 4]| [r, g, b] == [0xea, 0xea, 0xf0];
    let is_muted = |[r, g, b, _]: [u8; 4]| [r, g, b] == [0xa6, 0xa6, 0xbf];
    let is_dark = |p: [u8; 4]| p == [0x07, 0x07, 0x0c, 255];
    let foot = with.height - 6 - 23 - 35;
    let high = |[_, top, _, bottom]: [u32; 4]| bottom + 1 - top;
    let number = high(ink(&with, foot..foot + 35, is_light));
    let unit = high(ink(&with, foot + 35..with.height, is_muted));
    let scale = high(ink(&with, 0..26, is_muted));
    let lost = high(ink(&plate(Meter::Lost), foot..foot + 32, is_dark));
    assert_eq!([number, unit, scale, lost], [22, 13, 12, 16]);
    // The highest value of the last moments is a line of two rows. The bars are under half of a number.
    let silent = ChannelLevel {
        peak_db: -60.0,
        held_db: 0.0,
    };
    let held = plate(Meter::Level(Level {
        channels: [silent; 2],
        ..LEVEL
    }));
    let is_lit = |[r, g, b, _]: [u8; 4]| [r, g, b] == RED[..3] || [r, g, b] == GREEN[..3];
    let [_, top, _, bottom] = ink(&held, 0..foot, is_lit);
    assert_eq!([top, bottom], [16, 17]);
    // At the lowest value there is none.
    let lowest = plate(Meter::Level(Level {
        channels: [channel(-60.0); 2],
        ..LEVEL
    }));
    assert_eq!(ink(&lowest, 0..foot, is_lit)[0], u32::MAX);
}

#[test]
fn the_loudness_stands_under_the_bars() {
    let with = |lufs| plate(Meter::Level(Level { lufs, ..LEVEL }));
    let is_light = |[r, g, b, _]: [u8; 4]| [r, g, b] == [0xea, 0xea, 0xf0];
    let is_muted = |[r, g, b, _]: [u8; 4]| [r, g, b] == [0xa6, 0xa6, 0xbf];
    let plate = with(Some(-23.0));
    let foot = plate.height - 6 - 23 - 35;
    let [left, top, right, bottom] = ink(&plate, 0..plate.height, is_light);
    assert!(top >= foot && bottom < foot + 35, "{top} to {bottom}");
    assert!(
        (left + right).abs_diff(plate.width) <= 4,
        "{left} to {right}"
    );
    let [left, top, right, bottom] = ink(&plate, foot..plate.height, is_muted);
    assert!(
        top >= foot + 35 && bottom < plate.height - 6,
        "{top} to {bottom}"
    );
    assert!(
        (left + right).abs_diff(plate.width) <= 4,
        "{left} to {right}"
    );
    // It is another number, and in silence there is none.
    assert_ne!(with(Some(-24.0)), plate);
    let [left, _, right, _] = ink(&with(None), 0..plate.height, is_light);
    assert!(right - left < 16);
}

#[test]
fn lost_sound_is_told_in_words() {
    let plate = plate(Meter::Lost);
    let foot = plate.height - 6 - 23 - 35;
    let is_warning = |p: [u8; 4]| p == ORANGE;
    let whole = [0, foot, plate.width - 1, plate.height - 1];
    assert_eq!(ink(&plate, 0..plate.height, is_warning), whole);
    let is_dark = |p: [u8; 4]| p == [0x07, 0x07, 0x0c, 255];
    let half = foot + 32;
    let [left, top, right, bottom] = ink(&plate, foot..half, is_dark);
    assert!(
        (left + right).abs_diff(plate.width) <= 4,
        "{left} to {right}"
    );
    assert!(
        (top + bottom).abs_diff(foot + half) <= 6,
        "{top} to {bottom}"
    );
    let [left, top, right, bottom] = ink(&plate, half..plate.height, is_dark);
    assert!(left >= 3 && right <= plate.width - 4, "{left} to {right}");
    assert!((top + bottom).abs_diff(half + plate.height) <= 6);
    // The bars are dark.
    let is_lit = |[r, g, b, _]: [u8; 4]| [r, g, b] == GREEN[..3] || [r, g, b] == RED[..3];
    assert_eq!(ink(&plate, 0..plate.height, is_lit)[0], u32::MAX);
}

/// The meter in the picture of the stream as it lies over the program, in a view of 2560x1440.
fn small(hearing: Hearing) -> Plate {
    let field = spot(2072, 492, 384, 216, Some("stream"));
    SmallMeter(hearing).paint(2560, &field).unwrap()
}

#[test]
fn the_small_meter_stands_at_the_right_edge_of_the_stream_inside_its_frame() {
    let place = |view, field: Spot| {
        let plate = SmallMeter(Hearing::Nothing).paint(view, &field)?;
        assert_eq!(plate.pixels.len() as u32, plate.width * plate.height * 4);
        Some([plate.x, plate.y, plate.width, plate.height])
    };
    let field = |x, y, width, height| spot(x, y, width, height, None);
    let over_program = place(2560, field(2072, 492, 384, 216));
    assert_eq!(over_program, Some([2456 - 8 - 40, 500, 40, 200]));
    // It is as high as a big field.
    let alone = place(2000, field(1000, 0, 1000, 562));
    assert_eq!(alone, Some([2000 - 6 - 31, 6, 31, 550]));
    // It would cover a small one.
    assert!(place(2000, field(0, 0, 124, 100)).is_some());
    assert_eq!(place(2000, field(0, 0, 123, 100)), None);
    assert_eq!(place(2000, field(0, 0, 124, 99)), None);
    assert!(place(300, field(0, 0, 30, 20)).is_some());
    assert_eq!(place(299, field(0, 0, 30, 20)), None, "nobody could see it");
}

#[test]
fn the_small_meter_has_a_bar_for_each_side() {
    let with = |left, right| small(Hearing::Level([channel(left), channel(right)]));
    let is_green = |[r, g, b, _]: [u8; 4]| [r, g, b] == GREEN[..3];
    let is_red = |[r, g, b, _]: [u8; 4]| [r, g, b] == RED[..3];
    let whole = |plate: &Plate, is: &dyn Fn([u8; 4]) -> bool| ink(plate, 0..plate.height, is);
    // From -30 to -60 is a half of the 190 rows. The left bar is 13 wide and 5 from the edge.
    assert_eq!(whole(&with(-30.0, -60.0), &is_green), [5, 100, 17, 194]);
    // From -45 it is a quarter.
    assert_eq!(whole(&with(-60.0, -45.0), &is_green), [22, 147, 34, 194]);
    let full = with(0.0, 0.0);
    assert_eq!(whole(&full, &is_red), [5, 5, 34, 13], "too loud from -3 on");
    // Silence is seen as dark bars, not as no meter.
    let silent = with(-60.0, -60.0);
    assert_eq!(whole(&silent, &is_green)[0], u32::MAX);
    let is_dark_green = |[r, g, b, _]: [u8; 4]| [r, g, b] == [0x36 / 5, 0xd6 / 5, 0x7a / 5];
    assert_eq!(whole(&silent, &is_dark_green), [5, 62, 34, 194]);
}

#[test]
fn the_stream_without_sound_is_told_in_words() {
    let plate = small(Hearing::Nothing);
    let is_dark = |p: [u8; 4]| p == DARK;
    // Nine lines of 22 rows with a letter in each but the fourth one, in the middle of the strip.
    for line in 0..9 {
        let rows = 1 + 22 * line..1 + 22 * (line + 1);
        let [left, top, right, bottom] = ink(&plate, rows.clone(), is_dark);
        if line == 3 {
            assert_eq!(left, u32::MAX, "between the words");
            continue;
        }
        assert!(
            (left + right).abs_diff(plate.width) <= 4,
            "{left} to {right}"
        );
        assert!(bottom + 1 - top >= 13, "{line}: {top} to {bottom}");
        assert!(
            top > rows.start && bottom + 1 < rows.end,
            "{line}: {top} to {bottom}"
        );
    }
    let is_other = |p: [u8; 4]| p[3] != 255 || p[0] > ORANGE[0];
    assert_eq!(ink(&plate, 0..plate.height, is_other)[0], u32::MAX);
    // In a low field there is no room for the letters, and in a high one they do not grow with it.
    let of = |view, height| {
        let field = spot(0, 0, 384, height, None);
        let plate = SmallMeter(Hearing::Nothing).paint(view, &field).unwrap();
        ink(&plate, 0..plate.height, is_dark)
    };
    // Between the frame there are 98 and 99 rows, and the least letters are ten high with eleven for a line.
    assert_eq!(of(2000, 110)[0], u32::MAX);
    // All nine lines have room also in a height that is not nine times something.
    for height in 111..=120 {
        let [left, top, _, bottom] = of(2000, height);
        assert!(left != u32::MAX, "{height}");
        assert!(
            bottom - top > 80 && bottom < height - 12,
            "{height}: {top} to {bottom}"
        );
    }
    let [_, top, _, bottom] = of(2560, 1016);
    assert!((top + bottom).abs_diff(1000) <= 6, "{top} to {bottom}");
    assert!((190..=243).contains(&(bottom - top)), "{top} to {bottom}");
}

/// The longest tag there is while its sound can be heard.
#[test]
fn the_tag_of_the_stream_ends_before_its_meter() {
    let mut state = with_stream("sp-program", Live::Unknown);
    let mut spot = spot(2072, 492, 384, 216, Some("sp-program"));
    spot.false_color = FalseColor::Lut("warm".into());
    let mut end = || {
        let faces = faces(std::slice::from_ref(&spot), &state, |_| Fill::Picture);
        let whole = paint(ViewId::Multiview, 2560, 1440, &faces);
        let row = &whole.as_chunks::<4>().0[(492 + 24) * 2560..][2072..2456 - 8];
        let end = row.iter().rposition(|pixel| *pixel == ORANGE).unwrap() + 2072;
        let source = state
            .sources
            .iter_mut()
            .find(|s| s.id.as_str() == "sp-program");
        source.unwrap().signal = Signal::Lost;
        end
    };
    let meter = small(Hearing::Nothing).x as usize;
    let with_sound = end();
    assert!((meter - 60..meter).contains(&with_sound), "{with_sound}");
    // Without a signal there is no meter, and the tag may be longer.
    assert!(end() > meter);
}
