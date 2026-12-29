use std::convert::Infallible;

use web_chromium::{Setup, Wishes};
use web_source::Wall;

use crate::follow;

/// Draws the pages that vswitcher at this address wants, until something goes wrong for good. It needs the first
/// thread of the process.
pub fn draw(vswitcher: String, setup: &Setup, wall: impl Wall) -> anyhow::Result<Infallible> {
    let wishes = Wishes::default();
    let all = wishes.clone();
    let _remote = follow(vswitcher, move |pages| all.set(pages))?;
    // Nobody listens: the sound of the program comes from elsewhere.
    web_chromium::run(setup, &wishes, wall, None)
}
