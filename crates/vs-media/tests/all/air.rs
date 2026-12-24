//! NDI and the pictures for it, both only pretended.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::bail;
use vs_api::SourceId;
use vs_grid::{Grid, Ticks};
use vs_media::{Air, Feed, Feeds, NdiSender, Network, Packed, SoundSender};

use crate::vswitcher::LIMIT;

pub const SIZE: (u32, u32) = (4, 2);
const BLACK: [u8; 4] = [128, 16, 128, 16];

/// What goes on in the network.
#[derive(Clone, Debug, Default)]
pub struct Sky {
    /// Those who take every output.
    pub receivers: u32,
    /// No picture comes.
    pub is_dark: bool,
    /// The next picture takes so long and then fails, as on a card that hangs.
    pub hangs: Option<Duration>,
    /// Every picture fails with this.
    pub fails: Option<&'static str>,
    /// Nothing gets into the network for this reason.
    pub refuses: Option<&'static str>,
    /// Where every output is.
    pub port: Option<u16>,
    /// The one with this name does not get into the network so many times.
    pub refused: Option<(&'static str, u32)>,
    /// The next sound fails with this.
    pub mutes: Option<&'static str>,
    /// The next sender that is asked for something panics.
    pub panics: bool,
    /// The one with this name takes long to leave.
    pub is_slow: Option<&'static str>,
    /// Who is in the network now.
    pub names: Vec<String>,
    /// Everybody who ever came into it.
    pub begun: Vec<String>,
    /// Two had the same name.
    pub is_mixed_up: bool,
    /// The pictures that are taken now.
    pub feeds: Vec<SourceId>,
    /// How often one was asked for.
    pub asked: usize,
    pub sent: BTreeMap<String, Sent>,
}

/// What went out under one name.
#[derive(Clone, Debug, Default)]
pub struct Sent {
    /// The time of a picture, and what it shows. Nothing is black.
    pub pictures: Vec<(i64, Option<u8>)>,
    pub sounds: Vec<(i64, Vec<f32>)>,
}

#[derive(Clone, Default)]
pub struct Pretend(pub Arc<Mutex<Sky>>);

/// The bytes of a picture of this source.
pub fn look(show: &str) -> u8 {
    show.bytes().fold(0, u8::wrapping_add)
}

impl Pretend {
    pub fn air(&self) -> Air {
        Air {
            feeds: Arc::new(self.clone()),
            network: Arc::new(self.clone()),
        }
    }

    pub fn set(&self, change: impl FnOnce(&mut Sky)) {
        change(&mut self.0.lock().unwrap());
    }

    pub fn sky(&self) -> Sky {
        self.0.lock().unwrap().clone()
    }

    /// Waits until something is so in the network.
    pub fn wait(&self, what: &str, is_so: impl Fn(&Sky) -> bool) -> Sky {
        let end = Instant::now() + LIMIT;
        loop {
            let sky = self.sky();
            if is_so(&sky) {
                return sky;
            }
            assert!(Instant::now() < end, "{what} does not come: {sky:?}");
            sleep(Duration::from_millis(5));
        }
    }
}

impl Feeds for Pretend {
    fn feed(&self, show: &SourceId) -> anyhow::Result<Box<dyn Feed>> {
        self.set(|sky| {
            sky.feeds.push(show.clone());
            sky.asked += 1;
        });
        let grid = Grid::new(30.try_into()?);
        Ok(Box::new(PretendFeed {
            air: self.clone(),
            show: show.clone(),
            grid,
            ticks: Ticks::new(grid),
            pixels: vec![look(show.as_str()); (SIZE.0 * SIZE.1 * 2) as usize],
        }))
    }
}

struct PretendFeed {
    air: Pretend,
    show: SourceId,
    grid: Grid,
    ticks: Ticks,
    pixels: Vec<u8>,
}

impl Feed for PretendFeed {
    fn next(&mut self, within: Duration) -> anyhow::Result<Option<Packed<'_>>> {
        let mut hangs = None;
        self.air.set(|sky| hangs = sky.hangs.take());
        if let Some(long) = hangs {
            sleep(long);
            bail!("the card hangs");
        }
        let Sky { is_dark, fails, .. } = self.air.sky();
        if let Some(why) = fails {
            bail!("{why}");
        }
        if is_dark {
            sleep(within);
            return Ok(None);
        }
        let tick = self.ticks.wait();
        Ok(Some(Packed {
            width: SIZE.0,
            height: SIZE.1,
            grid_ns: self.grid.start_ns(tick.slot),
            pixels: &self.pixels,
        }))
    }
}

impl Drop for PretendFeed {
    fn drop(&mut self) {
        self.air.set(|sky| {
            let at = sky.feeds.iter().position(|show| *show == self.show);
            sky.feeds.remove(at.unwrap());
        });
    }
}

impl Network for Pretend {
    fn sender(&self, name: &str, rate: NonZeroU32) -> anyhow::Result<Box<dyn NdiSender>> {
        assert_eq!(rate.get(), 30);
        let sky = self.sky();
        if let Some(why) = sky.refuses {
            bail!("{why}");
        }
        if let Some((refused, times @ 1..)) = sky.refused
            && refused == name
        {
            self.set(|sky| sky.refused = Some((refused, times - 1)));
            bail!("not this one");
        }
        self.set(|sky| {
            sky.is_mixed_up |= sky.names.iter().any(|other| other == name);
            sky.names.push(name.into());
            sky.begun.push(name.into());
        });
        Ok(Box::new(PretendSender {
            air: self.clone(),
            name: name.into(),
        }))
    }
}

struct PretendSender {
    air: Pretend,
    name: String,
}

struct Voice(Pretend, String);

impl NdiSender for PretendSender {
    fn receivers(&mut self) -> anyhow::Result<u32> {
        let mut panics = false;
        self.air.set(|sky| panics = std::mem::take(&mut sky.panics));
        assert!(!panics, "it was told to");
        Ok(self.air.sky().receivers)
    }

    fn port(&self) -> Option<u16> {
        self.air.sky().port
    }

    fn picture(&mut self, picture: &Packed) -> anyhow::Result<()> {
        assert_eq!(
            picture.pixels.len() as u32,
            picture.width * picture.height * 2
        );
        // Pixel after pixel it takes too long without optimisations.
        let is_black = picture.pixels == BLACK.repeat(picture.pixels.len() / 4);
        let shows = (!is_black).then(|| picture.pixels[0]);
        self.air.set(|sky| {
            let sent = sky.sent.entry(self.name.clone()).or_default();
            sent.pictures.push((picture.grid_ns, shows));
        });
        Ok(())
    }

    fn voice(&self) -> Box<dyn SoundSender> {
        Box::new(Voice(self.air.clone(), self.name.clone()))
    }
}

impl Drop for PretendSender {
    fn drop(&mut self) {
        if self.air.sky().is_slow == Some(&self.name) {
            sleep(Duration::from_secs(1));
        }
        self.air.set(|sky| {
            let at = sky.names.iter().position(|name| *name == self.name);
            sky.names.remove(at.unwrap());
        });
    }
}

impl SoundSender for Voice {
    fn sound(&mut self, grid_ns: i64, planes: &[f32]) -> anyhow::Result<()> {
        let mut fails = None;
        self.0.set(|sky| {
            fails = sky.mutes.take();
            assert!(sky.names.contains(&self.1), "it is sound of nobody");
            let sent = sky.sent.entry(self.1.clone()).or_default();
            sent.sounds.push((grid_ns, planes.to_vec()));
        });
        match fails {
            Some(why) => bail!("{why}"),
            None => Ok(()),
        }
    }
}
