//! The program from the card, on the Vulkan that computes on the processor. Without that driver
//! (Ubuntu: `mesa-vulkan-drivers`) these tests fail.

use std::fs;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use vs_gpu::{Choice, Code, Error, Inputs, Kept, Picture, Plan, Renderer, Setup, Share, Size, cpu};

/// Every pair of two bytes has a place in a picture of this size.
const PAIRS: Size = Size {
    width: 256,
    height: 128,
};
const SMALL: Size = Size {
    width: 64,
    height: 36,
};
/// Long enough for a busy computer; a test that needs it all fails.
const PATIENCE: Duration = Duration::from_secs(20);

fn open(size: Size, pictures: usize, slots: usize) -> (Inputs, Renderer) {
    vs_gpu::open(&Setup {
        choice: Choice::Software,
        size,
        pictures,
        layers: 0,
        slots,
    })
    .expect("Vulkan on the processor")
}

fn keep(inputs: &Inputs, size: Size, bytes: &[u8]) -> Kept {
    inputs.keep(&size.split(bytes).unwrap()).unwrap()
}

/// A picture without a pattern, another one for every number.
fn noise(size: Size, number: u64) -> Vec<u8> {
    let mut state = number.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..size.bytes())
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        })
        .collect()
}

fn bytes(picture: &Picture) -> Vec<u8> {
    [picture.y, picture.u, picture.v].concat()
}

fn reference(plan: &Plan) -> Vec<u8> {
    let size = plan.first.picture.size();
    let mut program = vec![0; size.bytes()];
    cpu::mix(plan, &mut size.split_mut(&mut program).unwrap()).unwrap();
    program
}

#[test]
fn a_cut_is_the_picture_of_the_camera() {
    let size = Size::FULL_HD;
    let (inputs, mut renderer) = open(size, 2, 1);
    let cameras = [noise(size, 1), noise(size, 2)];
    let kept = cameras.each_ref().map(|c| keep(&inputs, size, c));
    for (kept, camera) in kept.into_iter().zip(&cameras) {
        assert!(bytes(&kept.picture()) == *camera);
        renderer.render(0, Plan::cut(kept)).unwrap();
        let program = renderer.finish(0, PATIENCE).unwrap();
        assert!(bytes(&program.picture) == *camera);
    }
}

#[test]
fn a_fade_is_right_for_every_pair_of_bytes_at_every_frame() {
    const FRAMES: u64 = 30;
    let (inputs, mut renderer) = open(PAIRS, 2, 3);
    let from: Vec<u8> = (0..PAIRS.bytes()).map(|i| i as u8).collect();
    let to: Vec<u8> = (0..PAIRS.bytes()).map(|i| (i >> 8) as u8).collect();
    let kept = [&from, &to].map(|bytes| keep(&inputs, PAIRS, bytes));
    for frame in 0..=FRAMES {
        let share = Share::of(frame, FRAMES);
        let plan = Plan::fade(kept[0].clone(), kept[1].clone(), share);
        let reference = reference(&plan);
        renderer.render(frame, plan).unwrap();
        let program = bytes(&renderer.finish(frame, PATIENCE).unwrap().picture);

        assert!(
            program == reference,
            "frame {frame} is not what the processor makes"
        );
        // The reference itself, against the plain formula.
        let share = frame as f64 / FRAMES as f64;
        for ((got, from), to) in program.iter().zip(&from).zip(&to) {
            let exact = f64::from(*from) * (1.0 - share) + f64::from(*to) * share;
            assert!(
                (f64::from(*got) - exact).abs() < 0.51,
                "frame {frame}: {from} and {to} gave {got}"
            );
        }
        match frame {
            0 => assert!(program == from, "the fade does not start with the first"),
            FRAMES => assert!(program == to, "the fade does not end with the second"),
            _ => {}
        }
    }
}

