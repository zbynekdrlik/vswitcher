//! What the control bar says, and that nothing on it overlaps.

use jiff::ZonedDateTime;
use vs_api::{
    Alert, AlertCode, CgPhase, Fades, Recording, SceneItem, SourceId, State, TransitionKind,
};
use vs_core::Switcher;
use vs_hand::Action;
use vs_look::{Pen, Rect, colour};
use vs_view::{Bar, Look, Shown};

const WIDTH: u32 = 2560;
const HEIGHT: u32 = 160;

fn state() -> State {
    let setup = vs_desk::strih("test", "0.0.0");
    Switcher::new(setup).unwrap().state()
}

fn now() -> ZonedDateTime {
    "2026-12-22T10:42:10+01:00[+01:00]".parse().unwrap()
}

fn shown<'a>(state: &'a State, now: &'a ZonedDateTime) -> Shown<'a> {
    Shown {
        state: Some(state),
        has_view: true,
        is_choosing: false,
        notice: None,
        now,
    }
}

fn bar(state: &State) -> Bar {
    Bar::new(WIDTH, HEIGHT, &shown(state, &now()))
}

fn words(bar: &Bar) -> Vec<&str> {
    bar.texts.iter().map(|t| t.words.as_str()).collect()
}

fn buttons(bar: &Bar) -> Vec<(&str, Option<&str>, Look)> {
    let about = |b| {
        let vs_view::Button {
            label, note, look, ..
        }: &vs_view::Button = b;
        (label.as_str(), note.as_deref(), *look)
    };
    bar.buttons.iter().map(about).collect()
}

#[test]
fn it_says_the_state() {
    let mut state = state();
    state.version = "1.2.3".into();
    let bar = bar(&state);
    assert_eq!(
        words(&bar),
        [
            "CG",
            "fade 0,5 s",
            "Dĺžka",
            "0,5 s",
            "Moderatori",
            "Cam 3 + stránka",
            "v1.2.3",
            "10:42:10",
            "Nenahráva sa",
            "V poriadku"
        ]
    );
    assert_eq!(
        buttons(&bar),
        [
            ("SP-program", Some("vypnuté"), Look::Plain),
            ("Presenter", Some("vypnuté"), Look::Plain),
            ("Strih", None, Look::Take),
            ("Prelínačka", None, Look::Plain),
            ("Zmeniť kameru", None, Look::Plain),
        ]
    );
    assert_eq!(bar.texts.last().unwrap().colour, colour::PREVIEW);
}

#[test]
fn it_follows_what_happens() {
    let mut state = state();
    let presenter = |state: &mut State, phase, wanted| {
        state
            .cg
            .get_mut(&SourceId::from("presenter"))
            .unwrap()
            .state = phase;
        assert_eq!(buttons(&bar(state))[1], wanted);
    };
    let on = |note| ("Presenter", Some(note), Look::On);
    let off = |note| ("Presenter", Some(note), Look::Plain);
    presenter(&mut state, CgPhase::FadingIn, on("zapína sa"));
    presenter(&mut state, CgPhase::On, on("v programe"));
    presenter(&mut state, CgPhase::FadingOut, off("vypína sa"));

    state.transition.duration_ms = 1250;
    state.transition.active = true;
    state.transition.kind = TransitionKind::Fade;
    assert_eq!(buttons(&bar(&state))[3].2, Look::On);
    assert_eq!(words(&bar(&state))[3], "1,25 s");
    // The next one takes as long as usual, whatever the last one took.
    state.transition.active = false;
    state.fades = Fades {
        sources_ms: 2000,
        cg_ms: 750,
    };
    assert_eq!(buttons(&bar(&state))[3].2, Look::Plain);
    assert_eq!(words(&bar(&state))[3], "2,0 s");
    assert_eq!(words(&bar(&state))[1], "fade 0,75 s");

    state.moderatori.camera = "cam7".into();
    assert_eq!(words(&bar(&state))[5], "Cam 7 + stránka");
    state.moderatori.over = Some("moderatori-ndi".into());
    assert_eq!(words(&bar(&state))[5], "Cam 7 + NDI");
    state.moderatori.over = None;
    assert_eq!(words(&bar(&state))[5], "Cam 7");
    let now = now();
    let choosing = Shown {
        is_choosing: true,
        ..shown(&state, &now)
    };
    let choosing = Bar::new(WIDTH, HEIGHT, &choosing);
    assert_eq!(buttons(&choosing)[4], ("Vyber kameru", None, Look::On));
    let place = |bar: &Bar| bar.buttons[4].place;
    assert_eq!(place(&choosing), place(&bar(&state)), "nothing moves");
}

