//! What only the card of the panel can say. It is only asked: nothing here sets anything.

use std::fs::{File, OpenOptions};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Context;
use drm::control::{Device as _, connector};
use drm::{Device as _, VblankWaitFlags, VblankWaitTarget};
use rustix::time::{ClockId, clock_gettime};

use crate::beam::{Blank, Times};

pub(super) struct Card(File);

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl drm::Device for Card {}
impl drm::control::Device for Card {}

impl Card {
    pub(super) fn open(node: &Path) -> anyhow::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(node);
        let card = Self(file.with_context(|| node.display().to_string())?);
        // Whoever opens a card that nobody has gets the right to set its modes, and X would not get it back. Without
        // that right, as almost always, there is nothing to give back.
        let _ = card.release_master_lock();
        Ok(card)
    }

    /// The last blank of the output with this name.
    pub(super) fn blank(&self, name: &str) -> anyhow::Result<Blank> {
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
        // The kernel asks for the number of what sends the picture, among those of its card.
        let pipe =
            (all.crtcs().iter().position(|at| *at == crtc)).context("nothing sends to it")?;
        let mode = self.get_crtc(crtc)?.mode().context("it has no mode")?;
        let times = Times::of(mode.size().1, mode.vsync().2, mode.hsync().2, mode.clock());
        let times = times.context("its mode has no blank")?;

        // None from now is the last one, and the answer comes at once.
        let last = VblankWaitTarget::Relative(0);
        let last = self.wait_vblank(last, VblankWaitFlags::empty(), pipe.try_into()?, 0)?;
        let ends = last.time().context("it says no time")?;
        // The clock of the kernel's answer, which `Instant` has too.
        let (now, clock) = (Instant::now(), clock_gettime(ClockId::Monotonic));
        let clock = Duration::new(clock.tv_sec.try_into()?, clock.tv_nsec.try_into()?);
        Blank::of(ends, clock, now, times).context("its time is wrong")
    }
}
