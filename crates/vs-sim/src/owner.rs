use std::path::PathBuf;
use std::time::Duration;

use jiff::ZonedDateTime;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior, interval, interval_at};
use vs_api::{Command, Failed, Report, Signal, SourceId, SourceKind};
use vs_core::{Effect, Setup};
use vs_desk::Desk;
use vs_server::{Link, Request};

use crate::recorder::Recorder;

/// Asks for a source to pretend another signal.
#[derive(Debug)]
pub(crate) struct Pretend {
    pub source: SourceId,
    pub signal: Signal,
    pub reply: oneshot::Sender<Result<(), Failed>>,
}

/// A running vswitcher without pictures.
#[derive(Clone, Debug)]
pub struct Simulator {
    /// For the server.
    pub link: Link,
    pub(crate) pretend: mpsc::Sender<Pretend>,
}

/// Starts vswitcher. Settings and layouts are kept in `store`, or nowhere without one.
pub async fn start(setup: Setup, store: Option<PathBuf>) -> anyhow::Result<Simulator> {
    let rate = setup.rate;
    // Reading the settings may wait for the disk.
    let mut desk = tokio::task::spawn_blocking(move || Desk::open(setup, store)).await??;
    for source in desk.switcher().state().sources {
        if source.kind != SourceKind::Composition {
            desk.set_signal(&source.id, Signal::Ok)?;
        }
    }
    let report = Recorder::default().report(&desk.switcher().state());
    tell(&mut desk, report, 0);
    let (link, requests) = Link::new();
    let (pretend, pretends) = mpsc::channel(8);
    tokio::spawn(run(desk, rate, requests, pretends));
    Ok(Simulator { link, pretend })
}

async fn run(
    mut desk: Desk,
    rate: u32,
    mut requests: mpsc::Receiver<Request>,
    mut pretends: mpsc::Receiver<Pretend>,
) {
    let started = Instant::now();
    let frame = || started.elapsed().as_millis() as u64 * u64::from(rate) / 1000;
    let mut frames = interval(Duration::from_secs(1) / rate);
    frames.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut recorder = Recorder::default();
    let second = Duration::from_secs(1);
    let mut reports = interval_at(started + second, second);
    loop {
        tokio::select! {
            _ = frames.tick() => desk.step(frame()),
            request = requests.recv() => match request {
                Some(request) => {
                    desk.serve(request, frame(), pretend);
                    if let Some(news) = recorder.follow(&desk.switcher().state(), &ZonedDateTime::now()) {
                        tell(&mut desk, news, frame());
                    }
                }
                None => return,
            },
            _ = reports.tick() => {
                let report = recorder.report(&desk.switcher().state());
                tell(&mut desk, report, frame());
            }
            Some(p) = pretends.recv() => {
                let done = desk.set_signal(&p.source, p.signal);
                // The one who asked may be gone.
                let _ = p.reply.send(done.map_err(Failed::from));
            }
        }
    }
}

/// The real recorder sends its report over the network, as any other command.
fn tell(desk: &mut Desk, report: Report, frame: u64) {
    let (reply, _answer) = oneshot::channel();
    let command = Command::Recorder(report);
    desk.serve(Request::Command { command, reply }, frame, pretend);
}

/// What the pages would do.
fn pretend(effect: Effect) -> Option<(SourceId, Signal)> {
    match effect {
        Effect::ReloadPage(page) => Some((page, Signal::Ok)),
        Effect::Store => None,
    }
}
