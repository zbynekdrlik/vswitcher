//! The pictures of the engine on the graphics card, and its encoder. Each recording has a device of its own, so
//! that a failure of one ends no other.
//!
//! No test of the CI covers this: it needs a real card (`tests/card.rs`).

mod device;
mod shots;

use std::mem::forget;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use card_encode::vulkan::{CardEncoder, EncodeError, OwnPicture};
use card_encode::{FrameRate, Profile, Settings, Use};
use card_share::vulkan::CardPictures;
use card_share::{Event, PixelFormat, Reconnecting, ShareName};
use tracing::{info, warn};
use vs_api::SourceId;

use crate::h265::Colour;
use crate::recording::{Card, Encoding, Packet, Packets, Quality, Reel};
use device::Device;
use shots::{Shots, Size};

/// The time between two attempts to connect to the engine.
const AGAIN: Duration = Duration::from_millis(100);
/// How long the card may still work on a picture of the engine before it is asked for again.
const UNFINISHED: Duration = Duration::from_millis(100);
/// How long the encoder may keep a picture. It is for a card that hangs.
const PATIENCE: Duration = Duration::from_secs(2);
/// How long one wait for a packet is.
const TURN: Duration = Duration::from_secs(1);

/// Which card, and where the engine offers its pictures.
pub struct GraphicsCard {
    /// A part of its name. Without it, it is the fastest one that encodes.
    name: Option<String>,
    share: PathBuf,
}

impl GraphicsCard {
    pub fn new(name: Option<String>, share: PathBuf) -> Self {
        Self { name, share }
    }
}

impl Card for GraphicsCard {
    fn reel(&self, source: &SourceId) -> anyhow::Result<Box<dyn Reel>> {
        let name = ShareName::under(&self.share, &vs_feed::take(source.as_str()))?;
        Ok(Box::new(CardReel {
            name: name.as_str().to_owned(),
            connection: Reconnecting::new(name, AGAIN),
            last: 0,
            trouble: String::new(),
            works: Some(Works {
                encoder: None,
                pictures: None,
                shots: None,
                device: Arc::new(Device::open(self.name.as_deref())?),
            }),
        }))
    }
}

/// What lies on the card. Each goes before what it was made with.
struct Works {
    /// Its end waits until it has read the last shot.
    encoder: Option<CardEncoder>,
    /// Those of the engine, while there is a connection.
    pictures: Option<CardPictures>,
    shots: Option<Shots>,
    device: Arc<Device>,
}

struct CardReel {
    name: String,
    connection: Reconnecting,
    /// The number of the last picture of this connection.
    last: u64,
    /// Why there is no connection, as it was said last.
    trouble: String,
    /// None after the card hung.
    works: Option<Works>,
}

impl Reel for CardReel {
    fn next(&mut self, within: Duration) -> anyhow::Result<Option<i64>> {
        let until = Instant::now() + within;
        loop {
            if let Some(time) = self.keep_next()? {
                return Ok(Some(time));
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            // One that the card still works on was announced already, so there is nothing to wait for.
            let reader = self.connection.reader();
            let is_there = reader.is_some_and(|share| share.offered() > self.last);
            let left = if is_there { Duration::ZERO } else { left };
            match self.connection.wait(left) {
                Event::Connected => self.open()?,
                Event::Fresh | Event::Quiet => {}
                Event::Down(why) => {
                    self.works()?.pictures = None;
                    let why = why.to_string();
                    if self.trouble != why {
                        warn!("{} does not come: {why}", self.name);
                        self.trouble = why;
                    }
                }
            }
        }
    }

    fn begin(&mut self, quality: &Quality) -> anyhow::Result<Encoding> {
        let works = self.works()?;
        let size = works.shots.as_ref().context("no picture came yet")?.size();
        let rate = quality.mbps * 1_000_000;
        let settings = Settings {
            profile: match quality.colour {
                Colour::Quarter => Profile::H265Main,
                Colour::Full => Profile::H265Main444,
            },
            input: PixelFormat::Yuv422,
            width: size.width,
            height: size.height,
            frame_rate: FrameRate {
                pictures: quality.rate.get(),
                seconds: 1,
            },
            rate,
            highest_rate: rate,
            purpose: Use::Record,
        };
        let (encoder, packets) = CardEncoder::new(&works.device.encode, settings)?;
        works.encoder = Some(encoder);
        Ok(Encoding {
            width: size.width,
            height: size.height,
            packets: Box::new(CardPackets {
                packets,
                _device: Arc::clone(&works.device),
            }),
        })
    }

    fn fresh(&mut self, grid_ns: i64) -> anyhow::Result<()> {
        let shots = self.works()?.shots.as_mut();
        shots.context("no picture came yet")?.turn();
        self.again(grid_ns)
    }

    fn again(&mut self, grid_ns: i64) -> anyhow::Result<()> {
        let works = self.works()?;
        let shot = works.shots.as_mut().context("no picture came yet")?;
        let shot = shot.current();
        let encoder = works.encoder.as_mut().context("there is no encoder yet")?;
        let picture = OwnPicture {
            planes: &shot.planes,
            after: None,
        };
        // SAFETY: the images are of the encoder's device and were made to be copied from. The copy to them is
        // over and was made on a queue of the family that the encoder copies with; it left them in `GENERAL`.
        // Nobody writes to them until `read`, see `keep_next`.
        let submitted = unsafe { encoder.encode(picture, grid_ns, false)? };
        shot.read = submitted.read;
        Ok(())
    }
}

impl CardReel {
    fn works(&mut self) -> anyhow::Result<&mut Works> {
        self.works.as_mut().context("the card hung")
    }