#[test]
fn a_fade_covers_a_whole_picture() {
    let size = Size::FULL_HD;
    let (inputs, mut renderer) = open(size, 2, 1);
    let from = keep(&inputs, size, &noise(size, 3));
    let to = keep(&inputs, size, &noise(size, 4));
    let plan = Plan::fade(from, to, Share::of(1, 3));
    let reference = reference(&plan);
    renderer.render(7, plan).unwrap();
    let program = renderer.finish(7, PATIENCE).unwrap();
    assert!(bytes(&program.picture) == reference);
}

/// It is not a layer: a fade under it goes on, and the slots before and after are without it.
#[test]
fn a_code_covers_a_part_of_the_finished_program() {
    let side = Size {
        width: 302,
        height: 302,
    };
    let code = |level: u8| {
        let luma = (0..302 * 302).map(|i| (i % 200) as u8 + level).collect();
        Some(Arc::new(Code::new(40, 738, side, luma).unwrap()))
    };
    let size = Size::FULL_HD;
    let (inputs, mut renderer) = open(size, 2, 4);
    let [a, b] = [6, 7].map(|number| keep(&inputs, size, &noise(size, number)));
    let fade = Plan::fade(a.clone(), b, Share::of(1, 3));
    let clean = reference(&fade);
    let plans = [None, code(16), code(40), None].map(|code| Plan {
        code,
        ..fade.clone()
    });
    for (slot, plan) in plans.iter().enumerate() {
        renderer.render(slot as u64, plan.clone()).unwrap();
    }
    let programs: Vec<Vec<u8>> = (0..4)
        .map(|slot| bytes(&renderer.finish(slot, PATIENCE).unwrap().picture))
        .collect();
    for (program, plan) in programs.iter().zip(&plans) {
        assert!(*program == reference(plan));
    }
    assert!(programs[0] == clean && programs[3] == clean);

    let split = |bytes| size.split(bytes).unwrap();
    let (picture, clean) = (split(&programs[1]), split(&clean));
    let at = |x: usize, y: usize| y * 1920 + x;
    assert_eq!(picture.y[at(40, 738)], 16);
    assert_eq!(picture.y[at(341, 1039)], ((302 * 302 - 1) % 200 + 16) as u8);
    assert_eq!([picture.u, picture.v].map(|c| c[at(40, 738) / 2]), [128; 2]);
    let others = |plane: &[u8], y: usize| [plane[at(38, y)], plane[at(342, y)]];
    assert_eq!(others(picture.y, 800), others(clean.y, 800));

    // It has to be inside, and the card says so as the processor does.
    let outside = Code::new(1620, 738, side, vec![0; 302 * 302]).unwrap();
    let plan = Plan {
        code: Some(Arc::new(outside)),
        ..Plan::cut(a)
    };
    let mut own = vec![0; size.bytes()];
    let mixed = cpu::mix(&plan, &mut size.split_mut(&mut own).unwrap());
    assert!(matches!(mixed, Err(Error::WrongPixels(_))));
    assert!(matches!(
        renderer.render(4, plan),
        Err(Error::WrongPixels(_))
    ));
}

#[test]
fn a_picture_faded_into_itself_stays() {
    let (inputs, mut renderer) = open(SMALL, 1, 1);
    let camera = noise(SMALL, 5);
    let kept = keep(&inputs, SMALL, &camera);
    let plan = Plan::fade(kept.clone(), kept, Share::of(1, 3));
    renderer.render(0, plan).unwrap();
    let program = renderer.finish(0, PATIENCE).unwrap();
    assert_eq!(bytes(&program.picture), camera);
}

