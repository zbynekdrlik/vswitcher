use std::io;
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

/// So many seconds without a picture taken mean that the program goes nowhere.
const LOST_S: u64 = 3;

/// The program as JPEG XS. It never waits: the encoder and the network have their own threads.
pub struct Output {
    config: LinkConfig,
    grid: Grid,
    size: Size,
    link: Option<JxsHandoff>,
    starting: Receiver<JxsHandoff>,
    /// Slots since the last picture that was taken.
    lost: u64,
    /// The other end was silent in the last window of the link. It reports every second.
    silent: bool,
    sent: Sent,
}

/// Starts the link in the background, again and again until it works: after a start of the whole box the
/// name of the target may not be known yet.
fn start_link(config: LinkConfig) -> io::Result<Receiver<JxsHandoff>> {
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
    Ok(starting)
}

impl Output {
    pub fn start(config: LinkConfig, grid: Grid, size: Size) -> io::Result<Self> {
        Ok(Self {
            starting: start_link(config.clone())?,
            config,
            grid,
            size,
            link: None,
            lost: 0,
            silent: false,
            sent: Sent::default(),
        })
    }

    /// Whether nobody has taken the program for some seconds.
    pub fn is_lost(&self) -> bool {
        self.silent || self.lost >= self.limit()
    }

    fn limit(&self) -> u64 {
        LOST_S * self.grid.rate()
    }

    /// Hands over the program of a slot. Its stamp is the start of the slot.
    pub fn send(&mut self, slot: Slot, picture: &Picture) {
        if self.link.is_none() {
            self.link = self.starting.try_recv().ok();
        }
        self.lost += 1;
        let Some(link) = &self.link else {
            self.sent.no_link += 1;
            return;
        };
        if let Some((_, window)) = link.take_window() {
            self.silent = window.reports == 0;
        }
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
            Offered::Taken => {
                self.sent.taken += 1;
                self.lost = 0;
            }
            Offered::OffGrid | Offered::Busy | Offered::Refused => {
                self.sent.dropped += 1;
                if self.lost.is_multiple_of(self.limit()) {
                    self.start_again();
                }
            }
        }
    }

    /// The link takes nothing any more, so a new one takes its place.
    fn start_again(&mut self) {
        warn!("the link of the program takes no pictures and starts anew");
        let old = self.link.take();
        // Its threads may need a while to end.
        thread::spawn(move || drop(old));
        match start_link(self.config.clone()) {
            Ok(starting) => self.starting = starting,
            Err(e) => warn!("the link of the program does not start: {e}"),
        }
    }

    pub fn sent(&self) -> Sent {
        self.sent
    }
}
