//! NDI and the pictures for it, both only pretended.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::bail;
use ndi_output::{
    Network, PictureForm, Pictures, Sender, SentPicture, SentSound, Slot, SoundSender,
};
use rig_core::slots::{Grid, Ticks};
use vs_api::SourceId;
use vs_media::{Air, Feeds};

use crate::vswitcher::LIMIT;

const SIZE: (u32, u32) = (4, 2);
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
    /// The next sender that is asked for something panics.
    pub panics: bool,
    /// The one with this name takes so long to leave. Nothing when it begins to.
    pub is_slow: Option<(&'static str, Duration)>,
    /// Who is in the network now, and on which port.
    pub ports: BTreeMap<String, u16>,
    /// The pictures that are taken now.
    pub feeds: Vec<SourceId>,
    /// How often one was asked for.
    pub asked: usize,
    pub sent: BTreeMap<String, Sent>,
}

/// What went out under one name.
#[derive(Clone, Debug, Default)]
pub struct Sent {
    /// The slot of a picture, and what it shows. Nothing is black.
    pub pictures: Vec<(Slot, Option<u8>)>,
    pub sounds: Vec<(Slot, Vec<f32>)>,
}

#[derive(Clone, Default)]
pub struct Pretend(Arc<Mutex<Sky>>);

pub fn grid() -> Grid {
    Grid::new(30.try_into().unwrap())
}

fn slot_of(timecode_100ns: i64) -> Slot {
    let slot = grid().slot_of_stamp(timecode_100ns as u64);
    let start = grid().start_of(slot);
    assert_eq!(start, timecode_100ns as u64, "it is off the grid");
    slot
}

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
    fn feed(&self, show: &SourceId) -> anyhow::Result<Box<dyn Pictures>> {
        self.set(|sky| {
            sky.feeds.push(show.clone());
            sky.asked += 1;
        });
        Ok(Box::new(PretendFeed {
            air: self.clone(),
            show: show.clone(),
            ticks: Ticks::new(grid()),
            pixels: vec![look(show.as_str()); (SIZE.0 * SIZE.1 * 2) as usize],
        }))
    }
}

struct PretendFeed {
    air: Pretend,
    show: SourceId,
    ticks: Ticks,
    pixels: Vec<u8>,
}

impl Pictures for PretendFeed {
    fn next(&mut self, within: Duration) -> anyhow::Result<Option<SentPicture<'_>>> {
        let mut hangs = None;
        self.air.set(|sky| hangs = sky.hangs.take());
        if let Some(long) = hangs {
            sleep(long);
            bail!("the card hangs");
        }
        if self.air.sky().is_dark {
            sleep(within);
            return Ok(None);
        }
        let tick = self.ticks.wait();
        Ok(Some(SentPicture {
            form: PictureForm::Uyvy,
            width: SIZE.0,
            height: SIZE.1,
            pixels: &self.pixels,
            timecode_100ns: grid().start_of(tick.slot) as i64,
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
    fn sender(&self, name: &str, rate: NonZeroU32) -> anyhow::Result<Box<dyn Sender>> {
        assert_eq!(rate.get(), 30);
        self.set(|sky| {
            // The lowest one that is free, as the real library does it.
            let is_free = |port: &u16| sky.ports.values().all(|taken| taken != port);
            let port = (5961..).find(is_free).unwrap();
            sky.ports.insert(name.into(), port);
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

impl Sender for PretendSender {
    fn follow_network(&mut self) -> anyhow::Result<()> {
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

    fn picture(&mut self, picture: &SentPicture) -> anyhow::Result<()> {
        let bytes = picture.width * picture.height * 2;
        assert_eq!(picture.pixels.len() as u32, bytes);
        // Pixel after pixel it takes too long without optimisations.
        let is_black = picture.pixels == BLACK.repeat(picture.pixels.len() / 4);
        let shows = (!is_black).then(|| picture.pixels[0]);
        let slot = slot_of(picture.timecode_100ns);
        self.air.set(|sky| {
            let sent = sky.sent.entry(self.name.clone()).or_default();
            sent.pictures.push((slot, shows));
        });
        Ok(())
    }

    fn voice(&mut self) -> Box<dyn SoundSender> {
        Box::new(Voice(self.air.clone(), self.name.clone()))
    }
}

impl Drop for PretendSender {
    fn drop(&mut self) {
        let mut slow = None;
        (self.air).set(|sky| slow = sky.is_slow.take_if(|it| it.0 == self.name));
        if let Some((_, long)) = slow {
            sleep(long);
        }
        self.air.set(|sky| {
            sky.ports.remove(&self.name);
        });
    }
}

impl SoundSender for Voice {
    fn sound(&mut self, sound: &SentSound) -> anyhow::Result<()> {
        let slot = slot_of(sound.timecode_100ns);
        self.0.set(|sky| {
            assert!(sky.ports.contains_key(&self.1), "it is sound of nobody");
            let sent = sky.sent.entry(self.1.clone()).or_default();
            sent.sounds.push((slot, sound.planes.to_vec()));
        });
        Ok(())
    }
}