#[test]
fn it_says_how_long_it_records() {
    let mut state = state();
    state.recording.active = true;
    let mut recording = |since: Option<&str>| {
        state.recording.since = since.map(Into::into);
        words(&bar(&state))[8].to_string()
    };
    assert_eq!(recording(None), "Nahrávanie sa začína");
    assert_eq!(recording(Some("soon")), "Nahrávanie sa začína");
    let since = "2026-12-22T10:00:00+01:00";
    assert_eq!(recording(Some(since)), "Nahráva sa 00:42:10");
    let yesterday = "2026-12-21T10:00:01+01:00";
    assert_eq!(recording(Some(yesterday)), "Nahráva sa 24:42:09");
    // The clocks of two boxes differ a little.
    let later = "2026-12-22T10:42:12+01:00";
    assert_eq!(recording(Some(later)), "Nahráva sa 00:00:00");

    // It does not begin at all.
    state.recording.since = None;
    state.alerts = vec![Alert {
        code: AlertCode::NotRecording,
        source: None,
        text: "Program sa nenahráva, disk je plný".into(),
        reason: None,
    }];
    assert_eq!(words(&bar(&state))[8], "Program sa nenahráva");
}

#[test]
fn it_names_the_cameras_that_are_recorded_alone() {
    let mut state = state();
    let recording = |file: Option<&str>| Recording {
        active: true,
        file: file.map(Into::into),
        ..Recording::default()
    };
    let mut line = |cameras: &[&str], program| {
        state.recording.active = program;
        let files = cameras.iter().map(|id| ((*id).into(), recording(Some(id))));
        state.camera_recordings = files.collect();
        // This one is wanted and has no file, for example because the disk has no room for it.
        state
            .camera_recordings
            .insert("cam5".into(), recording(None));
        words(&bar(&state))[8].to_string()
    };
    assert_eq!(line(&[], false), "Nenahráva sa");
    assert_eq!(line(&["cam2"], false), "Nahráva sa iba Cam 2");
    assert_eq!(
        line(&["cam3", "cam2"], false),
        "Nahráva sa iba Cam 2, Cam 3"
    );
    let program = "Nahrávanie sa začína + Cam 2, Cam 3";
    assert_eq!(line(&["cam2", "cam3"], true), program);
}

#[test]
fn it_says_what_is_wrong() {
    let mut state = state();
    let alert = |text: &str| Alert {
        code: AlertCode::SourceLost,
        source: None,
        text: text.into(),
        reason: None,
    };
    state.alerts = vec![alert("Cam 6 nemá obraz")];
    let last = |bar: &Bar| {
        let text = bar.texts.last().unwrap();
        (text.words.clone(), text.colour)
    };
    let warning = |text: &str| (text.to_string(), colour::WARNING);
    assert_eq!(last(&bar(&state)), warning("Cam 6 nemá obraz"));
    state.alerts.push(alert("Cam 5 nemá obraz"));
    state.alerts.push(alert("Cam 4 nemá obraz"));
    assert_eq!(last(&bar(&state)), warning("Cam 6 nemá obraz (+2)"));

    // It is the window that has no picture, not the cameras. What vswitcher says comes first: it can be the
    // reason.
    let now = now();
    let mut blind = Shown {
        has_view: false,
        ..shown(&state, &now)
    };
    let no_view = "Multiview sa nedá zobraziť";
    let with_more = warning("Cam 6 nemá obraz (+3)");
    assert_eq!(last(&Bar::new(WIDTH, HEIGHT, &blind)), with_more);
    let well = self::state();
    blind.state = Some(&well);
    assert_eq!(last(&Bar::new(WIDTH, HEIGHT, &blind)), warning(no_view));

    let answer = Shown {
        notice: Some("Prelínačka ešte beží"),
        ..shown(&state, &now)
    };
    let answer = Bar::new(WIDTH, HEIGHT, &answer);
    assert_eq!(last(&answer), warning("Prelínačka ešte beží"));

    state.alerts = vec![alert(&"Veľmi dlhá veta o tom, čo sa stalo. ".repeat(5))];
    let cut = last(&bar(&state)).0;
    assert!(cut.starts_with("Veľmi dlhá") && cut.ends_with('…'), "{cut}");
}

