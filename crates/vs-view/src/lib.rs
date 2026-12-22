//! The operator's screen: the multiview with the control bar under it.
//!
//! It is a client of API v1 like any other ([`Remote`]). [`Hand`] makes commands from clicks and keys,
//! [`Bar`] says what the control bar shows, and [`run`] puts them together in a window.

mod ages;
mod bar;
mod feed;
mod frame;
mod glass;
mod hand;
mod keyboard;
mod notice;
mod remote;
mod window;

pub use bar::{Bar, Button, Look, Shown};
pub use feed::{Card, Feed, Shot};
pub use hand::{Action, DOUBLE_CLICK, Hand, Key};
pub use remote::{News, Remote};
pub use window::{Setup, run};