#[test]
fn slots_in_flight_keep_their_own_pictures() {
    const SLOTS: u64 = 4;
    const CAMERAS: usize = 3;
    // The slots of the round before still hold two pictures each.
    let (inputs, mut renderer) = open(SMALL, (CAMERAS + 2) * SLOTS as usize, SLOTS as usize);
    let camera = |slot: u64, input: usize| noise(SMALL, 100 + slot * 10 + input as u64);
    for round in 0..5 {
        let slots = round * SLOTS..(round + 1) * SLOTS;
        // Every camera brings its pictures on its own thread, as the decoders do.
        let kept: Vec<Vec<Kept>> = thread::scope(|scope| {
            let threads: Vec<_> = (0..CAMERAS)
                .map(|input| {
                    let (inputs, slots) = (inputs.clone(), slots.clone());
                    scope.spawn(move || {
                        slots
                            .map(|slot| keep(&inputs, SMALL, &camera(slot, input)))
                            .collect()
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        let plan = |slot: u64| {
            let from = (slot % CAMERAS as u64) as usize;
            let picture = |input: usize| kept[input][(slot % SLOTS) as usize].clone();
            let share = Share::of(slot % SLOTS, SLOTS);
            Plan::fade(picture(from), picture((from + 1) % CAMERAS), share)
        };
        for slot in slots.clone() {
            renderer.render(slot, plan(slot)).unwrap();
        }
        for slot in slots.rev() {
            let program = renderer.finish(slot, PATIENCE).unwrap();
            assert!(
                bytes(&program.picture) == reference(&plan(slot)),
                "slot {slot}"
            );
        }
    }
}

#[test]
fn a_picture_stays_until_nobody_needs_it() {
    let (inputs, mut renderer) = open(SMALL, 2, 1);
    let stands = noise(SMALL, 6);
    let last = keep(&inputs, SMALL, &stands);
    // The camera stopped long ago, and the others go on.
    for slot in 0..20 {
        let other = noise(SMALL, 100 + slot);
        let kept = keep(&inputs, SMALL, &other);
        assert!(matches!(
            inputs.keep(&SMALL.split(&other).unwrap()),
            Err(Error::Full)
        ));
        drop(kept);
    }
    renderer.render(20, Plan::cut(last)).unwrap();
    let program = renderer.finish(20, PATIENCE).unwrap();
    assert_eq!(bytes(&program.picture), stands);
}

#[test]
fn a_picture_of_another_card_is_refused() {
    let (inputs, mut renderer) = open(SMALL, 1, 1);
    let picture = noise(SMALL, 7);
    let own = keep(&inputs, SMALL, &picture);
    let (others, _renderer) = open(SMALL, 1, 1);
    let half = Share::of(1, 2);
    for foreign in [others, Inputs::without_card(SMALL, 1).unwrap()] {
        let foreign = keep(&foreign, SMALL, &picture);
        assert_eq!(format!("{foreign:?}"), format!("Kept({SMALL} at 0)"));
        for plan in [
            Plan::cut(foreign.clone()),
            Plan::fade(own.clone(), foreign.clone(), half),
            Plan::fade(foreign, own.clone(), half),
        ] {
            assert_eq!(reference(&plan), picture, "the processor takes any");
            assert!(matches!(renderer.render(0, plan), Err(Error::OtherCard)));
        }
    }
    assert!(matches!(
        renderer.finish(0, PATIENCE),
        Err(Error::NotRendered { slot: 0 })
    ));
    // A refused plan leaves everything usable.
    renderer.render(0, Plan::cut(own)).unwrap();
    let program = renderer.finish(0, PATIENCE).unwrap();
    assert_eq!(bytes(&program.picture), picture);
}

#[test]
fn a_place_belongs_to_the_newest_slot() {
    let (inputs, mut renderer) = open(SMALL, 2, 2);
    let (old, new) = (noise(SMALL, 8), noise(SMALL, 9));
    let kept = [&old, &new].map(|bytes| keep(&inputs, SMALL, bytes));
    let [first, second] = kept;
    renderer.render(3, Plan::cut(first)).unwrap();
    assert_eq!(bytes(&renderer.finish(3, PATIENCE).unwrap().picture), old);
    renderer.render(5, Plan::cut(second)).unwrap();
    assert!(matches!(
        renderer.finish(3, PATIENCE),
        Err(Error::NotRendered { slot: 3 })
    ));
    assert_eq!(bytes(&renderer.finish(5, PATIENCE).unwrap().picture), new);
}

#[test]
fn wrong_pictures_are_refused() {
    let (inputs, _renderer) = open(SMALL, 1, 1);
    let picture = noise(PAIRS, 10);
    assert!(matches!(
        inputs.keep(&PAIRS.split(&picture).unwrap()),
        Err(Error::WrongPlanes(SMALL))
    ));
    // It took no place.
    keep(&inputs, SMALL, &noise(SMALL, 10));
}

#[test]
fn what_cannot_be_opened_is_an_error() {
    let open = |choice, size, pictures, slots| {
        vs_gpu::open(&Setup {
            choice,
            size,
            pictures,
            layers: 0,
            slots,
        })
        .err()
    };
    let odd = Size {
        width: 63,
        height: 36,
    };
    match open(Choice::Named("no such card".into()), SMALL, 1, 1) {
        Some(Error::Card(card_compute::Error::NoCard { found, .. })) => {
            assert!(
                found.iter().any(|name| name.contains("llvmpipe")),
                "{found:?}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        open(Choice::Software, odd, 1, 1),
        Some(Error::UnusableSize(size)) if size == odd
    ));
    for (pictures, slots) in [(0, 1), (1, 0)] {
        assert!(matches!(
            open(Choice::Software, SMALL, pictures, slots),
            Some(Error::NothingToOpen)
        ));
    }
    let without = |size, pictures| Inputs::without_card(size, pictures).err();
    assert!(matches!(without(odd, 1), Some(Error::WrongPlanes(size)) if size == odd));
    assert!(matches!(without(SMALL, 0), Some(Error::NothingToOpen)));
}

#[test]
fn the_card_says_what_it_did() {
    let size = Size::FULL_HD;
    let (inputs, mut renderer) = open(size, 2, 1);
    assert!(renderer.card().contains("llvmpipe"), "{}", renderer.card());
    let [from, to] = [11, 12].map(|number| keep(&inputs, size, &noise(size, number)));
    let started = Instant::now();
    renderer
        .render(0, Plan::fade(from, to, Share::of(1, 2)))
        .unwrap();
    let times = renderer.finish(0, PATIENCE).unwrap().times.unwrap();
    let whole = started.elapsed();
    for part in [times.upload, times.draw, times.download] {
        assert!(!part.is_zero(), "{times:?}");
    }
    assert!(
        times.upload + times.draw + times.download <= whole,
        "{times:?} of {whole:?}"
    );
}

#[test]
fn letting_go_gives_everything_back() {
    const PICTURES: usize = 32;
    const SLOTS: usize = 4;
    let size = Size::FULL_HD;
    // The memory that can be used, in bytes, the threads and the open files of this process. The whole
    // address space is no measure: malloc reserves 64 MB of it at a time, whenever it likes.
    let held = || {
        let status = fs::read_to_string("/proc/self/status").unwrap();
        let value = |key: &str| -> usize {
            let line = status.lines().find(|line| line.starts_with(key)).unwrap();
            line.split_whitespace().nth(1).unwrap().parse().unwrap()
        };
        let files = fs::read_dir("/proc/self/fd").unwrap().count();
        let maps = fs::read_to_string("/proc/self/maps").unwrap();
        let usable = maps.lines().filter_map(|line| {
            let (range, rest) = line.split_once(' ')?;
            let (start, end) = range.split_once('-')?;
            let at = |hex| usize::from_str_radix(hex, 16).unwrap();
            rest.starts_with("rw").then(|| at(end) - at(start))
        });
        (usable.sum::<usize>(), value("Threads:"), files)
    };
    // What the driver keeps for the next time is there after the first.
    drop(open(size, PICTURES, SLOTS));
    let (memory, threads, files) = held();
    for _ in 0..3 {
        drop(open(size, PICTURES, SLOTS));
    }
    let started = Instant::now();
    // A thread that ended is counted for a moment longer, also in the first count.
    while held().1 > threads && started.elapsed() < PATIENCE {
        thread::sleep(Duration::from_millis(10));
    }
    let now = held();
    // Less than a single picture of the three rounds.
    assert!(now.0 < memory + size.bytes(), "{now:?}, before {memory}");
    assert!(now.1 <= threads, "{now:?}, before {threads} threads");
    assert_eq!(now.2, files);
}
