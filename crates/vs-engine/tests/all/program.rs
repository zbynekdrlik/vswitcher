//! The same pictures and the same commands give the same program, whoever makes it and whenever.

use std::pin::pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use burn_geom::burn_regions::{slot_for_run_id, slot_rect};
use burn_geom::code_read::decode_qr_luma_all_reads;
use futures_util::FutureExt;
use image::GrayImage;
use vs_api::{
    AlertCode, ChannelLevel, Command, Level, Lut, MeasurementCodeArgs, Outcome, ProgramArgs,
    Signal, Told, TransitionKind,
};
use vs_core::LutTable;
use vs_desk::Desk;
use vs_engine::{Came, Due, Mixing, Program, RUN, Shown};
use vs_gpu::{Choice, Form, Kept, Layer, Setup, Size};
use vs_link::{Link, Questions};

use crate::common::CardsRest;

const SIZE: Size = Size {
    width: 64,
    height: 16,
};

fn program(choice: Choice) -> (Program, Link) {
    let setup = Setup {
        choice,
        size: SIZE,
        pictures: 12,
        layers: 4,
        slots: 2,
    };
    let long = Duration::from_secs(20);
    of(Mixing::start(setup, long, long).unwrap(), SIZE)
}

fn of(mixing: Mixing, size: Size) -> (Program, Link) {
    let mut strih = vs_desk::strih("test", "0.0.0");
    let mut sources = strih.sources.iter_mut();
    let bible = sources.find(|source| source.id.as_str() == "bible");
    bible.unwrap().address = "http://bible.example/".into();
    let desk = Desk::open(strih, None).unwrap();
    let (link, requests) = Link::new();
    (Program::new(desk, requests, mixing, size), link)
}

/// What camera `n` captured in a slot: every byte is another one.
fn captured(n: usize, slot: usize) -> Vec<u8> {
    let byte = |i: usize| (i * 7 + slot * 13 + n * 101) as u8;
    (0..SIZE.bytes()).map(byte).collect()
}

fn camera(id: &str, picture: Option<Kept>, signal: Signal) -> Came<Kept> {
    Came {
        source: id.into(),
        picture,
        signal,
    }
}

/// The command for a slot of the recorded show.
fn command(slot: usize) -> Option<Command> {
    let (source, kind, duration_ms) = match slot {
        3 => ("cam2", TransitionKind::Cut, None),
        6 => ("cam3", TransitionKind::Fade, Some(400)),
        // Camera 3 is inside Moderatori.
        20 => ("moderatori", TransitionKind::Cut, None),
        22 => ("bible", TransitionKind::Fade, Some(200)),
        _ => return None,
    };
    Some(Command::Program(ProgramArgs {
        source: source.into(),
        kind,
        duration_ms,
    }))
}

/// Plays the recorded show and gives back the program of every slot.
async fn play(choice: Choice) -> Vec<Vec<u8>> {
    let (mut program, link) = program(choice);
    let mut made = Vec::new();
    for slot in 0..30 {
        let cameras = (1..=3).map(|n| {
            let bytes = captured(n, slot);
            let picture = SIZE.split(&bytes).unwrap();
            let picture = program.mixing().shelf().keep(&picture).unwrap();
            camera(&format!("cam{n}"), Some(picture), Signal::Ok)
        });
        let shown = Shown {
            cameras: cameras.collect(),
            ..Shown::default()
        };
        let mut asked = pin!(async {
            match command(slot) {
                Some(command) => Some(link.command(command).await),
                None => None,
            }
        });
        // Sends the command, which waits for the slot to be made.
        let early = asked.as_mut().now_or_never();
        let keep = |p: &vs_gpu::Picture| made.push([p.y, p.u, p.v].concat());
        program.make(due(0), &shown, keep).unwrap();
        if early.is_none() {
            let outcome = asked.await.unwrap();
            assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
        }
    }
    made
}

/// The next slot, after so many without a program.
fn due(missed: u64) -> Due {
    Due {
        missed,
        is_at_start: false,
        slot: 0,
        grid_ns: 700,
    }
}

