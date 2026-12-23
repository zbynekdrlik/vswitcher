//! Draws the web pages for vswitcher: the titles, the Bible and the like. Chromium draws them without a window,
//! in a process of its own, so that a page that hangs or crashes does not touch the program.
//!
//! [`Pages`] decides what is loaded and what is shown. It knows nothing about the browser, so it is tested
//! without one. `chromium` does what it says, and gives the pictures to a [`Wall`]. The real one, [`CardWall`],
//! offers them on the graphics card, where the engine takes them.
#![deny(clippy::undocumented_unsafe_blocks)]

mod card;
#[cfg(feature = "chromium")]
#[allow(unsafe_code)]
pub mod chromium;
mod page;
mod pages;
pub mod server;
#[cfg(any(feature = "chromium", test))]
mod stuck;
#[cfg(any(feature = "chromium", test))]
mod trial;
#[cfg(any(feature = "chromium", test))]
mod view;
mod wall;

pub use card::CardWall;
pub use page::{Order, Tab};
pub use pages::Pages;
pub use wall::{Shot, Wall};
