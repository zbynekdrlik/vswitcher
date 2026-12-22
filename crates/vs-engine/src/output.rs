use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use camera_box_jxs::jxs_send::{JxsHandoff, JxsSender, LinkConfig, Offered, RawFrame, RawLayout};
use tracing::{info, warn};
use vs_gpu::{Picture, Size};

use crate::grid::{Grid, Slot};

/// The time between two attempts to start the link.
const AGAIN: Duration = Duration::from_secs(2);

/// What happened to the program pictures since the start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    pub taken: u64,
    /// The encoder did not take them.
    pub dropped: u64,
    /// The link was not there yet.
    pub no_link: u64,
}

/// The program as JPEG XS. It never waits: the encoder and the network have their own threads.
pub struct Output {
    grid: Grid,
    size: Size,
    link: Option<JxsHandoff>,
    starting: Receiver<JxsHandoff>,
    sent: Sent,
}

impl Output {
    /// Starts the link in the background, again and again until it works: after a start of the whole box
    /// the name of the target may not be known yet.
    pub fn start(config: LinkConfig, grid: Grid, size: Size) -> std::io::Result<Self> {
        let (started, starting) = channel();
        thread::Builder::new()
            .name("program-link".into())
            .spawn(move || {
                loop {
                    match JxsSender::start_link(config.clone()) {
                        Ok(link) => {
                            info!("the program goes to {}", config.target);
                            // Nobody waits for the link after a stop.
                            return drop(started.send(link));
                        }
                        Err(e) => warn!("the program does not go to {}: {e}", config.target),
                    }
                    thread::sleep(AGAIN);
                }
            })?;
        Ok(Self {
            grid,
            size,
            link: None,
            starting,
            sent: Sent::default(),
        })
    }

    /// Hands over the program of a slot. Its stamp is the start of the slot.
    pub fn send(&mut self, slot: Slot, picture: &Picture) {
        if self.link.is_none() {
            self.link = self.starting.try_recv().ok();
        }
        let Some(link) = &self.link else {
            self.sent.no_link += 1;
            return;
        };
        let width = self.size.width as usize;
        let offered = link.offer_raw(&RawFrame {
            layout: RawLayout::I422,
            width: self.size.width,
            height: self.size.height,
            planes: [picture.y, picture.u, picture.v],
            strides: [width, width / 2, width / 2],
            timecode_100ns: self.grid.start_of(slot) as i64,
            emit_fps: self.grid.rate() as u32,
        });
        match offered {
            Offered::Taken => self.sent.taken += 1,
            Offered::OffGrid | Offered::Busy | Offered::Refused => self.sent.dropped += 1,
        }
    }

    pub fn sent(&self) -> Sent {
        self.sent
    }
}
