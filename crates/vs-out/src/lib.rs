//! Shows one picture of vswitcher on one connector of the graphics card, outside of the desktop: no window
//! and no mouse can get there.
//!
//! It talks to the driver itself, so `unsafe` is allowed in `vulkan`, `screen` and `stage`.
#![deny(clippy::undocumented_unsafe_blocks)]

#[cfg(all(test, feature = "card"))]
#[allow(unsafe_code)]
mod card;
mod connector;
mod mode;
#[allow(unsafe_code)]
mod screen;
#[allow(unsafe_code)]
mod stage;
#[allow(unsafe_code)]
mod vulkan;

use std::convert::Infallible;
use std::thread::sleep;
use std::time::{Duration, SystemTime};

use anyhow::Context;
use card_share::ShareName;
use sd_notify::NotifyState;
use tracing::{info, warn};
use vs_feed::{Ages, Follower, Turn};

pub use mode::Mode;
use screen::Screen;
use stage::Stage;

/// The time between two attempts to take the connector.
const AGAIN: Duration = Duration::from_secs(2);
/// How long one wait for a picture is.
const TURN: Duration = Duration::from_millis(500);

pub struct Setup {
    /// The name of the connector, as `xrandr` says it.
    pub connector: String,
    /// Without it, it is the one that the screen likes most.
    pub mode: Option<Mode>,
    pub picture: ShareName,
}

/// Shows the picture until the process ends. When there is no screen, or it goes, it tries again and again.
pub fn run(setup: &Setup) -> ! {
    let _ = sd_notify::notify(&[NotifyState::Ready]);
    // What went wrong, as it was said last.
    let mut trouble = String::new();
    loop {
        let Err(why) = show(setup, || trouble.clear());
        let why = format!("{why:#}");
        if trouble != why {
            warn!("{} shows nothing: {why}", setup.connector);
            trouble = why;
        }
        is_alive();
        sleep(AGAIN);
    }
}

/// Everything is made anew each time: a connector that was given back can be taken only by a new instance of
/// Vulkan (NVIDIA).
fn show(setup: &Setup, it_works: impl FnOnce()) -> anyhow::Result<Infallible> {
    let screen = Screen::take(&setup.connector, setup.mode)?;
    let mut stage = Stage::new(screen)?;
    // The pictures have to go before the stage, so they come after it.
    let card = stage.sharing().context("the card cannot share pictures")?;
    let mut follower = Follower::new(setup.picture.clone());
    let mut ages = Ages::new(setup.picture.as_str());
    it_works();
    loop {
        is_alive();
        stage.prepare()?;
        let turn = follower.turn(&card, TURN, |offered| {
            stage.draw(offered)?;
            Ok(offered.picture.grid_ns)
        });
        match turn {
            Turn::New(grid_ns) => {
                stage.present()?;
                ages.shown(grid_ns, SystemTime::now());
            }
            Turn::Same => {}
            Turn::Gone => {
                info!("{} is black", setup.connector);
                stage.black()?;
            }
        }
    }
}

/// Tells systemd that the driver has not swallowed this process.
fn is_alive() {
    let _ = sd_notify::notify(&[NotifyState::Watchdog]);
}
