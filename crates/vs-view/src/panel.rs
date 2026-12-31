//! The panel that another card drives than the one that draws, asked through the kernel. It is only asked: nothing
//! here sets anything.

use std::fs::{self, File, OpenOptions};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use drm::control::{Device as _, connector};
use drm::{Device as _, VblankWaitFlags, VblankWaitTarget};
use rustix::time::{ClockId, clock_gettime};
use tracing::{info, warn};

use crate::beam::{Beam, Blank, Times, behind};

/// From the window to the memory that the panel of strih-snv is sent from (vswitcher#142).
const WAY: Duration = Duration::from_millis(6);

/// No picture is held back for longer, whatever the panel says.
const LONGEST: Duration = Duration::from_millis(50);

/// How often it is asked for its mode. X can begin with another one than the desktop sets a moment later.
const AGAIN: Duration = Duration::from_secs(5);

/// Holds each picture back until it reaches the panel in a blank.
pub(crate) struct Panel {
    /// As the kernel calls it.
    name: String,
    card: Option<Card>,
    /// `None` while that is not known. Then pictures go at once.
    sent: Option<Sent>,
    asked: Option<Instant>,
    beam: Beam,
}

/// What a panel is sent.
#[derive(Clone, Copy, PartialEq)]
struct Sent {
    /// The number of what sends it, among those of its card.
    pipe: u32,
    times: Times,
}

struct Card(File);

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl drm::Device for Card {}
impl drm::control::Device for Card {}

impl Panel {
    /// `None` for a screen of the card that draws, which waits for its blanks by itself.
    pub(crate) fn behind(screen: &str) -> Option<Self> {
        Some(Self {
            name: behind(screen)?,
            card: None,
            sent: None,
            asked: None,
            beam: Beam::new(WAY),
        })
    }

    /// Returns when the picture of this slot has to go.
    pub(crate) fn wait(&mut self, grid_ns: i64) {
        if self.asked.is_none_or(|at| at.elapsed() >= AGAIN) {
            let sent = self.ask();
            self.learn(sent);
        }
        let (Some(card), Some(sent)) = (&self.card, self.sent) else {
            return;
        };
        match card.blank(sent) {
            Ok(blank) => {
                let goes = self.beam.goes(grid_ns, Instant::now(), blank);
                sleep(goes.saturating_duration_since(Instant::now()).min(LONGEST));
            }
            Err(why) => self.learn(Err(why)),
        }
    }

    fn ask(&mut self) -> anyhow::Result<Sent> {
        let card = match self.card.take() {
            Some(card) => card,
            None => {
                let node = card(Path::new("/sys/class/drm"), &self.name)?;
                let mut open = OpenOptions::new();
                Card(
                    open.read(true)
                        .write(true)
                        .open(Path::new("/dev/dri").join(node))?,
                )
            }
        };
        let sent = card.sent(&self.name)?;
        card.blank(sent)?;
        self.card = Some(card);
        Ok(sent)
    }

    fn learn(&mut self, sent: anyhow::Result<Sent>) {
        let is_first = self.asked.replace(Instant::now()).is_none();
        let name = &self.name;
        match &sent {
            Ok(sent) if self.sent != Some(*sent) => info!(
                "pictures reach {name} in its blanks, one every {:.3} ms",
                sent.times.period.as_secs_f64() * 1000.0
            ),
            Err(why) if is_first || self.sent.is_some() => {
                warn!("pictures reach {name} at any time, which can tear them: {why:#}");
            }
            _ => {}
        }
        self.sent = sent.ok();
    }
}

impl Card {
    fn sent(&self, name: &str) -> anyhow::Result<Sent> {
        let all = self.resource_handles()?;
        // Without a new look at what hangs there, which could disturb it.
        let mut outputs =
            (all.connectors().iter()).filter_map(|at| self.get_connector(*at, false).ok());
        let is_it = |output: &connector::Info| {
            format!("{}-{}", output.interface().as_str(), output.interface_id()) == name
        };
        let output = outputs.find(is_it).context("its card does not know it")?;
        let encoder = output.current_encoder().context("it is off")?;
        let crtc = (self.get_encoder(encoder)?.crtc()).context("nothing is sent to it")?;
        let pipe =
            (all.crtcs().iter().position(|at| *at == crtc)).context("nothing sends to it")?;
        let mode = self.get_crtc(crtc)?.mode().context("it has no mode")?;
        let times = Times::of(mode.size().1, mode.vsync().2, mode.hsync().2, mode.clock());
        Ok(Sent {
            pipe: pipe.try_into()?,
            times: times.context("its mode has no blank")?,
        })
    }

    /// The last blank that is over.
    fn blank(&self, sent: Sent) -> anyhow::Result<Blank> {
        // None from now is the last one, and the answer comes at once.
        let last = VblankWaitTarget::Relative(0);
        let last = self.wait_vblank(last, VblankWaitFlags::empty(), sent.pipe, 0)?;
        // The kernel says when the first line after it was sent, by the clock that `Instant` has too.
        let ended = last.time().context("it says no time")?;
        let (now, clock) = (Instant::now(), clock_gettime(ClockId::Monotonic));
        let clock = Duration::new(clock.tv_sec.try_into()?, clock.tv_nsec.try_into()?);
        let ago = clock.saturating_sub(ended) + sent.times.blank;
        Ok(Blank {
            began: now.checked_sub(ago).context("its time is wrong")?,
            period: sent.times.period,
        })
    }
}

/// The card with this output, when a screen hangs on it. The others are not even opened: whoever opens a card that
/// nobody has could take the right to set its modes.
fn card(folder: &Path, output: &str) -> anyhow::Result<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some((card, of)) = name.to_str().and_then(|name| name.split_once('-')) else {
            continue;
        };
        let is_on = || {
            fs::read_to_string(entry.path().join("status")).is_ok_and(|s| s.trim() == "connected")
        };
        if of == output && is_on() {
            found.push(card.to_owned());
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        n => bail!("{n} cards have a screen at {output}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_is_the_one_with_the_screen() {
        let folder = tempfile::tempdir().unwrap();
        let output = |name: &str, status: &str| {
            let at = folder.path().join(name);
            fs::create_dir_all(&at).unwrap();
            fs::write(at.join("status"), status).unwrap();
        };
        let found = |name| card(folder.path(), name).map_err(|why| why.to_string());
        // As on strih-snv, where the first card has a panel by its number too, but none hangs on it.
        output("card1", "");
        output("card1-eDP-2", "disconnected\n");
        output("card1-HDMI-A-1", "connected\n");
        output("card2-eDP-2", "connected\n");
        output("version", "");
        assert_eq!(found("eDP-2"), Ok("card2".into()));
        assert_eq!(found("HDMI-A-1"), Ok("card1".into()));
        assert_eq!(found("DP-1"), Err("0 cards have a screen at DP-1".into()));
        output("card1-eDP-2", "connected\n");
        assert_eq!(found("eDP-2"), Err("2 cards have a screen at eDP-2".into()));
        assert!(card(&folder.path().join("nothing"), "eDP-2").is_err());
    }
}
