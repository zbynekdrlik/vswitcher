//! The operator's screen: the multiview with the control bar under it.
//!
//! It is a client of API v1 like any other ([`vs_client`]). [`Hand`] makes commands from clicks and keys,
//! [`Bar`] says what the control bar shows, and [`run`] puts them together in a window.

mod bar;
mod feed;
mod frame;
mod glass;
mod hand;
mod keyboard;
mod notice;
mod window;

pub use bar::{Bar, Button, Look, Shown};
pub use feed::{Card, Feed, Shot};
pub use hand::{Action, DOUBLE_CLICK, Hand, Key};
pub use window::{Setup, run};