#[tokio::test]
async fn the_same_show_gives_the_same_program() {
    let first = play(Choice::Software).await;
    assert_eq!(first.len(), 30);
    // No assert_eq for the pictures: nobody can read thousands of bytes.
    assert!(first == play(Choice::Software).await, "the second time");
    let without_card = Choice::Named("no such card".into());
    assert!(first == play(without_card).await, "on the processor");

    // Every slot shows what the cameras captured in that very slot.
    let same = |slot: usize, camera: usize| first[slot] == captured(camera, slot);
    assert!((0..3).all(|slot| same(slot, 1)), "camera 1 before the cut");
    assert!((3..6).all(|slot| same(slot, 2)), "the cut at once");
    // 400 ms are 12 slots, and the first one is still whole camera 2.
    assert!(same(6, 2));
    for (slot, made) in first.iter().enumerate().take(18).skip(7) {
        let part = slot - 6;
        let (from, to) = (captured(2, slot), captured(3, slot));
        for (i, got) in made.iter().enumerate() {
            let sum = usize::from(from[i]) * (12 - part) + usize::from(to[i]) * part;
            let off = (usize::from(*got) * 12).abs_diff(sum);
            assert!(off <= 12, "slot {slot}, byte {i}: {got}");
        }
    }
    assert!((18..22).all(|slot| same(slot, 3)), "the end of the fade");
    // 200 ms are 6 slots. The Bible has no picture yet, so it is black.
    assert!(same(22, 3));
    let (light, colour) = first[29].split_at(SIZE.bytes() / 2);
    assert!(light.iter().all(|byte| *byte == 16));
    assert!(colour.iter().all(|byte| *byte == 128));
}

/// Whoever has the pictures finds the cut in them by this time.
#[tokio::test]
async fn a_change_says_the_time_of_the_first_picture_that_shows_it() {
    let (mut program, link) = program(Choice::Software);
    let mut changes = None;
    let mut shown_from = None;
    let at = |slot: i64| 1_798_362_000_000_000_000 + slot * 1_000_000_000 / 30;
    for slot in 0..8 {
        let cameras = (1..=2).map(|n| {
            let bytes = captured(n, slot);
            let picture = program.mixing().shelf().keep(&SIZE.split(&bytes).unwrap());
            camera(&format!("cam{n}"), Some(picture.unwrap()), Signal::Ok)
        });
        let shown = Shown {
            cameras: cameras.collect(),
            ..Shown::default()
        };
        let mut asked = pin!(async {
            match slot {
                0 => changes = Some(link.watch().await.unwrap().changes),
                5 => drop(link.command(command(3).unwrap()).await),
                _ => {}
            }
        });
        let early = asked.as_mut().now_or_never();
        let due = Due {
            missed: 0,
            is_at_start: false,
            slot: slot as u64,
            grid_ns: at(slot as i64),
        };
        let look = |p: &vs_gpu::Picture| {
            if [p.y, p.u, p.v].concat() == captured(2, slot) {
                shown_from.get_or_insert(slot as i64);
            }
        };
        program.make(due, &shown, look).unwrap();
        if early.is_none() {
            asked.await;
        }
    }
    let mut changes = changes.unwrap();
    let mut told = std::iter::from_fn(|| changes.try_recv().ok());
    let cut = told.find(|it| it.set.contains_key("program")).unwrap();
    assert_eq!(cut.set["program"], "cam2");
    assert_eq!(shown_from, Some(5));
    assert_eq!(cut.at_ms, Some(at(5) as u64 / 1_000_000));
    // The views hear of it, too.
    assert_eq!(program.state().at_ms, cut.at_ms);
}

#[tokio::test]
async fn missed_slots_do_not_make_a_fade_longer() {
    let (mut program, link) = program(Choice::Software);
    let fade = Command::Program(ProgramArgs {
        source: "cam2".into(),
        kind: TransitionKind::Fade,
        duration_ms: Some(1000),
    });
    let mut asked = pin!(link.command(fade));
    assert!(asked.as_mut().now_or_never().is_none());
    program.make(due(0), &Shown::default(), |_| {}).unwrap();
    asked.await;
    program.make(due(28), &Shown::default(), |_| {}).unwrap();
    let state = async |program: &mut Program| {
        let mut asked = pin!(link.watch());
        assert!(asked.as_mut().now_or_never().is_none());
        program.make(due(0), &Shown::default(), |_| {}).unwrap();
        asked.await.unwrap().state
    };
    // The requests of a slot are served before its step, so the state is that of slot 29.
    assert!(state(&mut program).await.transition.active);
    assert!(!state(&mut program).await.transition.active);
}

