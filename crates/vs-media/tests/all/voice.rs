//! The sound of the program for the server, which gives it to the pages.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use tempfile::tempdir;
use vs_media::{RATE, Tape, Voice, place};

use crate::sound::{hum, value};
use crate::vswitcher::LIMIT;

const EVERY: Duration = Duration::from_millis(5);

/// The next `count` samples, left and right.
fn hear(sound: &mut UnixStream, count: usize) -> Vec<[f32; 2]> {
    let mut bytes = vec![0; count * 8];
    sound.set_read_timeout(Some(LIMIT)).unwrap();
    sound.read_exact(&mut bytes).unwrap();
    let samples = bytes.as_chunks().0.iter().map(|x| f32::from_le_bytes(*x));
    samples.collect::<Vec<_>>().as_chunks().0.to_vec()
}

/// Until nobody is given anything of the tape any more: its owner and who listens at the socket have it always.
fn wait_until_gone(tape: &Arc<Tape>, others: usize) {
    let end = Instant::now() + LIMIT;
    while Arc::strong_count(tape) > others {
        assert!(Instant::now() < end, "somebody still has it");
        thread::sleep(EVERY);
    }
}

#[test]
fn who_listens_gets_every_sample_from_then_on() {
    let folder = tempdir().unwrap();
    let socket = folder.path().join("sound.sock");
    // What a program before left there.
    std::fs::write(&socket, "").unwrap();
    let ends = Arc::new(AtomicBool::new(false));
    let tape = hum(&ends, EVERY);
    let voice = Voice::at(&socket, Arc::clone(&tape)).unwrap();
    voice.sounds(true);
    let now = || i64::try_from(jiff::Timestamp::now().as_nanosecond()).unwrap();
    for _ in 0..2 {
        let from = place(now());
        // Two at once, and each gets all of it.
        let mut both = [(); 2].map(|()| UnixStream::connect(&socket).unwrap());
        for listener in &mut both {
            let sound = hear(listener, RATE as usize / 4);
            // The next one that it can be: what was before is not told.
            let last = place(now());
            let first = (from - 4_800..last).find(|at| value(*at) == sound[0][0]);
            let first = first.expect("it is not from now");
            for (at, sample) in (first..).zip(&sound) {
                assert_eq!(*sample, [value(at), -value(at)], "at {}", at - first);
            }
        }
    }
    ends.store(true, Ordering::Relaxed);
    // This one and the one of the socket.
    wait_until_gone(&tape, 2);
}

#[test]
fn who_takes_nothing_is_let_go() {
    let folder = tempdir().unwrap();
    let socket = folder.path().join("sound.sock");
    let ends = Arc::new(AtomicBool::new(false));
    let tape = hum(&ends, EVERY);
    let voice = Voice::at(&socket, Arc::clone(&tape)).unwrap();
    voice.sounds(true);
    let mut lazy = UnixStream::connect(&socket).unwrap();
    hear(&mut lazy, 1);
    // With the one who writes it.
    wait_until_gone(&tape, 3);
    ends.store(true, Ordering::Relaxed);
    let mut rest = Vec::new();
    lazy.read_to_end(&mut rest).unwrap();
    assert!(lazy.write_all(&[0]).is_err());
}

/// A server that is started anew while the console is silent leaves nobody behind.
#[test]
fn who_goes_while_no_sound_comes_is_gone() {
    let folder = tempdir().unwrap();
    let socket = folder.path().join("sound.sock");
    let ends = Arc::new(AtomicBool::new(false));
    let tape = hum(&ends, EVERY);
    // Nobody says that sound comes.
    let _voice = Voice::at(&socket, Arc::clone(&tape)).unwrap();
    let listener = UnixStream::connect(&socket).unwrap();
    let end = Instant::now() + LIMIT;
    while Arc::strong_count(&tape) < 4 {
        assert!(Instant::now() < end, "nobody gives it anything");
        thread::sleep(EVERY);
    }
    drop(listener);
    wait_until_gone(&tape, 3);
    ends.store(true, Ordering::Relaxed);
}
