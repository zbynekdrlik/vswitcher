//! A graphics card that only pretends.

use std::mem::forget;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::Duration;

use anyhow::bail;
use rig_core::slots::{Grid, Ticks};
use vs_api::SourceId;
use vs_media::{Card, Encoding, Next, Packet, Packets, Quality, Reel, Refused};

use crate::files::{HEIGHT, WIDTH, unit};

/// What the card does.
#[derive(Clone, Debug, Default)]
pub struct Play {
    /// No picture comes.
    pub is_dark: bool,
    /// The encoder fails with this.
    pub fails: Option<&'static str>,
    /// The encoder fails once with this and never ends.
    pub hangs: Option<&'static str>,
    /// Too many packets wait for the file.
    pub is_behind: bool,
    /// The encoder needs so long to open. Of what comes meanwhile only the first picture is still there after that.
    pub opens_in: Duration,
    /// When the encoder that was opened last was ready, in ns since 1970.
    pub opened: i64,
    /// The pictures say that they are so old.
    pub is_old_by: Duration,
    /// The times of the pictures that came. On a busy computer a slot can be missed.
    pub came: Vec<(SourceId, i64)>,
    /// What was encoded for which time, and whether it was a new picture.
    pub encoded: Vec<(SourceId, i64, bool)>,
    /// What was asked for.
    pub begun: Vec<(SourceId, Quality)>,
}

#[derive(Clone, Default)]
pub struct Pretend(pub Arc<Mutex<Play>>);

impl Pretend {
    pub fn set(&self, change: impl FnOnce(&mut Play)) {
        change(&mut self.0.lock().unwrap());
    }

    pub fn play(&self) -> Play {
        self.0.lock().unwrap().clone()
    }
}

impl Card for Pretend {
    fn reel(&self, source: &SourceId) -> anyhow::Result<Box<dyn Reel>> {
        let grid = Grid::new(30.try_into()?);
        Ok(Box::new(PretendReel {
            card: self.clone(),
            source: source.clone(),
            grid,
            ticks: Ticks::new(grid),
            to: None,
            count: 0,
            kept: None,
        }))
    }
}

struct PretendReel {
    card: Pretend,
    source: SourceId,
    grid: Grid,
    ticks: Ticks,
    to: Option<Sender<Packet>>,
    count: usize,
    /// It came while the encoder opened.
    kept: Option<i64>,
}

impl PretendReel {
    fn wait(&mut self) -> i64 {
        let age = self.card.play().is_old_by.as_nanos() as i64;
        self.grid.start_ns(self.ticks.wait().slot) - age
    }

    fn encode(&mut self, grid_ns: i64, fresh: bool) -> anyhow::Result<()> {
        let play = self.card.play();
        if let Some(why) = play.fails {
            bail!("{why}");
        }
        if play.is_behind {
            return Err(Refused::TooManyWait.into());
        }
        let hangs = self.card.0.lock().unwrap().hangs.take();
        if let Some(why) = hangs {
            forget(self.to.take());
            bail!("{why}");
        }
        let done = (self.source.clone(), grid_ns, fresh);
        self.card.set(|play| play.encoded.push(done));
        let (data, key) = unit(self.count);
        self.count += 1;
        let packet = Packet { grid_ns, key, data };
        let to = self.to.as_ref().expect("the encoder was made");
        Ok(to.send(packet).map_err(|_| Refused::NobodyTakes)?)
    }
}

impl Reel for PretendReel {
    fn next(&mut self, within: Duration) -> anyhow::Result<Option<i64>> {
        if self.card.play().is_dark {
            sleep(within);
            return Ok(None);
        }
        let kept = self.kept.take();
        let time = kept.unwrap_or_else(|| self.wait());
        let came = (self.source.clone(), time);
        self.card.set(|play| play.came.push(came));
        Ok(Some(time))
    }

    fn begin(&mut self, quality: &Quality) -> anyhow::Result<Encoding> {
        let begun = (self.source.clone(), *quality);
        self.card.set(|play| play.begun.push(begun));
        let opens_in = self.card.play().opens_in;
        if !opens_in.is_zero() {
            self.kept = Some(self.wait());
            sleep(opens_in);
        }
        let opened = Ticks::now() as i64 * 100;
        self.card.set(|play| play.opened = opened);
        let (to, from) = channel();
        self.to = Some(to);
        Ok(Encoding {
            width: WIDTH,
            height: HEIGHT,
            packets: Box::new(PretendPackets(from)),
        })
    }

    fn fresh(&mut self, grid_ns: i64) -> anyhow::Result<()> {
        self.encode(grid_ns, true)
    }

    fn again(&mut self, grid_ns: i64) -> anyhow::Result<()> {
        self.encode(grid_ns, false)
    }
}

struct PretendPackets(Receiver<Packet>);

impl Packets for PretendPackets {
    fn next(&mut self, within: Duration) -> anyhow::Result<Next> {
        Ok(match self.0.recv_timeout(within) {
            Ok(packet) => Next::Packet(packet),
            Err(RecvTimeoutError::Timeout) => Next::Nothing,
            Err(RecvTimeoutError::Disconnected) => Next::End,
        })
    }
}