#[tokio::test]
async fn signals_and_the_card_are_in_the_state() {
    let (mut program, link) = program(Choice::Named("no such card".into()));
    let lost = Shown {
        cameras: vec![camera("cam4", None, Signal::Lost)],
        layers: vec![Came {
            source: "bible".into(),
            picture: None,
            signal: Signal::Ok,
        }],
        ..Shown::default()
    };
    program.make(due(0), &lost, |_| {}).unwrap();
    let mut asked = pin!(link.watch());
    assert!(asked.as_mut().now_or_never().is_none());
    program.make(due(0), &Shown::default(), |_| {}).unwrap();
    let state = asked.await.unwrap().state;
    let alerts: Vec<_> = state.alerts.iter().map(|alert| alert.code).collect();
    assert_eq!(alerts, [AlertCode::CardFailed, AlertCode::SourceLost]);
    assert_eq!(state.sources[3].signal, Signal::Lost);
    let bible = state.sources.iter().find(|s| s.id.as_str() == "bible");
    assert_eq!(bible.unwrap().signal, Signal::Ok);
}

#[tokio::test]
async fn commands_are_done_with_the_next_slot() {
    let (mut program, link) = program(Choice::Software);
    let mut ask = async |command: &str| {
        let command = serde_json::from_str(command).unwrap();
        let mut asked = pin!(link.command(command));
        assert!(asked.as_mut().now_or_never().is_none());
        program.make(due(0), &Shown::default(), |_| ()).unwrap();
        asked.await
    };
    for command in [
        r#"{"name":"recording","args":{"active":true}}"#,
        r#"{"name":"cg","args":{"layer":"presenter","on":true}}"#,
        r#"{"name":"reload","args":{"source":"bible"}}"#,
    ] {
        let outcome = ask(command).await;
        assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    }
    assert!(program.state().recording.active);
}

/// The decoder is the one of the release test.
#[tokio::test]
async fn the_measurement_code_says_which_picture_it_is_and_when() {
    let size = Size {
        width: 1280,
        height: 720,
    };
    let setup = Setup {
        choice: Choice::Software,
        size,
        pictures: 4,
        layers: 1,
        slots: 2,
    };
    let long = Duration::from_secs(20);
    let (mut program, link) = of(Mixing::start(setup, long, long).unwrap(), size);
    let mut read = async |slot: u64, active: Option<bool>| {
        let mut asked = pin!(async {
            let args = MeasurementCodeArgs { active: active? };
            Some(link.command(Command::MeasurementCode(args)).await)
        });
        assert_eq!(asked.as_mut().now_or_never().is_some(), active.is_none());
        let mut luma = Vec::new();
        let due = Due {
            missed: 0,
            is_at_start: false,
            slot,
            grid_ns: 1_798_041_600_000_000_000 + slot as i64,
        };
        let keep = |p: &vs_gpu::Picture| luma.extend_from_slice(p.y);
        program.make(due, &Shown::default(), keep).unwrap();
        let luma = GrayImage::from_raw(size.width, size.height, luma).unwrap();
        decode_qr_luma_all_reads(luma)
    };
    let first = (3 << 32) + 41;
    assert!(
        read(first, None).await.is_empty(),
        "it is off after a start"
    );
    for (slot, active) in [(first + 1, Some(true)), (first + 2, None)] {
        let found = read(slot, active).await;
        // It is read in two ways, so it can be there twice.
        let one = &found[0];
        assert!(
            found.iter().all(|read| read.payload == one.payload),
            "{found:?}"
        );
        let says = one.payload;
        assert_eq!((says.run_id, says.frame_id), (RUN, slot as u32));
        assert_eq!(says.gen_ts_ns, 1_798_041_600_000_000_000 + slot as i64);
        // In the corner where the release test looks for the code of the strih.
        let place = slot_for_run_id(RUN).and_then(|at| slot_rect(at, size.width, size.height));
        let place = place.unwrap();
        let across = f64::from(place.x)..f64::from(place.x + place.w);
        let down = f64::from(place.y)..f64::from(place.y + place.h);
        assert!(
            across.contains(&one.cx) && down.contains(&one.cy),
            "{one:?}"
        );
    }
    assert!(read(first + 3, Some(false)).await.is_empty());
}

