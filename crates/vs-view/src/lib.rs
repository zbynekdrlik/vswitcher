//! The operator's screen: the multiview with the control bar under it.
//!
//! It is a client of API v1 like any other ([`vs_client`]). [`vs_hand`] makes commands from clicks and keys,
//! [`Bar`] says what the control bar shows, and [`run`] puts them together in a window.

mod bar;
#[allow(dead_code)]
mod beam;
mod feed;
mod frame;
mod glass;
mod keyboard;
mod window;

pub use bar::{Bar, Button, Look, Shown};
pub use feed::{Card, Feed, Shot};
pub use window::{Setup, run};
