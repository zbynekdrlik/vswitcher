//! A real sender and a real receiver of vstack over the loopback.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use camera_box_jxs::jxs_recv::ReceiverConfig;
use camera_box_jxs::jxs_send::JxsHandoff;
use vs_api::Signal;
use vs_engine::{Arrived, Camera, Origin, Refused};
use vs_grid::{Slot, Ticks};

use crate::common::*;

fn jxs(at: SocketAddr) -> Origin {
    Origin::JpegXs(ReceiverConfig::new(at))
}

fn first_byte(arrived: &Arrived) -> Result<u8, Refused> {
    Ok(arrived.picture.y[0])
}

#[test]
fn the_program_shows_what_the_camera_captured_in_the_wanted_slot() {
    let at = free_port();
    // The grey returns after 50 slots, so the colour counts how often it did.
    let keep = |arrived: &Arrived| Ok([arrived.picture.y[0], arrived.picture.u[0]]);
    let rounds = |slot: Slot| Slot(slot.0 / 50);
    let camera = Camera::start("cam1", jxs(at), grid(), keep).unwrap();
    assert_eq!(camera.signal(), Signal::Off);
    let sender = sender(at, 1);
    let mut ticks = Ticks::new(grid());
    let mut exact = 0;
    let end = Instant::now() + Duration::from_secs(20);
    while exact < 20 && Instant::now() < end {
        let slot = ticks.wait().slot;
        let wanted = slot.back(DELAY);
        if let Some([y, u]) = camera.take(wanted) {
            let behind = age(y, wanted).unwrap();
            let captured = wanted.back(behind);
            let same_round = age(u, rounds(captured)) == Some(0);
            // A picture that comes more than a second late is shown as it is. Nothing can be said then.
            let on_time = camera.counts().off_clock == 0;
            assert!(same_round || !on_time, "a picture from the future");
            exact += u32::from(behind == 0);
        }
        // Captured at the start of the slot and sent only now.
        thread::sleep(Duration::from_millis(20));
        send(&sender, slot, grey(rounds(slot)));
    }
    let counts = camera.counts();
    assert_eq!(exact, 20, "{counts:?}");
    assert!(counts.new >= 20, "{counts:?}");
    let ages = camera.take_ages().to_string();
    let median: f64 = ages.split('/').next().unwrap().parse().unwrap();
    assert!((20.0..20_000.0).contains(&median), "{ages}");
    // They are told once. The last picture may still be on its way.
    drop(sender);
    let end = Instant::now() + Duration::from_secs(20);
    while camera.take_ages().to_string() != "-" {
        assert!(Instant::now() < end, "they are told again and again");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_picture_that_finds_no_place_is_left_out_until_there_is_one() {
    let at = free_port();
    let answer = Arc::new(Mutex::new(Err(Refused::Full)));
    let keep = {
        let answer = Arc::clone(&answer);
        move |_: &Arrived| answer.lock().unwrap().clone()
    };
    let camera = Camera::start("cam1", jxs(at), grid(), keep).unwrap();
    let sender = sender(at, 1);
    let mut ticks = Ticks::new(grid());
    for _ in 0..10 {
        let slot = ticks.wait().slot;
        assert_eq!(camera.take(slot.back(DELAY)), None);
        send(&sender, slot, 128);
    }
    *answer.lock().unwrap() = Ok("kept");
    let end = Instant::now() + Duration::from_secs(10);
    let mut shown = None;
    while shown.is_none() && Instant::now() < end {
        let slot = ticks.wait().slot;
        shown = camera.take(slot.back(DELAY));
        send(&sender, slot, 128);
    }
    assert_eq!(shown, Some("kept"));
}

#[test]
fn a_port_in_use_is_told_with_the_camera_and_the_port() {
    let at = free_port();
    let first = Camera::start("cam1", jxs(at), grid(), first_byte).unwrap();
    let error = Camera::start("cam2", jxs(at), grid(), first_byte).unwrap_err();
    let error = format!("{error:#}");
    assert!(error.starts_with(&format!("cam2: {at}: ")), "{error}");
    drop(first);
    // The port is free as soon as the camera is gone.
    Camera::start("cam2", jxs(at), grid(), first_byte).unwrap();
}

#[test]
fn a_camera_stops_soon() {
    let camera = Camera::start("cam1", jxs(free_port()), grid(), first_byte).unwrap();
    thread::sleep(Duration::from_millis(20));
    let start = Instant::now();
    drop(camera);
    assert!(start.elapsed() < Duration::from_secs(2));
}

/// Sends the pictures of a camera until `done`.
fn send_until(sender: &JxsHandoff, mut done: impl FnMut(Slot) -> bool) {
    let mut ticks = Ticks::new(grid());
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let slot = ticks.wait().slot;
        send(sender, slot, 128);
        if done(slot) {
            return;
        }
        assert!(Instant::now() < end, "it did not come");
    }
}

#[test]
fn a_spare_camera_with_another_number_is_taken() {
    let port = free_port();
    let keep = |_: &Arrived| Ok(());
    let camera = Camera::start("cam1", jxs(port), grid(), keep).unwrap();
    let works = |slot: Slot| {
        camera.take(slot.back(DELAY));
        matches!(camera.signal(), Signal::Ok | Signal::Late)
    };
    send_until(&sender(port, 5), works);
    // The box broke, and this one took its place.
    let mut ticks = Ticks::new(grid());
    while works(ticks.wait().slot) {}
    send_until(&sender(port, 6), works);
}

#[test]
fn a_picture_that_breaks_the_receiver_costs_only_a_moment() {
    let port = free_port();
    let mut seen = 0;
    let keep = move |_: &Arrived| {
        seen += 1;
        assert_ne!(seen, 5, "this one breaks it");
        Ok(seen)
    };
    let camera = Camera::start("cam1", jxs(port), grid(), keep).unwrap();
    send_until(&sender(port, 1), |slot| {
        camera.take(slot.back(DELAY)).is_some_and(|seen| seen > 10)
    });
}

#[test]
fn a_receiver_that_always_breaks_is_opened_once_a_second() {
    let port = free_port();
    let broken = Arc::new(AtomicU32::new(0));
    let keep = {
        let broken = Arc::clone(&broken);
        move |_: &Arrived| -> Result<(), Refused> {
            broken.fetch_add(1, Ordering::Relaxed);
            panic!("every one breaks it")
        }
    };
    let camera = Camera::start("cam1", jxs(port), grid(), keep).unwrap();
    let start = Instant::now();
    send_until(&sender(port, 1), |_| broken.load(Ordering::Relaxed) == 4);
    // The first of them came at once.
    assert!(start.elapsed() > Duration::from_secs(3));
    let start = Instant::now();
    drop(camera);
    assert!(start.elapsed() < Duration::from_millis(500), "it rested");
}