    /// Opens the pictures of a new connection.
    fn open(&mut self) -> anyhow::Result<()> {
        let share = self.connection.reader_mut().context("not connected")?;
        // What is there already was drawn for somebody before.
        self.last = share.offered();
        let spec = *share.spec();
        ensure!(
            spec.format == PixelFormat::Yuv422,
            "it is no picture for a recording"
        );
        let size = Size {
            width: spec.width,
            height: spec.height,
        };
        let works = self.works.as_mut().context("the card hung")?;
        works.pictures = Some(CardPictures::open(&works.device.sharing, share)?);
        match &works.shots {
            None => works.shots = Some(Shots::new(&works.device, size)?),
            Some(shots) => ensure!(shots.size() == size, "the picture has another size now"),
        }
        self.trouble.clear();
        info!("{} comes", self.name);
        Ok(())
    }

    /// Copies the picture after the last one, if there is one. Gives its time.
    fn keep_next(&mut self) -> anyhow::Result<Option<i64>> {
        loop {
            let works = self.works.as_mut().context("the card hung")?;
            let (Some(share), Some(pictures), Some(shots)) =
                (self.connection.reader(), &works.pictures, &mut works.shots)
            else {
                return Ok(None);
            };
            let Some(picture) = pictures.after_finished(share, self.last, UNFINISHED)? else {
                return Ok(None);
            };
            let missed = picture.number - self.last - 1;
            self.last = picture.number;
            // The encoder may still read what was there.
            if let Some(encoder) = &works.encoder {
                let is_free = encoder.wait_read(shots.next().read, PATIENCE)?;
                ensure!(is_free, "the card does not encode any more");
            }
            if let Err(why) = shots.copy(pictures, &picture) {
                // The card may still work with everything that is here.
                forget(self.works.take());
                return Err(why);
            }
            if missed > 0 {
                warn!(
                    "{}: {missed} pictures were gone before they were taken",
                    self.name
                );
            }
            // The engine never waits: it may have drawn over the picture before the copy was done.
            if share.still_valid(&picture) {
                return Ok(Some(picture.grid_ns));
            }
            warn!("{}: a picture was gone while it was taken", self.name);
        }
    }
}

struct CardPackets {
    packets: card_encode::vulkan::Packets,
    /// It has to outlive them.
    _device: Arc<Device>,
}

impl Packets for CardPackets {
    fn next(&mut self) -> anyhow::Result<Option<Packet>> {
        loop {
            return match self.packets.next_packet(TURN) {
                Ok(Some(packet)) => Ok(Some(Packet {
                    grid_ns: packet.grid_ns,
                    key: packet.key,
                    data: packet.data,
                })),
                Ok(None) => continue,
                Err(EncodeError::Ended) => Ok(None),
                Err(why) => Err(why.into()),
            };
        }
    }
}
