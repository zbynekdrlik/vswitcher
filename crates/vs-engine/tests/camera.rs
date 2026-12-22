//! A real sender and a real receiver of vstack over the loopback.

mod common;

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use camera_box_jxs::jxs_recv::ReceiverConfig;
use svt_jpegxs_sys::YuvPlanes;
use vs_api::Signal;
use vs_engine::{Camera, Refused, Ticks};

use common::*;

fn first_byte(planes: &YuvPlanes) -> Result<u8, Refused> {
    Ok(planes.y()[0])
}

#[test]
fn the_program_shows_what_the_camera_captured_in_the_wanted_slot() {
    let at = free_port();
    let camera = Camera::start("cam1", ReceiverConfig::new(at), grid(), first_byte).unwrap();
    assert_eq!(camera.signal(), Signal::Off);
    let sender = sender(at, 1);
    let mut ticks = Ticks::new(grid());
    let mut exact = 0;
    let end = Instant::now() + Duration::from_secs(10);
    while exact < 20 && Instant::now() < end {
        let slot = ticks.wait().slot;
        let wanted = slot.back(DELAY);
        if let Some(shown) = camera.take(wanted) {
            let age = age(shown, wanted).unwrap();
            assert!(age < 25, "a picture from the future");
            exact += u32::from(age == 0);
        }
        send(&sender, slot, 128);
    }
    assert_eq!(exact, 20, "{:?}", camera.counts());
    assert_eq!(camera.counts().off_clock, 0);
}

#[test]
fn a_picture_that_finds_no_place_is_left_out_until_there_is_one() {
    let at = free_port();
    let answer = Arc::new(Mutex::new(Err(Refused::Full)));
    let keep = {
        let answer = Arc::clone(&answer);
        move |_: &YuvPlanes| answer.lock().unwrap().clone()
    };
    let camera = Camera::start("cam1", ReceiverConfig::new(at), grid(), keep).unwrap();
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
    let first = Camera::start("cam1", ReceiverConfig::new(at), grid(), first_byte).unwrap();
    let error = Camera::start("cam2", ReceiverConfig::new(at), grid(), first_byte)
        .unwrap_err()
        .to_string();
    assert!(error.starts_with(&format!("cam2 at {at}: ")), "{error}");
    drop(first);
    // The port is free as soon as the camera is gone.
    Camera::start("cam2", ReceiverConfig::new(at), grid(), first_byte).unwrap();
}

#[test]
fn a_camera_stops_soon() {
    let camera =
        Camera::start("cam1", ReceiverConfig::new(free_port()), grid(), first_byte).unwrap();
    thread::sleep(Duration::from_millis(20));
    let start = Instant::now();
    drop(camera);
    assert!(start.elapsed() < Duration::from_secs(2));
}