/// Nobody can read it, but the window goes on.
#[test]
fn a_tiny_bar_can_be_painted() {
    let (state, now) = (state(), now());
    for height in 1..=8 {
        let bar = Bar::new(height * 16, height, &shown(&state, &now));
        assert_eq!(bar.paint().len(), (height * 16 * height * 4) as usize);
    }
}

#[test]
fn without_a_connection_nothing_can_be_pressed() {
    let now = now();
    let nothing = Shown {
        state: None,
        has_view: false,
        is_choosing: false,
        notice: None,
        now: &now,
    };
    let bar = Bar::new(WIDTH, HEIGHT, &nothing);
    assert!(bar.buttons.is_empty());
    let wanted = ["v?", "10:42:10", "Bez spojenia", "vswitcher neodpovedá"];
    assert_eq!(words(&bar), wanted);
    assert_eq!(bar.texts[3].colour, colour::WARNING);
}

#[test]
fn a_press_finds_its_button() {
    let bar = bar(&state());
    let actions = [
        Action::Cg(SourceId::from("sp-program")),
        Action::Cg(SourceId::from("presenter")),
        Action::Take(TransitionKind::Cut),
        Action::Take(TransitionKind::Fade),
        Action::ChooseModeratori,
    ];
    for (button, action) in bar.buttons.iter().zip(actions) {
        let Rect {
            x,
            y,
            width,
            height,
        } = button.place;
        let (right, bottom) = (x + width, y + height);
        for (x, y) in [(x, y), (right - 1, bottom - 1), (x + 9, y + 9)] {
            assert_eq!(bar.action_at(x, y), Some(action.clone()));
        }
        for (x, y) in [(x - 1, y), (x, y - 1), (right, y), (x, bottom)] {
            assert_eq!(bar.action_at(x, y), None);
        }
    }
}

fn apart(a: &Rect, b: &Rect) -> bool {
    a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y
}

#[test]
fn everything_has_a_place_of_its_own() {
    let mut state = state();
    state.recording.active = true;
    state.recording.since = Some("2026-12-22T10:00:00+01:00".into());
    for (width, height) in [(2560, 160), (1920, 120), (1280, 80), (3840, 240)] {
        let bar = Bar::new(width, height, &shown(&state, &now()));
        let unit = width as f32 / 100.0;
        let places: Vec<_> = bar.places().collect();
        assert_eq!(places.len(), 15);
        for (n, a) in places.iter().enumerate() {
            assert!(
                a.width as f32 > 2.0 * unit && a.height as f32 > unit,
                "{a:?}"
            );
            assert!(a.x + a.width <= width && a.y + a.height <= height);
            for b in &places[n + 1..] {
                assert!(apart(a, b), "{a:?} and {b:?} of {width}");
            }
        }
        // Everything stands on a plate, and the plates leave the same gap everywhere.
        let gap = (0.6 * unit).round() as u32;
        let plates = bar.plates();
        assert_eq!(plates[0].x, gap);
        let last = plates[3].x + plates[3].width;
        assert!((width - last).abs_diff(gap) <= 1, "{last} of {width}");
        for two in plates.windows(2) {
            let between = two[1].x - (two[0].x + two[0].width);
            assert!(between.abs_diff(gap) <= 1, "{between}");
        }
        for a in &places {
            let on = |p: &Rect| {
                p.x < a.x
                    && a.x + a.width < p.x + p.width
                    && p.y < a.y
                    && a.y + a.height < p.y + p.height
            };
            assert_eq!(plates.iter().filter(|p| on(p)).count(), 1, "{a:?}");
        }
    }
}