#[tokio::test]
async fn the_views_get_what_the_program_was_made_of() {
    let (mut program, link) = program(Choice::Software);
    assert!(
        program.moment(Shown::default()).is_none(),
        "nothing was made yet"
    );
    let bytes = captured(1, 0);
    let picture = program.mixing().shelf().keep(&SIZE.split(&bytes).unwrap());
    let shown = Shown {
        cameras: vec![camera("cam1", Some(picture.unwrap()), Signal::Ok)],
        ..Shown::default()
    };
    program.make(due(0), &shown, |_| ()).unwrap();
    let first = program.moment(shown.clone()).unwrap();
    assert_eq!(first.grid_ns, 700);
    assert!(first.has_card && first.program.fade.is_none());
    let picture = first.program.first.picture.picture();
    assert_eq!(picture, SIZE.split(&bytes).unwrap());
    assert_eq!(first.shown.cameras.len(), 1);
    assert_eq!(first.state.sources[0].signal, Signal::Ok);

    program.make(due(3), &shown, |_| ()).unwrap();
    let second = program.moment(shown.clone()).unwrap();
    assert_eq!(second.frame, first.frame + 4);
    assert_eq!(second.state.health.missed, 3);
    program.make(due(0), &shown, |_| ()).unwrap();
    let next = program.moment(shown.clone()).unwrap();
    assert!(Arc::ptr_eq(&second.state, &next.state), "nothing changed");

    let preview = r#"{"name":"preview","args":{"source":"cam5"}}"#;
    let mut asked = pin!(link.command(serde_json::from_str(preview).unwrap()));
    assert!(asked.as_mut().now_or_never().is_none());
    program.make(due(0), &shown, |_| ()).unwrap();
    let third = program.moment(shown.clone()).unwrap();
    assert_eq!(third.state.preview.as_str(), "cam5");

    let channel = ChannelLevel {
        peak_db: -9.0,
        held_db: -3.0,
    };
    let level = Level {
        channels: [channel; 2],
        lufs: Some(-18.0),
    };
    assert_eq!(third.level, None);
    let mut told = pin!(link.tell(Told::Level(level)));
    assert!(told.as_mut().now_or_never().is_none());
    program.make(due(0), &shown, |_| ()).unwrap();
    assert_eq!(program.moment(shown).unwrap().level, Some(level));
}

#[tokio::test]
async fn the_views_get_the_colours_of_an_own_lut() {
    let (mut program, link) = program(Choice::Software);
    let table = LutTable::of(|_| [0.5; 3]);
    let lut = Lut {
        id: "warm".into(),
        name: "Warm".into(),
        points: 2,
    };
    let mut asked = pin!(link.set_lut(lut, table.clone(), true));
    assert!(asked.as_mut().now_or_never().is_none());
    program.make(due(0), &Shown::default(), |_| ()).unwrap();
    let moment = program.moment(Shown::default()).unwrap();
    assert_eq!(moment.state.luts[0].id, "warm");
    assert_eq!(moment.lut_tables.get("warm"), Some(&table));
}

#[test]
fn every_slot_without_a_program_is_counted() {
    let (mut good, _link) = program(Choice::Software);
    let missed = |program: &mut Program| program.state().health.missed;
    good.make(due(0), &Shown::default(), |_| ()).unwrap();
    assert_eq!(missed(&mut good), 0);
    good.make(due(2), &Shown::default(), |_| ()).unwrap();
    good.make(due(1), &Shown::default(), |_| ()).unwrap();
    assert_eq!(missed(&mut good), 3);
    let at_start = |program: &mut Program| program.state().health.missed_at_start;
    assert_eq!(at_start(&mut good), Some(0));
    for (is_at_start, wanted) in [(true, 2), (false, 2)] {
        let due = Due {
            is_at_start,
            ..due(2)
        };
        good.make(due, &Shown::default(), |_| ()).unwrap();
        assert_eq!(at_start(&mut good), Some(wanted));
    }
    assert_eq!(missed(&mut good), 7);

    // Black in this size has no place in the mix, so there is never a program.
    let setup = Setup {
        choice: Choice::Software,
        size: SIZE,
        pictures: 4,
        layers: 0,
        slots: 2,
    };
    let long = Duration::from_secs(20);
    let mixing = Mixing::start(setup, long, long).unwrap();
    let (mut bad, _link) = of(mixing, Size::FULL_HD);
    for (before, wanted) in [(0, 1), (4, 6)] {
        assert!(bad.make(due(before), &Shown::default(), |_| ()).is_err());
        assert_eq!(missed(&mut bad), wanted);
    }
}

#[test]
fn black_has_one_place_on_each_card() {
    let _end = CardsRest;
    let size = Size::FULL_HD;
    let setup = Setup {
        choice: Choice::Software,
        size,
        pictures: 1,
        layers: 0,
        slots: 2,
    };
    // Without any patience the card is given up soon.
    let again = Duration::from_millis(50);
    let mixing = Mixing::start(setup, Duration::ZERO, again).unwrap();
    let (mut program, _link) = of(mixing, size);
    let end = Instant::now() + Duration::from_secs(20);
    for has_card in [false, true] {
        while program.mixing().has_card() != has_card {
            assert!(Instant::now() < end, "never: {has_card}");
            program.make(due(0), &Shown::default(), |_| {}).unwrap();
        }
    }
    program.make(due(0), &Shown::default(), |_| {}).unwrap();
    let black = program.moment(Shown::default()).unwrap().black;
    assert!(program.mixing().shelf().now().has(&black));
}

