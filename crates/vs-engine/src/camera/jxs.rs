//! A camera that sends JPEG XS.

use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};
use tracing::{info, warn};
use vs_gpu::{Picture, Size};

use super::{Arrivals, Arrived, Traffic};

/// How long datagrams may come without a picture before the receiver is of no use.
const NO_USE: Duration = Duration::from_secs(2);

/// It takes only the first camera it hears, so a spare one with another number needs a new receiver.
pub(super) struct Jxs {
    /// Of the camera, for the log.
    name: String,
    receiver: JxsReceiver,
    /// When the last picture came, or when there was nothing to receive.
    useful: Instant,
}

impl Jxs {
    pub fn open(name: &str, config: ReceiverConfig) -> anyhow::Result<Self> {
        let receiver = JxsReceiver::bind(config).with_context(|| config.listen.to_string())?;
        info!("{name}: {}", receiver.listen_line()?);
        Ok(Self {
            name: name.to_owned(),
            receiver,
            useful: Instant::now(),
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
        // Where nothing came at all, nothing is wrong with the receiver.
        if self.receiver.totals().datagrams == 0 {
            self.useful = Instant::now();
        } else if self.useful.elapsed() >= NO_USE {
            bail!("no more pictures");
        }
        let Some(frame) = self.receiver.poll(within)? else {
            return Ok(None);
        };
        self.useful = Instant::now();
        let planes = &frame.planes;
        Ok(Some(Arrived {
            stamp: frame.timecode_100ns,
            size: Size {
                width: planes.width(),
                height: planes.height(),
            },
            picture: Picture {
                y: planes.y(),
                u: planes.u(),
                v: planes.v(),
            },
        }))
    }

    fn traffic(&mut self) -> Traffic {
        let totals = self.receiver.totals();
        let missing = self.receiver.take_hold_stats().frames_skipped;
        Traffic {
            received: totals.frames,
            damaged: Some(totals.concealed_frames),
            lost: Some(missing + totals.undecodable_frames),
            left_out: totals.dropped_unread,
        }
    }
}
