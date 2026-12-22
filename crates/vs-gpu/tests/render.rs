//! The program from the card, on the Vulkan that computes on the processor. Without that driver
//! (Ubuntu: `mesa-vulkan-drivers`) these tests fail.

use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use vs_gpu::{Choice, Error, Inputs, Picture, Plan, Renderer, Setup, Share, Size, cpu};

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

fn open(size: Size, inputs: usize, slots: usize) -> (Inputs, Renderer) {
    vs_gpu::open(&Setup {
        choice: Choice::Software,
        size,
        inputs,
        slots,
    })
    .expect("Vulkan on the processor")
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

fn reference(size: Size, first: &[u8], second: &[u8], share: Share) -> Vec<u8> {
    let mut program = vec![0; size.bytes()];
    let (first, second) = (size.split(first).unwrap(), size.split(second).unwrap());
    let mut planes = size.split_mut(&mut program).unwrap();
    cpu::mix(size, &first, Some((&second, share)), &mut planes).unwrap();
    program
}

#[test]
fn a_cut_is_the_picture_of_the_camera() {
    let size = Size::FULL_HD;
    let (inputs, mut renderer) = open(size, 2, 2);
    let cameras = [noise(size, 1), noise(size, 2)];
    for (input, camera) in cameras.iter().enumerate() {
        inputs
            .write(0, input, &size.split(camera).unwrap())
            .unwrap();
    }
    for (input, camera) in cameras.iter().enumerate() {
        renderer.render(0, &Plan::cut(input)).unwrap();
        let program = renderer.finish(0, PATIENCE).unwrap();
        assert!(bytes(&program.picture) == *camera, "input {input}");
    }
}

#[test]
fn a_fade_is_right_for_every_pair_of_bytes_at_every_frame() {
    const FRAMES: u64 = 30;
    let (inputs, mut renderer) = open(PAIRS, 2, 3);
    let from: Vec<u8> = (0..PAIRS.bytes()).map(|i| i as u8).collect();
    let to: Vec<u8> = (0..PAIRS.bytes()).map(|i| (i >> 8) as u8).collect();
    for frame in 0..=FRAMES {
        inputs
            .write(frame, 0, &PAIRS.split(&from).unwrap())
            .unwrap();
        inputs.write(frame, 1, &PAIRS.split(&to).unwrap()).unwrap();
        let share = Share::of(frame, FRAMES);
        renderer.render(frame, &Plan::fade(0, 1, share)).unwrap();
        let program = bytes(&renderer.finish(frame, PATIENCE).unwrap().picture);

        assert!(
            program == reference(PAIRS, &from, &to, share),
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
    let (inputs, mut renderer) = open(size, 3, 1);
    let (from, to) = (noise(size, 3), noise(size, 4));
    inputs.write(7, 2, &size.split(&from).unwrap()).unwrap();
    inputs.write(7, 0, &size.split(&to).unwrap()).unwrap();
    let share = Share::of(1, 3);
    renderer.render(7, &Plan::fade(2, 0, share)).unwrap();
    let program = renderer.finish(7, PATIENCE).unwrap();
    assert!(bytes(&program.picture) == reference(size, &from, &to, share));
}

#[test]
fn a_picture_faded_into_itself_stays() {
    let (inputs, mut renderer) = open(SMALL, 1, 1);
    let camera = noise(SMALL, 5);
    inputs.write(0, 0, &SMALL.split(&camera).unwrap()).unwrap();
    renderer
        .render(0, &Plan::fade(0, 0, Share::of(1, 2)))
        .unwrap();
    let program = renderer.finish(0, PATIENCE).unwrap();
    assert_eq!(bytes(&program.picture), camera);
}

#[test]
fn slots_in_flight_keep_their_own_pictures() {
    const SLOTS: u64 = 4;
    const CAMERAS: usize = 3;
    let (inputs, mut renderer) = open(SMALL, CAMERAS, SLOTS as usize);
    let camera = |slot: u64, input: usize| noise(SMALL, 100 + slot * 10 + input as u64);
    for round in 0..5 {
        let slots = round * SLOTS..(round + 1) * SLOTS;
        // Every camera brings its pictures on its own thread, as the decoders do.
        thread::scope(|scope| {
            for input in 0..CAMERAS {
                let (inputs, slots) = (inputs.clone(), slots.clone());
                scope.spawn(move || {
                    for slot in slots {
                        let picture = camera(slot, input);
                        inputs
                            .write(slot, input, &SMALL.split(&picture).unwrap())
                            .unwrap();
                    }
                });
            }
        });
        let from = |slot: u64| (slot % CAMERAS as u64) as usize;
        let to = |slot: u64| (from(slot) + 1) % CAMERAS;
        let share = |slot: u64| Share::of(slot % SLOTS, SLOTS);
        for slot in slots.clone() {
            renderer
                .render(slot, &Plan::fade(from(slot), to(slot), share(slot)))
                .unwrap();
        }
        for slot in slots.rev() {
            let program = renderer.finish(slot, PATIENCE).unwrap();
            let (from, to) = (camera(slot, from(slot)), camera(slot, to(slot)));
            assert!(
                bytes(&program.picture) == reference(SMALL, &from, &to, share(slot)),
                "slot {slot}"
            );
        }
    }
}

#[test]
fn a_plan_needs_the_pictures_of_its_slot() {
    let (inputs, mut renderer) = open(SMALL, 3, 2);
    let camera = noise(SMALL, 6);
    let picture = SMALL.split(&camera).unwrap();
    inputs.write(0, 0, &picture).unwrap();
    inputs.write(2, 1, &picture).unwrap();

    let half = Share::of(1, 2);
    let missing = |result: Result<(), Error>| match result {
        Err(Error::NoPicture { slot, input }) => (slot, input),
        other => panic!("{other:?}"),
    };
    // Input 0 only has the picture of an older slot in the same place.
    assert_eq!(missing(renderer.render(2, &Plan::cut(0))), (2, 0));
    assert_eq!(missing(renderer.render(2, &Plan::fade(1, 0, half))), (2, 0));
    assert_eq!(missing(renderer.render(2, &Plan::fade(0, 1, half))), (2, 0));
    assert!(matches!(
        renderer.finish(2, PATIENCE),
        Err(Error::NotRendered { slot: 2 })
    ));
    assert!(matches!(
        renderer.render(2, &Plan::cut(3)),
        Err(Error::NoInput { input: 3 })
    ));

    // A refused plan leaves everything usable.
    renderer.render(2, &Plan::cut(1)).unwrap();
    let program = renderer.finish(2, PATIENCE).unwrap();
    assert_eq!(bytes(&program.picture), camera);
}

#[test]
fn a_place_belongs_to_the_newest_slot() {
    let (inputs, mut renderer) = open(SMALL, 1, 2);
    let (old, new) = (noise(SMALL, 7), noise(SMALL, 8));
    let (old, new) = (SMALL.split(&old).unwrap(), SMALL.split(&new).unwrap());
    inputs.write(3, 0, &old).unwrap();
    // The same slot once more is a correction.
    inputs.write(3, 0, &new).unwrap();
    assert!(matches!(
        inputs.write(1, 0, &old),
        Err(Error::TooLate { slot: 1, input: 0 })
    ));
    renderer.render(3, &Plan::cut(0)).unwrap();
    assert_eq!(renderer.finish(3, PATIENCE).unwrap().picture, new);

    inputs.write(5, 0, &old).unwrap();
    renderer.render(5, &Plan::cut(0)).unwrap();
    assert!(matches!(
        renderer.finish(3, PATIENCE),
        Err(Error::NotRendered { slot: 3 })
    ));
    assert_eq!(renderer.finish(5, PATIENCE).unwrap().picture, old);
}

#[test]
fn wrong_pictures_are_refused() {
    let (inputs, _renderer) = open(SMALL, 2, 1);
    let picture = noise(PAIRS, 9);
    assert!(matches!(
        inputs.write(0, 0, &PAIRS.split(&picture).unwrap()),
        Err(Error::WrongPlanes(SMALL))
    ));
    let picture = noise(SMALL, 9);
    assert!(matches!(
        inputs.write(0, 2, &SMALL.split(&picture).unwrap()),
        Err(Error::NoInput { input: 2 })
    ));
}

#[test]
fn what_cannot_be_opened_is_an_error() {
    let open = |choice, size, inputs, slots| {
        vs_gpu::open(&Setup {
            choice,
            size,
            inputs,
            slots,
        })
        .err()
    };
    let odd = Size {
        width: 63,
        height: 36,
    };
    match open(Choice::Named("no such card".into()), SMALL, 1, 1) {
        Some(Error::NoCard { found, .. }) => {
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
    for (inputs, slots) in [(0, 1), (1, 0)] {
        assert!(matches!(
            open(Choice::Software, SMALL, inputs, slots),
            Some(Error::NothingToOpen)
        ));
    }
}

#[test]
fn the_card_says_what_it_did() {
    let size = Size::FULL_HD;
    let (inputs, mut renderer) = open(size, 2, 1);
    assert!(renderer.card().contains("llvmpipe"), "{}", renderer.card());
    let camera = noise(size, 10);
    for input in 0..2 {
        inputs
            .write(0, input, &size.split(&camera).unwrap())
            .unwrap();
    }
    let started = Instant::now();
    renderer
        .render(0, &Plan::fade(0, 1, Share::of(1, 2)))
        .unwrap();
    let times = renderer.finish(0, PATIENCE).unwrap().times.unwrap();
    let whole = started.elapsed();
    for part in [times.upload, times.mix, times.download] {
        assert!(!part.is_zero(), "{times:?}");
    }
    assert!(
        times.upload + times.mix + times.download <= whole,
        "{times:?} of {whole:?}"
    );
}

#[test]
fn letting_go_gives_everything_back() {
    const INPUTS: usize = 8;
    const SLOTS: usize = 4;
    let size = Size::FULL_HD;
    // The address space in bytes, the threads and the open files of this process.
    let held = || {
        let status = fs::read_to_string("/proc/self/status").unwrap();
        let value = |key: &str| -> usize {
            let line = status.lines().find(|line| line.starts_with(key)).unwrap();
            line.split_whitespace().nth(1).unwrap().parse().unwrap()
        };
        let files = fs::read_dir("/proc/self/fd").unwrap().count();
        (value("VmSize:") * 1024, value("Threads:"), files)
    };
    // What the driver keeps for the next time is there after the first.
    drop(open(size, INPUTS, SLOTS));
    let (memory, threads, files) = held();
    for _ in 0..3 {
        drop(open(size, INPUTS, SLOTS));
    }
    let ring = INPUTS * SLOTS * size.bytes();
    let started = Instant::now();
    // A thread that ended is counted for a moment longer.
    while held().1 > threads && started.elapsed() < PATIENCE {
        thread::sleep(Duration::from_millis(10));
    }
    let now = held();
    assert!(now.0 < memory + ring, "{now:?}, before {memory}");
    assert_eq!((now.1, now.2), (threads, files));
}
