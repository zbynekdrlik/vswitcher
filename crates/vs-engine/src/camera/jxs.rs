//! A camera that sends JPEG XS.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};
use tracing::{info, warn};
use vs_api::Resends;
use vs_gpu::{Decoded, Picture, Size};

use super::{Arrivals, Arrived, Traffic};
use crate::quality::Volume;

/// How long datagrams may come without a picture before the receiver is of no use.
const NO_USE: Duration = Duration::from_secs(2);

/// When no datagram comes for so long, nothing is wrong with the receiver.
const SILENCE: Duration = Duration::from_millis(500);

/// It takes only the first camera it hears, so a spare one with another number needs a new receiver. One to which
/// nothing comes is kept: only it knows then how many pictures the camera has sent meanwhile.
pub(super) struct Jxs {
    /// Of the camera, for the log.
    name: String,
    receiver: JxsReceiver,
    /// How long a picture waits for what is missing, in ms.
    hold: u32,
    /// Whether half of its size is enough now.
    is_small: Arc<AtomicBool>,
    /// Whether only half of the last picture was decoded.
    was_small: bool,
    /// How many pixels the camera sent in the last picture.
    pixels: u64,
    hearing: Hearing,
}

impl Jxs {
    pub fn open(
        name: &str,
        config: ReceiverConfig,
        is_small: Arc<AtomicBool>,
    ) -> anyhow::Result<Self> {
        let receiver = JxsReceiver::bind(config).with_context(|| config.listen.to_string())?;
        info!("{name}: {}", receiver.listen_line()?);
        Ok(Self {
            name: name.to_owned(),
            receiver,
            hold: config.hold_ms,
            is_small,
            was_small: false,
            pixels: 0,
            hearing: Hearing::new(Instant::now()),
        })
    }
}

impl Arrivals for Jxs {
    fn next(&mut self, within: Duration) -> anyhow::Result<Option<Arrived<'_>>> {
        if let Some(line) = self.receiver.take_window_line() {
            info!("{}: {line}", self.name);
            if let Some(e) = self.receiver.take_last_error() {
                warn!("{}: {e}", self.name);
            }
        }
        let datagrams = self.receiver.totals().datagrams;
        if self.hearing.is_of_no_use(datagrams, Instant::now()) {
            bail!("no more pictures");
        }
        self.receiver
            .set_small(self.is_small.load(Ordering::Relaxed));
        let Some(frame) = self.receiver.poll(within)? else {
            return Ok(None);
        };
        self.hearing.useful = Instant::now();
        if frame.small != self.was_small {
            self.was_small = frame.small;
            let part = if frame.small { "half" } else { "all" };
            info!("{}: {part} of its size is decoded", self.name);
        }
        let planes = &frame.planes;
        let picture = Picture {
            y: planes.y(),
            u: planes.u(),
            v: planes.v(),
        };
        let (times, picture) = match frame.small {
            true => (2, Decoded::Half(picture)),
            false => (1, Decoded::Whole(picture)),
        };
        let size = Size {
            width: planes.width() * times,
            height: planes.height() * times,
        };
        self.pixels = u64::from(size.width) * u64::from(size.height);
        Ok(Some(Arrived {
            stamp: frame.timecode_100ns,
            size,
            picture,
        }))
    }

    fn traffic(&mut self) -> Traffic {
        let totals = self.receiver.totals();
        // It holds nothing when it has no reserve.
        let held = self.receiver.hold_counts().unwrap_or_default();
        let said = self.receiver.take_hold_stats().sender;
        Traffic {
            received: totals.frames,
            damaged: Some(totals.concealed_frames),
            // It knows nothing of the time before it was opened, so all of them are counted by their times.
            lost: said.map(|said| lost_on_way(said.lost, totals.undecodable_frames)),
            cut: 0,
            unsent: said.map(|said| said.left_out),
            // What it said before is not true for ever.
            has_signal: said
                .filter(|_| !self.hearing.is_silent)
                .and_then(|said| said.signal),
            left_out: totals.dropped_unread,
            resends: Some(Resends {
                resend_hold_ms: self.hold,
                asked: held.asked_datagrams,
                asked_slices: held.asked_slices,
                recovered: held.recovered,
                too_late: held.too_late,
            }),
            volume: Some(Volume {
                bytes: totals.bytes,
                pictures: totals.frames + totals.undecodable_frames + totals.dropped_unread,
                pixels: self.pixels,
            }),
        }
    }
}

/// Whether something comes to a receiver, and whether it makes pictures of it.
struct Hearing {
    /// So many datagrams had come when more of them were seen the last time.
    datagrams: u64,
    heard: Instant,
    is_silent: bool,
    /// When the last picture came, or when there was nothing to receive.
    useful: Instant,
}

impl Hearing {
    fn new(now: Instant) -> Self {
        Self {
            datagrams: 0,
            heard: now,
            is_silent: false,
            useful: now,
        }
    }

    /// So many datagrams have come until now.
    fn is_of_no_use(&mut self, datagrams: u64, now: Instant) -> bool {
        if datagrams != self.datagrams {
            self.datagrams = datagrams;
            self.heard = now;
        }
        self.is_silent = now - self.heard >= SILENCE;
        if self.is_silent {
            self.useful = now;
        }
        now - self.useful >= NO_USE
    }
}

/// The pictures that the camera sent and nobody could use. For the camera, one that came and could not be read is no
/// lost one.
fn lost_on_way(lost: u64, unreadable: u64) -> u64 {
    lost + unreadable
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_receiver_is_given_up_when_something_comes_and_no_picture() {
        let begun = Instant::now();
        let mut hearing = Hearing::new(begun);
        let mut at = |ms, datagrams| {
            let is_of_no_use = hearing.is_of_no_use(datagrams, begun + Duration::from_millis(ms));
            (is_of_no_use, hearing.is_silent)
        };
        // Nothing has come yet. That can last.
        assert_eq!(at(499, 0), (false, false));
        assert_eq!(at(500, 0), (false, true));
        assert_eq!(at(60_000, 0), (false, true));
        // Now something comes, with a short pause in it.
        assert_eq!(at(60_100, 40), (false, false));
        assert_eq!(at(60_599, 40), (false, false));
        assert_eq!(at(61_000, 90), (false, false));
        assert_eq!(at(61_999, 91), (false, false));
        assert_eq!(at(62_000, 92), (true, false));
        // The way is cut, and it is whole again.
        assert_eq!(at(62_500, 92), (false, true));
        assert_eq!(at(90_000, 92), (false, true));
        assert_eq!(at(90_010, 93), (false, false));
        assert_eq!(at(91_999, 200), (false, false));
        assert_eq!(at(92_000, 201), (true, false));
    }

    #[test]
    fn a_picture_that_could_not_be_read_was_sent_too() {
        assert_eq!(lost_on_way(3, 2), 5);
        assert_eq!(lost_on_way(0, 2), 2);
    }
}
