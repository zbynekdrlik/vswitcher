//! A real sender and a real receiver of vstack over the loopback.

use std::net::{SocketAddr, UdpSocket};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use camera_box_jxs::jxs_recv::ReceiverConfig;
use camera_box_jxs::jxs_send::{
    BppMode, JxsHandoff, JxsSender, LinkConfig, Offered, RawFrame, RawLayout, SenderOptions,
};
use svt_jpegxs_sys::YuvPlanes;
use vs_api::Signal;
use vs_engine::{Camera, Grid, Refused, Slot, Ticks};

const WIDTH: u32 = 256;
const HEIGHT: u32 = 64;
const DELAY: u64 = 3;

fn grid() -> Grid {
    Grid::new(NonZeroU32::new(30).unwrap())
}

fn free_port() -> SocketAddr {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.local_addr().unwrap()
}

fn sender(target: SocketAddr) -> JxsHandoff {
    JxsSender::start_link(LinkConfig {
        target: target.to_string(),
        camera_id: 1,
        cores: Vec::new(),
        opts: SenderOptions::new(BppMode::Fixed(4), None),
        egress_mark: false,
    })
    .unwrap()
}

/// The grey that a picture of this slot carries. It returns after 50 slots.
fn grey(slot: Slot) -> u8 {
    20 + (slot.0 % 50) as u8 * 4
}

/// Which of the last 50 slots a decoded grey belongs to, as its distance from `slot`.
fn age(grey: u8, slot: Slot) -> u64 {
    let number = (u64::from(grey) + 2 - 20) / 4;
    (slot.0 + 50 - number) % 50
}

fn send(sender: &JxsHandoff, slot: Slot) -> Offered {
    let y = vec![grey(slot); (WIDTH * HEIGHT) as usize];
    let c = vec![128; y.len() / 2];
    sender.offer_raw(&RawFrame {
        layout: RawLayout::I422,
        width: WIDTH,
        height: HEIGHT,
        planes: [&y, &c, &c],
        strides: [WIDTH as usize, WIDTH as usize / 2, WIDTH as usize / 2],
        timecode_100ns: grid().start_of(slot) as i64,
        emit_fps: 30,
    })
}

fn first_byte(planes: &YuvPlanes) -> Result<u8, Refused> {
    Ok(planes.y()[0])
}

#[test]
fn the_program_shows_what_the_camera_captured_in_the_wanted_slot() {
    let at = free_port();
    let camera = Camera::start("cam1", ReceiverConfig::new(at), grid(), first_byte).unwrap();
    assert_eq!(camera.signal(), Signal::Off);
    let sender = sender(at);
    let mut ticks = Ticks::new(grid());
    let mut exact = 0;
    let end = Instant::now() + Duration::from_secs(10);
    while exact < 20 && Instant::now() < end {
        let slot = ticks.wait().slot;
        let wanted = slot.back(DELAY);
        if let Some(shown) = camera.take(wanted) {
            let age = age(shown, wanted);
            assert!(age < 25, "a picture from the future");
            exact += u32::from(age == 0);
        }
        send(&sender, slot);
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
    let sender = sender(at);
    let mut ticks = Ticks::new(grid());
    for _ in 0..10 {
        let slot = ticks.wait().slot;
        assert_eq!(camera.take(slot.back(DELAY)), None);
        send(&sender, slot);
    }
    *answer.lock().unwrap() = Ok("kept");
    let end = Instant::now() + Duration::from_secs(10);
    let mut shown = None;
    while shown.is_none() && Instant::now() < end {
        let slot = ticks.wait().slot;
        shown = camera.take(slot.back(DELAY));
        send(&sender, slot);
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
