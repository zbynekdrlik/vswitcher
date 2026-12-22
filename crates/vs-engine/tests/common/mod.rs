//! Cameras that send real JPEG XS over the loopback. Every picture tells its slot by its grey.
#![allow(dead_code, reason = "every test file uses another part")]

use std::net::{SocketAddr, UdpSocket};
use std::num::NonZeroU32;

use camera_box_jxs::jxs_send::{
    BppMode, JxsHandoff, JxsSender, LinkConfig, Offered, RawFrame, RawLayout, SenderOptions,
};
use vs_engine::{Grid, Slot};

pub const WIDTH: u32 = 256;
pub const HEIGHT: u32 = 64;
/// Enough for the encoders and decoders of a busy computer without a card. The tests are about the right
/// pictures; how fast they come is measured on a strih.
pub const DELAY: u64 = 12;

pub fn grid() -> Grid {
    Grid::new(NonZeroU32::new(30).unwrap())
}

pub fn free_port() -> SocketAddr {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.local_addr().unwrap()
}

pub fn sender(target: SocketAddr, camera_id: u8) -> JxsHandoff {
    JxsSender::start_link(link(target, camera_id)).unwrap()
}

pub fn link(target: SocketAddr, camera_id: u8) -> LinkConfig {
    LinkConfig {
        target: target.to_string(),
        camera_id,
        cores: Vec::new(),
        opts: SenderOptions::new(BppMode::Fixed(4), None),
        egress_mark: false,
    }
}

/// The grey that a picture of this slot carries. It returns after 50 slots.
pub fn grey(slot: Slot) -> u8 {
    20 + (slot.0 % 50) as u8 * 4
}

/// Which of the last 50 slots a decoded grey belongs to, as its distance from `slot`. None for black.
pub fn age(grey: u8, slot: Slot) -> Option<u64> {
    let number = (u64::from(grey) + 2).checked_sub(20)? / 4;
    Some((slot.0 + 50 - number) % 50)
}

/// Sends the picture of a slot. `colour` says which camera it is.
pub fn send(sender: &JxsHandoff, slot: Slot, colour: u8) -> Offered {
    let y = vec![grey(slot); (WIDTH * HEIGHT) as usize];
    let c = vec![colour; y.len() / 2];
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
