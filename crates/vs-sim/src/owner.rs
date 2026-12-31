use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use jiff::ZonedDateTime;
use rig_core::slots::{Grid, Slot, Ticks};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior, interval};
use vs_api::*;
use vs_core::{Effect, Setup};
use vs_desk::Desk;
use vs_link::{Link, Request};

use crate::recorder::Recorder;

/// Asks for a source to pretend another signal.
#[derive(Debug)]
pub(crate) struct Pretend {
    pub source: SourceId,
    pub signal: Signal,
    pub reply: oneshot::Sender<Result<(), Failed>>,
}

/// A running vswitcher without pictures.
#[derive(Clone)]
pub struct Simulator {
    /// For the server.
    pub link: Link,
    pub(crate) pretend: mpsc::Sender<Pretend>,
}

/// Starts vswitcher. Settings and layouts are kept in `store`, or nowhere without one.
pub async fn start(setup: Setup, store: Option<PathBuf>) -> anyhow::Result<Simulator> {
    let rate = setup.rate;
    let grid = Grid::new(NonZeroU32::new(rate).context("no pictures at all")?);
    // Reading the settings may wait for the disk.
    let mut desk = tokio::task::spawn_blocking(move || Desk::open(setup, store)).await??;
    let clock = Clock::start(grid);
    let frame = clock.tell(&mut desk);
    for source in desk.switcher().state().sources {
        if source.kind != SourceKind::Composition {
            desk.set_signal(&source.id, Signal::Ok)?;
        }
    }
    tell_cameras(&mut desk, &clock);
    let report = Recorder::default().report(&desk.switcher().state());
    tell(&mut desk, report, frame);
    let (link, requests) = Link::new();
    let (pretend, pretends) = mpsc::channel(8);
    tokio::spawn(run(desk, rate, clock, requests, pretends));
    Ok(Simulator { link, pretend })
}

/// The pretended pictures of the program: each has its frame and its time, as those of the engine.
struct Clock {
    begun: ZonedDateTime,
    started: Instant,
    grid: Grid,
    first: Slot,
}

impl Clock {
    fn start(grid: Grid) -> Self {
        Self {
            begun: ZonedDateTime::now(),
            started: Instant::now(),
            grid,
            first: grid.slot_at(Ticks::now()),
        }
    }

    /// Tells the desk which picture is made now, and gives its frame.
    fn tell(&self, desk: &mut Desk) -> u64 {
        let frame = self.started.elapsed().as_millis() as u64 * self.grid.rate() / 1000;
        desk.set_time(self.grid.start_ns(self.first.later(frame)));
        frame
    }
}

/// The cameras as they are pretended. Nobody counts their pictures.
fn cameras(state: &State) -> Vec<Reception> {
    let cameras = state
        .sources
        .iter()
        .filter(|s| s.kind == SourceKind::Camera);
    let reception = |(source, port): (&Source, u32)| Reception {
        camera: source.id.clone(),
        way: Way::JpegXs,
        address: format!("0.0.0.0:{port}"),
        signal: source.signal,
        received: 0,
        damaged: Some(0),
        lost: Some(0),
        left_out: Some(0),
        has_signal: Some(true),
        shown: 0,
        repeated: 0,
        dropped: 0,
        surplus: Some(0),
        off_clock: 0,
        latency_ms: Some(80),
        resends: Some(Resends {
            resend_hold_ms: 27,
            ..Resends::default()
        }),
    };
    cameras.zip(7001..).map(reception).collect()
}

/// A computer that keeps up.
fn performance(state: &State, begun: &ZonedDateTime) -> Performance {
    let highest = Quality {
        bits_per_pixel: Quality::HIGHEST,
        lowest_in_hour: Quality::HIGHEST,
    };
    let reserve = |camera: Reception| {
        let comes = camera.signal == Signal::Ok;
        CameraReserve {
            camera: camera.camera,
            reserve_ms: comes.then_some(19),
            lost_in_hour: 0,
            last_loss: None,
            left_out_in_hour: Some(0),
            last_left_out: None,
            no_signal: None,
            quality: comes.then_some(highest),
        }
    };
    Performance {
        slot_ms: 33.3,
        seconds: vec![
            Second {
                longest_ms: 6.2,
                missed: 0,
            };
            60
        ],
        missed: 0,
        missed_at: None,
        missed_at_start: Some(0),
        ready_at: Some(begun.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()),
        cameras: cameras(state).into_iter().map(reserve).collect(),
        stream: Some(Stream {
            address: "stream.lan:7100".into(),
            quality: Some(highest),
        }),
        computer: Computer {
            clock_locked: Some(true),
            card_percent: Some(35),
            card_celsius: Some(48),
            processor_percent: Some(20),
            processor_celsius: Some(57),
            memory_percent: Some(48),
            memory_locked: Some(true),
        },
    }
}

fn tell_cameras(desk: &mut Desk, clock: &Clock) {
    let state = desk.switcher().state();
    desk.set_cameras(cameras(&state));
    desk.set_performance(performance(&state, &clock.begun));
}

async fn run(
    mut desk: Desk,
    rate: u32,
    clock: Clock,
    mut requests: mpsc::Receiver<Request>,
    mut pretends: mpsc::Receiver<Pretend>,
) {
    let mut frames = interval(Duration::from_secs(1) / rate);
    frames.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut recorder = Recorder::default();
    let mut reports = interval(Duration::from_secs(1));
    let mut known = ids(&desk);
    loop {
        tokio::select! {
            _ = frames.tick() => {
                let frame = clock.tell(&mut desk);
                desk.step(frame);
            }
            request = requests.recv() => match request {
                Some(request) => {
                    let frame = clock.tell(&mut desk);
                    desk.serve(request, frame, pretend);
                    show_new(&mut desk, &mut known);
                    if let Some(news) = recorder.follow(&desk.switcher().state(), &ZonedDateTime::now()) {
                        tell(&mut desk, news, frame);
                    }
                }
                None => return,
            },
            _ = reports.tick() => {
                let frame = clock.tell(&mut desk);
                let report = recorder.report(&desk.switcher().state());
                tell(&mut desk, report, frame);
            }
            Some(p) = pretends.recv() => {
                clock.tell(&mut desk);
                let done = desk.set_signal(&p.source, p.signal);
                tell_cameras(&mut desk, &clock);
                // The one who asked may be gone.
                let _ = p.reply.send(done.map_err(Failed::from));
            }
        }
    }
}

fn ids(desk: &Desk) -> BTreeSet<SourceId> {
    let sources = desk.switcher().state().sources.into_iter();
    sources.map(|source| source.id).collect()
}

/// A page or an NDI source that people have just added pretends a picture as the others do.
fn show_new(desk: &mut Desk, known: &mut BTreeSet<SourceId>) {
    let now = ids(desk);
    for source in now.difference(known) {
        // A scene has no picture of its own, so nothing is pretended for it.
        let _ = desk.set_signal(source, Signal::Ok);
    }
    *known = now;
}

/// The real recorder sends its report over the network, as any other command.
fn tell(desk: &mut Desk, report: Report, frame: u64) {
    let (reply, _answer) = oneshot::channel();
    let command = Command::Recorder(report);
    let request = Request::Command {
        command,
        client: None,
        reply,
    };
    desk.serve(request, frame, pretend);
}

/// What the pages would do.
fn pretend(effect: Effect) -> Option<(SourceId, Signal)> {
    match effect {
        Effect::ReloadPage(page) => Some((page, Signal::Ok)),
        Effect::Store => None,
    }
}
