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
mod search;
#[allow(unsafe_code)]
mod stage;
#[allow(unsafe_code)]
mod vulkan;

use std::convert::Infallible;
use std::path::Path;
use std::process::exit;
use std::thread::sleep;
use std::time::{Duration, SystemTime};

use anyhow::{Context, bail};
use card_share::ShareName;
use card_share::vulkan::CardDevice;
use sd_notify::NotifyState;
use tracing::{error, info, warn};
use vs_feed::{Ages, Follower, Turn};

pub use mode::Mode;
use screen::Screen;
use search::{Search, connected};
use stage::Stage;

/// The time between two looks whether to try to take the connector.
const AGAIN: Duration = Duration::from_secs(2);
/// Then a new process goes on, after some three days without a screen. NVIDIA's driver loses about 2 kB with each instance of Vulkan that ends (#8), and an
/// attempt needs a new one.
const ATTEMPTS: usize = 10_000;
/// Where the kernel says what is connected to the cards.
const CONNECTORS: &str = "/sys/class/drm";
/// How long one wait for a picture is.
const TURN: Duration = Duration::from_millis(500);

pub struct Setup {
    /// The name of the connector, as `xrandr` says it.
    pub connector: String,
    /// Without it, it is the one that the screen likes most.
    pub mode: Option<Mode>,
    pub picture: ShareName,
}

/// Shows the picture. When there is no screen, or it goes, it tries again and again, and comes back when a new process
/// has to go on, which systemd starts.
/// When X ends while the connector is ours, its library ends the process, and systemd starts the next one.
pub fn run(setup: &Setup) {
    let _ = sd_notify::notify(&[NotifyState::Ready]);
    attempts(setup, Path::new(CONNECTORS), AGAIN);
}

fn attempts(setup: &Setup, connectors: &Path, again: Duration) {
    // What went wrong, as it was said last.
    let mut trouble = String::new();
    let mut search = Search::new(connected(connectors));
    for _ in 0..ATTEMPTS {
        let Err(why) = show(setup, || {
            trouble.clear();
            search = Search::new(connected(connectors));
        });
        let why = format!("{why:#}");
        if trouble != why {
            warn!("{} shows nothing: {why}", setup.connector);
            trouble = why;
        }
        loop {
            is_alive();
            sleep(again);
            if search.is_due(connected(connectors)) {
                break;
            }
        }
    }
}

/// The card may still work with a picture of the engine. Then nothing can be closed any more.
#[derive(Debug, thiserror::Error)]
#[error("a picture cannot be drawn")]
struct Stuck;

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
        let turn = next(&mut stage, &card, &mut follower, TURN).map_err(|why| {
            if why.is::<Stuck>() {
                error!(
                    "{}: {why:#}, so a new process has to go on",
                    setup.connector
                );
                exit(1);
            }
            why
        });
        match turn? {
            Turn::New(grid_ns) => ages.shown(grid_ns, SystemTime::now()),
            Turn::Same => {}
            Turn::Gone => info!("{} is black", setup.connector),
        }
    }
}

/// Shows the next picture, and black when there is none any more.
fn next(
    stage: &mut Stage,
    card: &CardDevice,
    follower: &mut Follower,
    patience: Duration,
) -> anyhow::Result<Turn<i64>> {
    stage.prepare()?;
    let mut broken = None;
    let turn = follower.turn(card, patience, |offered| match stage.draw(offered) {
        Ok(()) => Ok(offered.picture.grid_ns),
        Err(why) => {
            broken = Some(why);
            bail!("it cannot be drawn")
        }
    });
    // It is the output that is in trouble then, not the way of the picture.
    if let Some(why) = broken {
        return Err(why.context(Stuck));
    }
    match turn {
        Turn::New(_) => stage.present()?,
        Turn::Same => {}
        Turn::Gone => stage.black()?,
    }
    Ok(turn)
}

/// Tells systemd that the driver has not swallowed this process.
fn is_alive() {
    let _ = sd_notify::notify(&[NotifyState::Watchdog]);
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn a_process_that_finds_no_screen_for_long_ends() {
        let setup = Setup {
            connector: "HDMI-9".into(),
            mode: None,
            picture: ShareName::under(Path::new("/nowhere"), "vswitcher/program").unwrap(),
        };
        attempts(&setup, Path::new("/nowhere"), Duration::ZERO);
    }
}