/// People can put up to five sources into CG, and give them long names.
#[test]
fn as_many_sources_of_cg_as_there_can_be_have_their_place() {
    // The sixth place over a camera is for a page in the scene.
    let all = ["bible", "ableset", "camera-info", "presenter", "sp-program"];
    for (width, height) in [(2560, 160), (1280, 80)] {
        for name in ["CG", "Odpočet do začiatku bohoslužby"] {
            for count in 1..=all.len() {
                let mut state = state();
                let some = || all[..count].iter().map(|id| SourceId::from(*id));
                let cg = *state.cg.values().next().unwrap();
                state.cg = some().map(|id| (id, cg)).collect();
                let items = some().map(SceneItem::on).collect();
                state.scenes.insert(SourceId::CG.into(), items);
                for source in &mut state.sources {
                    source.name = name.into();
                }
                let bar = Bar::new(width, height, &shown(&state, &now()));
                let (plate, unit) = (bar.plates()[0], width as f32 / 100.0);
                let places: Vec<_> = bar.places().collect();
                let is_on = |a: &&&Rect| a.x + a.width <= plate.x + plate.width;
                let on: Vec<_> = places.iter().filter(is_on).collect();
                let told = format!("{count} of {width}: {on:?} on {plate:?}");
                // Two texts stand beside them.
                assert_eq!(on.len(), count + 2, "{told}");
                for (n, a) in on.iter().enumerate() {
                    let is_inside = a.y > plate.y && a.y + a.height < plate.y + plate.height;
                    assert!(a.x > plate.x && is_inside, "{told}");
                    let is_large = a.width as f32 > 2.0 * unit && a.height as f32 > 1.3 * unit;
                    assert!(is_large, "{told}");
                    assert!(on[n + 1..].iter().all(|b| apart(a, b)), "{told}");
                }
                let left = on[..count].iter().map(|a| a.x).min().unwrap();
                let used = (plate.x + plate.width - left) as f32 / plate.width as f32;
                assert!(used < 0.8, "{used}: {told}");
                let button = &bar.buttons[0];
                let letters = |text: &str| text.chars().count();
                assert!(letters(&button.label) >= letters(name).min(5), "{told}");
                // Those of every day say it in words too.
                assert_eq!(button.note.is_some(), count < 3);
            }
        }
    }
}

/// The letters are as large as the bar, so on a small one as many of them fit.
#[test]
fn a_long_name_of_cg_is_cut_at_the_same_place_in_every_size() {
    let mut state = state();
    for source in &mut state.sources {
        source.name = "Odpočet do začiatku bohoslužby".into();
    }
    let letters = |width, height| {
        let bar = Bar::new(width, height, &shown(&state, &now()));
        bar.buttons[0].label.chars().count()
    };
    let large = letters(2560, 160);
    assert!((8..28).contains(&large), "{large}");
    let small = letters(320, 20);
    assert!(large.abs_diff(small) <= 1, "{large} and {small}");
}

struct Painted {
    width: u32,
    pixels: Vec<u8>,
}

impl Painted {
    fn of(bar: &Bar) -> Self {
        Self {
            width: bar.width,
            pixels: bar.paint(),
        }
    }

    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * self.width + x) * 4) as usize;
        self.pixels[at..at + 4].try_into().unwrap()
    }

    /// The left, right, upper and lower end of a colour inside a place.
    fn ends(&self, place: &Rect, colour: [u8; 4]) -> [u32; 4] {
        let mut ends = [u32::MAX, 0, u32::MAX, 0];
        for y in place.y..place.y + place.height {
            for x in place.x..place.x + place.width {
                if self.at(x, y) == colour {
                    let [l, r, t, b] = ends;
                    ends = [l.min(x), r.max(x), t.min(y), b.max(y)];
                }
            }
        }
        ends
    }
}

