//! What is ours of the web pages for vswitcher: the titles, the Bible and the like. Which ones there are says
//! vswitcher ([`follow`]), and their pictures are offered on the graphics card, where the engine takes them
//! ([`CardWall`]). What is loaded and shown, and Chromium, which draws them, are `web-source` and `web-chromium` of
//! vstack. The program puts it all together, in a process of its own, so that a page that hangs or crashes does not
//! touch the program picture.
#![deny(clippy::undocumented_unsafe_blocks)]

#[allow(unsafe_code)]
mod card;
#[cfg(feature = "chromium")]
mod draw;
mod start;
mod state;

pub use card::CardWall;
#[cfg(feature = "chromium")]
pub use draw::draw;
pub use start::{Seen, has_nvidia, patiently};
pub use state::follow;