/// A page that is white where `covers`, 0 to 255, and black under it.
fn page(program: &Program, id: &str, covers: u8) -> Came<Layer> {
    let long = Duration::from_secs(20);
    let mut layers = program.mixing().shelf().now().layers(long).unwrap();
    let pixels = [covers; 4].repeat(SIZE.bytes() / 2);
    let stride = SIZE.width as usize * 4;
    let layer = layers.make(SIZE, Form::Rgba, stride, &pixels).unwrap();
    Came {
        source: id.into(),
        picture: Some(layer),
        signal: Signal::Ok,
    }
}

/// The lightness of the program, the same everywhere.
fn light(program: &mut Program, shown: &Shown) -> u8 {
    let mut seen = 0;
    let look = |p: &vs_gpu::Picture| {
        seen = p.y[0];
        assert!(p.y.iter().all(|y| *y == seen), "it is not even");
    };
    program.make(due(0), shown, look).unwrap();
    seen
}

#[tokio::test]
async fn cg_and_what_belongs_to_a_source_lie_over_the_cameras() {
    let (mut program, link) = program(Choice::Software);
    let dark = [vec![16; SIZE.bytes() / 2], vec![128; SIZE.bytes() / 2]].concat();
    let dark = program.mixing().shelf().keep(&SIZE.split(&dark).unwrap());
    let dark = dark.unwrap();
    let cameras = ["cam1", "cam3"].map(|id| camera(id, Some(dark.clone()), Signal::Ok));
    let mut shown = Shown {
        cameras: cameras.into(),
        layers: vec![
            page(&program, "presenter", 255),
            page(&program, "moderatori-page", 128),
            page(&program, "bible", 64),
        ],
        ..Shown::default()
    };
    let ask = |command: &str| {
        let (link, command) = (link.clone(), serde_json::from_str(command).unwrap());
        let mut asked = Box::pin(async move { link.command(command).await });
        assert!(asked.as_mut().now_or_never().is_none());
        asked
    };

    // Camera 1 with nothing over it, until the CG is switched on. It comes within 200 ms, 6 slots.
    assert_eq!(light(&mut program, &shown), 16);
    let on = ask(r#"{"name":"cg","args":{"layer":"presenter","on":true,"fadeMs":200}}"#);
    let steps: Vec<_> = (0..8).map(|_| light(&mut program, &shown)).collect();
    assert!(matches!(on.await, Outcome::Done(_)));
    let wanted = [0, 1, 2, 3, 4, 5, 6, 6].map(|n: u32| 16.0 + 219.0 * f64::from(n) / 6.0);
    for (step, wanted) in steps.iter().zip(wanted) {
        assert!((f64::from(*step) - wanted).abs() <= 1.0, "{steps:?}");
    }

    // Moderatori is camera 3 with a page of its own, and never has the CG.
    let cut = ask(r#"{"name":"program","args":{"source":"moderatori","kind":"cut"}}"#);
    let half = light(&mut program, &shown);
    assert!((125..=127).contains(&half), "{half}");
    cut.await;
    // Its page alone, when the camera is gone.
    shown.cameras.clear();
    assert_eq!(light(&mut program, &shown), half);

    // A page alone is over black, with the CG above it.
    let cut = ask(r#"{"name":"program","args":{"source":"bible","kind":"cut"}}"#);
    assert_eq!(light(&mut program, &shown), 235);
    cut.await;
    let off = ask(r#"{"name":"cg","args":{"layer":"presenter","on":false,"fadeMs":0}}"#);
    let quarter = light(&mut program, &shown);
    assert!((70..=72).contains(&quarter), "{quarter}");
    off.await;
}

/// The processor makes the program when the card does not. It has no layers, but the program goes on.
#[tokio::test]
async fn the_processor_makes_the_cameras_alone() {
    let (mut program, link) = program(Choice::Named("no such card".into()));
    let on = r#"{"name":"cg","args":{"layer":"presenter","on":true,"fadeMs":0}}"#;
    let mut asked = pin!(link.command(serde_json::from_str(on).unwrap()));
    assert!(asked.as_mut().now_or_never().is_none());
    // Made on another card, or on this one before it failed.
    let (other, _link) = self::program(Choice::Software);
    let shown = Shown {
        cameras: Vec::new(),
        layers: vec![page(&other, "presenter", 255)],
        ..Shown::default()
    };
    assert_eq!(light(&mut program, &shown), 16);
    assert_eq!(program.mixing().by_processor(), 1);
}