#[test]
fn it_is_painted_where_it_is_pressed() {
    let mut state = state();
    state
        .cg
        .get_mut(&SourceId::from("presenter"))
        .unwrap()
        .state = CgPhase::On;
    let bar = bar(&state);
    let painted = Painted::of(&bar);
    assert_eq!(painted.pixels.len(), (WIDTH * HEIGHT * 4) as usize);
    assert!(
        painted.pixels.chunks(4).all(|p| p[3] == 255),
        "nothing shines through"
    );
    assert_eq!(painted.at(1, 1), colour::BAR);
    let plate = bar.plates()[1];
    assert_eq!(painted.at(plate.x + 20, plate.y + 1), colour::PANEL);
    // The corners are round.
    assert_eq!(painted.at(plate.x, plate.y), colour::BAR);

    let (dark, light, muted) = (colour::DARK, colour::LIGHT, colour::MUTED);
    let looks = [
        (colour::BUTTON, light, Some(muted)),
        (colour::ACCENT, dark, Some(dark)),
        (colour::PROGRAM, colour::WHITE, None),
        (colour::BUTTON, light, None),
        (colour::BUTTON, light, None),
    ];
    for (button, (under, letters, note)) in bar.buttons.iter().zip(looks) {
        let place = button.place;
        let at = |x, y| painted.at(place.x + x, place.y + y);
        assert_eq!(at(place.width / 2, 1), under, "{}", button.label);
        assert_eq!(at(place.width / 2, place.height - 2), under);
        let half = Rect {
            height: place.height / 2,
            ..place
        };
        let lower = Rect {
            y: place.y + place.height / 2,
            ..half
        };
        // In the middle of the button, the label also between its upper and lower edge.
        let [left, right, top, bottom] = painted.ends(&place, letters);
        let middle = 2 * place.x + place.width;
        assert!((left + right).abs_diff(middle) <= 8, "{}", button.label);
        match note {
            None => {
                let middle = 2 * place.y + place.height;
                assert!((top + bottom).abs_diff(middle) <= 16, "{top} {bottom}");
            }
            Some(note) => {
                let [.., bottom] = painted.ends(&half, letters);
                let [left, right, top, _] = painted.ends(&lower, note);
                assert!(top > bottom + 4, "{top} is under {bottom}");
                assert!((left + right).abs_diff(middle) <= 8, "{}", button.label);
            }
        }
    }
    // The texts start at the left end of their place.
    for (text, place) in bar.texts.iter().zip(bar.places().skip(5)) {
        let [left, right, top, bottom] = painted.ends(place, text.colour);
        assert!((place.x..place.x + 8).contains(&left), "{}", text.words);
        assert!(right < place.x + place.width && top > place.y);
        assert!(bottom < place.y + place.height, "{}", text.words);
    }
}

/// Every size is a part of the width. In a bar of 10000 pixels, 100 of them are one part.
#[test]
fn it_has_the_sizes_of_the_design() {
    let state = state();
    let bar = Bar::new(10_000, 625, &shown(&state, &now()));
    let near = |a: f32, b: f32| (a - b).abs() <= 1.0;

    // Two lines, 1.25 and 0.95 parts big. They meet nearer to the smaller one.
    let lines = |upper: usize| {
        let [a, b] = [&bar.texts[upper], &bar.texts[upper + 1]];
        assert_eq!(a.place.y + a.place.height, b.place.y);
        let ends = [a.place.y, b.place.y, b.place.y + b.place.height];
        (ends, [a.size, b.size])
    };
    let (big, small) = (125.0, 95.0);
    assert_eq!(lines(0), ([194, 331, 469], [big, small]));
    assert_eq!(lines(2), ([156, 294, 431], [small, big]));

    // A button is one part wider than its words on each side, and 0.8 from the next one.
    let pen = Pen::text(105.0);
    let wide = |words: &[&str]| words.iter().map(|w| pen.width(w)).fold(0.0, f32::max) + 200.0;
    let widths = [
        wide(&["SP-program"]),
        wide(&["Presenter", "v programe"]),
        wide(&["Strih"]),
        wide(&["Prelínačka"]),
        wide(&["Zmeniť kameru", "Vyber kameru"]),
    ];
    for (button, width) in bar.buttons.iter().zip(widths) {
        assert!(near(button.place.width as f32, width), "{}", button.label);
    }
    for (left, right) in [(1, 0), (2, 3)] {
        let [left, right] = [left, right].map(|n: usize| bar.buttons[n].place);
        assert!(near((right.x - left.x - left.width) as f32, 80.0));
    }

    let painted = Painted::of(&bar);
    // A corner with a radius of 0.4 parts leaves 11.7 pixels of the diagonal free.
    let Rect { x, y, .. } = bar.plates()[0];
    assert_eq!(painted.at(x + 10, y + 10), colour::BAR);
    assert_eq!(painted.at(x + 13, y + 13), colour::PANEL);
    // The letters reach almost from one end of their width to the other.
    let last = &bar.buttons[4];
    let [left, right, ..] = painted.ends(&last.place, colour::LIGHT);
    let ink = pen.width(&last.label) - (right - left) as f32;
    assert!((0.0..15.0).contains(&ink), "{ink}");
}
