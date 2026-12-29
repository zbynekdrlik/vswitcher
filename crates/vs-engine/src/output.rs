use std::collections::VecDeque;
use std::io;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use camera_box_jxs::jxs_send::{JxsHandoff, JxsSender, LinkConfig, Offered, RawFrame, RawLayout};
use tracing::{info, warn};
use vs_gpu::{Picture, Size};

use rig_core::slots::{Grid, Slot};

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

/// The program as JPEG XS. The encoder and the network have their own threads, so it holds nobody up.
pub struct Output {
    config: LinkConfig,
    grid: Grid,
    size: Size,
    /// So many pictures wait before they go out.
    waits: usize,
    /// They, the oldest one first.
    waiting: VecDeque<Waiting>,
    link: Option<JxsHandoff>,
    starting: Receiver<JxsHandoff>,
    /// Slots since the last picture that was taken.
    lost: u64,
    /// The other end was silent in the last window of the link. It reports every second.
    silent: bool,
    /// The bits a pixel of the encoder, from the same window.
    bits: Option<u32>,
    /// How many links took the place of another one.
    renewed: u64,
    sent: Sent,
}

/// A picture that has not gone out yet.
#[derive(Default)]
struct Waiting([Vec<u8>; 3]);

impl Waiting {
    /// Takes this picture in the place of the one before.
    fn keep(&mut self, picture: &Picture) {
        let planes = [picture.y, picture.u, picture.v];
        for (kept, plane) in self.0.iter_mut().zip(planes) {
            kept.clear();
            kept.extend_from_slice(plane);
        }
    }

    fn picture(&self) -> Picture<'_> {
        let [y, u, v] = &self.0;
        Picture { y, u, v }
    }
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
    /// The program goes out `waits` slots after it is handed over.
    pub fn start(config: LinkConfig, grid: Grid, size: Size, waits: usize) -> io::Result<Self> {
        Ok(Self {
            starting: start_link(config.clone())?,
            config,
            grid,
            size,
            waits,
            waiting: VecDeque::new(),
            link: None,
            lost: 0,
            silent: false,
            bits: None,
            renewed: 0,
            sent: Sent::default(),
        })
    }

    /// Whether nobody has taken the program for some seconds.
    pub fn is_lost(&self) -> bool {
        self.silent || self.lost >= self.limit()
    }

    /// In how many bits a pixel the program goes. `None` while nobody takes it, and in the first seconds of a link.
    pub fn bits(&self) -> Option<u32> {
        self.bits.filter(|_| !self.is_lost())
    }

    /// How many times a new link took the place of one that took nothing any more. Each begins at the lowest quality.
    pub fn renewed(&self) -> u64 {
        self.renewed
    }

    fn limit(&self) -> u64 {
        LOST_S * self.grid.rate()
    }

    /// Hands over the program of a slot. What goes out now, this one or the oldest of those that wait, has the
    /// start of this slot as its stamp. A slot without a program loses none of them: they go out one later.
    pub fn send(&mut self, slot: Slot, picture: &Picture) {
        if self.waits == 0 {
            return self.offer(slot, picture);
        }
        let mut place = Waiting::default();
        if self.waiting.len() == self.waits
            && let Some(oldest) = self.waiting.pop_front()
        {
            self.offer(slot, &oldest.picture());
            // Its memory is there already.
            place = oldest;
        }
        place.keep(picture);
        self.waiting.push_back(place);
    }

    fn offer(&mut self, slot: Slot, picture: &Picture) {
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
            self.bits = Some(window.bpp);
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
        self.bits = None;
        self.renewed += 1;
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
