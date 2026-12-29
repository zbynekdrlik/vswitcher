//! NDI and the pictures for it, both only pretended.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::bail;
use rig_core::slots::{Grid, Ticks};
use vs_api::SourceId;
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
    /// The first picture of a source comes only after so long.
    pub first_after: Duration,
    /// The next picture takes so long and then fails, as on a card that hangs.
    pub hangs: Option<Duration>,
    /// Every picture fails with this.
    pub fails: Option<&'static str>,
    /// Nothing gets into the network for this reason.
    pub refuses: Option<&'static str>,
    /// Where they are.
    pub ports: BTreeMap<String, u16>,
    /// The ports of other programs.
    pub foreign: BTreeSet<u16>,
    /// The ports that were not free once. NDI does not try them again.
    pub lost: BTreeSet<u16>,
    /// Another number is another network. Then everybody leaves and comes back.
    pub network: usize,
    /// How often one did that, or tried to.
    pub moves: usize,
    /// How often one looked for that.
    pub looks: usize,
    /// The one with this name takes long to come, also when it comes back. Nothing when it begins to.
    pub is_long: Option<&'static str>,
    /// The one with this name does not get into the network so many times.
    pub refused: Option<(&'static str, u32)>,
    /// The next sound fails with this.
    pub mutes: Option<&'static str>,
    /// The next sender that is asked for something panics.
    pub panics: bool,
    /// The one with this name does not come back from coming, nor from a picture, as long as it is here.
    pub is_stuck: Option<&'static str>,
    /// The one with this name takes long to leave. Nothing when it begins to.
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

impl Sky {
    /// The lowest port that was given back, or else the next one, as the real library does it.
    fn settle(&mut self, name: &str) {
        let is_new = |port: &u16| {
            let is_taken = self.ports.values().any(|taken| taken == port);
            !is_taken && !self.lost.contains(port)
        };
        let port = (5961..).find(is_new).unwrap();
        if self.foreign.contains(&port) {
            self.lost.insert(port);
            return self.settle(name);
        }
        self.ports.insert(name.into(), port);
    }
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

    /// Whether this one gets into the network now.
    fn ask(&self, name: &str) -> anyhow::Result<()> {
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
        Ok(())
    }

    fn take_long(&self, name: &str) {
        let mut is_long = false;
        self.set(|sky| is_long = sky.is_long.take_if(|it| *it == name).is_some());
        if is_long {
            sleep(Duration::from_secs(3));
        }
    }

    fn stand(&self, name: &str) {
        while self.sky().is_stuck == Some(name) {
            sleep(Duration::from_millis(5));
        }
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
            from: Instant::now() + self.sky().first_after,
            ticks: Ticks::new(grid),
            pixels: vec![look(show.as_str()); (SIZE.0 * SIZE.1 * 2) as usize],
        }))
    }
}

struct PretendFeed {
    air: Pretend,
    show: SourceId,
    grid: Grid,
    from: Instant,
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
        if is_dark || Instant::now() < self.from {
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
        self.ask(name)?;
        self.take_long(name);
        self.stand(name);
        self.set(|sky| {
            sky.settle(name);
            sky.is_mixed_up |= sky.names.iter().any(|other| other == name);
            sky.names.push(name.into());
            sky.begun.push(name.into());
        });
        Ok(Box::new(PretendSender {
            air: self.clone(),
            name: name.into(),
            network: self.sky().network,
        }))
    }
}

struct PretendSender {
    air: Pretend,
    name: String,
    network: usize,
}

struct Voice(Pretend, String);

impl NdiSender for PretendSender {
    fn follow_network(&mut self) -> anyhow::Result<()> {
        let network = self.air.sky().network;
        self.air.set(|sky| sky.looks += 1);
        if network == self.network {
            return Ok(());
        }
        self.air.set(|sky| {
            sky.ports.remove(&self.name);
        });
        sleep(Duration::from_millis(5));
        self.air.take_long(&self.name);
        let came = self.air.ask(&self.name);
        self.air.set(|sky| {
            sky.moves += 1;
            if came.is_ok() {
                sky.settle(&self.name);
            }
        });
        came?;
        self.network = network;
        Ok(())
    }

    fn receivers(&self) -> u32 {
        let mut panics = false;
        self.air.set(|sky| panics = std::mem::take(&mut sky.panics));
        assert!(!panics, "it was told to");
        self.air.sky().receivers
    }

    fn port(&self) -> Option<u16> {
        self.air.sky().ports.get(&self.name).copied()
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
        self.air.stand(&self.name);
        Ok(())
    }

    fn voice(&mut self) -> Box<dyn SoundSender> {
        Box::new(Voice(self.air.clone(), self.name.clone()))
    }
}

impl Drop for PretendSender {
    fn drop(&mut self) {
        let mut is_slow = false;
        (self.air).set(|sky| is_slow = sky.is_slow.take_if(|it| *it == self.name).is_some());
        if is_slow {
            sleep(Duration::from_secs(1));
        }
        self.air.set(|sky| {
            let at = sky.names.iter().position(|name| *name == self.name);
            sky.names.remove(at.unwrap());
            sky.ports.remove(&self.name);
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
