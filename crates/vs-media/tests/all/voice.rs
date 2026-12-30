//! The sound of the program for the server, which gives it to the pages.

use std::f32::consts::TAU;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use opus::{Channels, Decoder};
use tempfile::tempdir;
use tokio::runtime::Runtime;
use tokio::time::timeout;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use vs_media::{RATE, Tape, Voice, place};

use crate::sound::{hum, play, value};
use crate::vswitcher::{LIMIT, Vswitcher};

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

/// Nobody hears late what was on the tape while no sound came.
#[test]
fn after_a_silence_it_goes_on_with_what_is_now() {
    let folder = tempdir().unwrap();
    let socket = folder.path().join("sound.sock");
    let ends = Arc::new(AtomicBool::new(false));
    let tape = hum(&ends, EVERY);
    let voice = Voice::at(&socket, Arc::clone(&tape)).unwrap();
    voice.sounds(true);
    let mut listener = UnixStream::connect(&socket).unwrap();
    hear(&mut listener, 1);
    voice.sounds(false);
    // What was on its way.
    let within = Some(Duration::from_millis(300));
    listener.set_read_timeout(within).unwrap();
    while listener.read(&mut [0; 65_536]).is_ok() {}
    let now = || place(i64::try_from(jiff::Timestamp::now().as_nanosecond()).unwrap());
    let from = now();
    voice.sounds(true);
    let first = hear(&mut listener, 1)[0][0];
    // It waits for 10 ms at most, and the tape is written every 5.
    let heard = (from - 4_800..now()).any(|at| value(at) == first);
    assert!(heard, "it is from before");
    ends.store(true, Ordering::Relaxed);
}

/// The whole way, with the server that vswitcher has.
#[test]
fn a_page_hears_what_is_on_the_tape_and_is_told_when_nothing_comes() {
    let folder = tempdir().unwrap();
    let socket = folder.path().join("sound.sock");
    let ends = Arc::new(AtomicBool::new(false));
    // 1 kHz, half as loud on the right.
    let tape = play(&ends, EVERY, |at| {
        let wave = 0.5 * (TAU * (at % 48) as f32 / 48.0).sin();
        [wave, wave / 2.0]
    });
    let voice = Voice::at(&socket, tape).unwrap();
    voice.sounds(true);
    let vswitcher = Vswitcher::with_sound(socket);
    let page = async {
        let at = format!("ws://{}/api/v1/listen/program", vswitcher.address);
        let mut page = connect_async(at).await.unwrap().0;
        let mut decoder = Decoder::new(RATE, Channels::Stereo).unwrap();
        let (mut peaks, mut came) = ([0.0f32; 2], 0);
        while came < 50 {
            let Message::Binary(packet) = page.next().await.unwrap().unwrap() else {
                continue;
            };
            let mut sound = [[0.0; 2]; 960];
            let count = decoder.decode_float(&packet, sound.as_flattened_mut(), false);
            assert_eq!(count.unwrap(), sound.len());
            came += 1;
            // A decoder begins softly.
            for sample in sound.iter().filter(|_| came > 5) {
                peaks = [0, 1].map(|side| peaks[side].max(sample[side].abs()));
            }
        }
        let is_near = |side: usize, wanted: f32| (peaks[side] - wanted).abs() < 0.03;
        assert!(is_near(0, 0.5) && is_near(1, 0.25), "{peaks:?}");

        voice.sounds(false);
        let words = "zvuk z pultu neprichádza";
        while page.next().await.unwrap().unwrap() != Message::text(words) {}
        voice.sounds(true);
        while !page.next().await.unwrap().unwrap().is_binary() {}
    };
    let runtime = Runtime::new().unwrap();
    let ended = runtime.block_on(async { timeout(LIMIT, page).await });
    ended.expect("it does not come");
    ends.store(true, Ordering::Relaxed);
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
