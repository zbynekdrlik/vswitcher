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
/// Then a new process goes on, after some three days without a screen. NVIDIA's driver loses about 2 kB with each
/// instance of Vulkan that ends (#8), and an attempt needs a new one.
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
    let connected = || connected(Path::new(CONNECTORS));
    let one = |it_works: &mut dyn FnMut()| attempt(setup, it_works);
    attempts(&setup.connector, connected, AGAIN, one);
}

/// Why there is no picture any more.
struct Failed {
    why: anyhow::Error,
    /// Whether the driver of the card was asked. The desktop alone can be asked as often as one likes.
    is_costly: bool,
}

fn attempts(
    connector: &str,
    connected: impl Fn() -> String,
    again: Duration,
    mut attempt: impl FnMut(&mut dyn FnMut()) -> Failed,
) {
    // What went wrong, as it was said last.
    let mut trouble = String::new();
    let mut search = Search::new(connected());
    for _ in 0..ATTEMPTS {
        let failed = attempt(&mut || {
            trouble.clear();
            search = Search::new(connected());
        });
        let why = format!("{:#}", failed.why);
        if trouble != why {
            warn!("{connector} shows nothing: {why}");
            trouble = why;
        }
        loop {
            is_alive();
            sleep(again);
            if !failed.is_costly || search.is_due(connected()) {
                break;
            }
        }
    }
}

fn attempt(setup: &Setup, it_works: &mut dyn FnMut()) -> Failed {
    match connector::free(&setup.connector) {
        Ok(output) => {
            let Err(why) = show(setup, output, it_works);
            Failed {
                why,
                is_costly: true,
            }
        }
        Err(why) => Failed {
            why,
            is_costly: false,
        },
    }
}

/// The card may still work with a picture of the engine. Then nothing can be closed any more.
#[derive(Debug, thiserror::Error)]
#[error("a picture cannot be drawn")]
struct Stuck;

/// Everything is made anew each time: a connector that was given back can be taken only by a new instance of
/// Vulkan (NVIDIA).
fn show(setup: &Setup, output: u32, it_works: &mut dyn FnMut()) -> anyhow::Result<Infallible> {
    let screen = Screen::take(&setup.connector, output, setup.mode)?;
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
    use std::cell::Cell;

    use anyhow::anyhow;

    use super::*;

    /// How many looks there were before each attempt, when so many of them have shown something.
    fn looks(is_costly: bool, working: usize) -> Vec<usize> {
        let looks = Cell::new(0);
        let connected = || {
            looks.set(looks.get() + 1);
            "off".to_owned()
        };
        let mut before = Vec::new();
        attempts("HDMI-9", connected, Duration::ZERO, |it_works| {
            before.push(looks.replace(0));
            if before.len() <= working {
                it_works();
            }
            let why = anyhow!("there is no screen");
            Failed { why, is_costly }
        });
        assert_eq!(before.len(), ATTEMPTS);
        before
    }

    #[test]
    fn the_driver_is_seldom_asked_for_a_screen_that_is_not_there() {
        assert_eq!(looks(true, 0)[..7], [1, 1, 1, 1, 1, 15, 15]);
        // Each of the first three has looked too, when it worked.
        assert_eq!(looks(true, 3)[..9], [1, 2, 2, 2, 1, 1, 1, 15, 15]);
        // Without a desktop the driver was not asked, so it goes on at the next moment.
        assert!(looks(false, 0)[1..].iter().all(|looks| *looks == 0));
    }

    #[test]
    fn a_process_that_finds_no_screen_for_long_ends() {
        let setup = Setup {
            connector: "HDMI-9".into(),
            mode: None,
            picture: ShareName::under(Path::new("/nowhere"), "vswitcher/program").unwrap(),
        };
        attempts("HDMI-9", String::new, Duration::ZERO, |it_works| {
            attempt(&setup, it_works)
        });
    }
}
