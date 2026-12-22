use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use jiff::ZonedDateTime;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior, interval};
use tracing::{error, info, warn};
use vs_api::{Change, Done, ErrorCode, Failed, Outcome, Signal, SourceId, SourceKind};
use vs_core::{Applied, CommandError, Effect, Now, Setup, Stored, Switcher};
use vs_server::{Link, Request, Watch};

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
    let mut switcher = Switcher::new(setup).context("vswitcher cannot start with these sources")?;
    if let Some(path) = store.clone() {
        match tokio::task::spawn_blocking(move || Stored::load(&path)).await? {
            Ok(None) => info!("no stored settings yet"),
            Ok(Some(stored)) => {
                for e in switcher.restore(stored) {
                    warn!("left out of the stored settings: {e}");
                }
            }
            Err(e) => {
                error!("starts with the default settings: {e}");
                switcher.settings_lost();
            }
        }
    }
    for source in switcher.state().sources {
        if source.kind != SourceKind::Composition {
            switcher.set_signal(&source.id, Signal::Ok)?;
        }
    }
    let (link, requests) = Link::new();
    let (pretend, pretends) = mpsc::channel(8);
    let saves = store.map(|path| {
        let (saves, jobs) = mpsc::unbounded_channel();
        tokio::spawn(save(path, jobs));
        saves
    });
    let owner = Owner {
        switcher,
        rate,
        started: Instant::now(),
        changes: broadcast::channel(256).0,
        saves,
    };
    tokio::spawn(owner.run(requests, pretends));
    Ok(Simulator { link, pretend })
}

struct Owner {
    switcher: Switcher,
    rate: u32,
    started: Instant,
    changes: broadcast::Sender<Change>,
    /// Where settings go to be stored. None when they are not kept.
    saves: Option<mpsc::UnboundedSender<Save>>,
}

/// Settings on their way to the disk, and who waits until they are there.
struct Save {
    stored: Stored,
    done: Done,
    reply: oneshot::Sender<Outcome>,
}

/// Stores settings one after another, apart from the mixing: a slow disk must not hold a cut.
async fn save(path: PathBuf, mut jobs: mpsc::UnboundedReceiver<Save>) {
    while let Some(Save {
        stored,
        done,
        reply,
    }) = jobs.recv().await
    {
        let path = path.clone();
        let saved = match tokio::task::spawn_blocking(move || stored.save(&path)).await {
            Ok(saved) => saved.map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        let outcome = match saved {
            Ok(()) => Outcome::Done(done),
            Err(e) => {
                error!("settings are not stored: {e}");
                Outcome::Failed(Failed::new(ErrorCode::NotStored, e))
            }
        };
        let _ = reply.send(outcome);
    }
}

impl Owner {
    async fn run(
        mut self,
        mut requests: mpsc::Receiver<Request>,
        mut pretends: mpsc::Receiver<Pretend>,
    ) {
        let mut frames = interval(Duration::from_secs(1) / self.rate);
        frames.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = frames.tick() => {
                    let frame = self.frame();
                    let change = self.switcher.step(frame);
                    self.tell(change);
                }
                request = requests.recv() => match request {
                    Some(request) if request.is_abandoned() => {
                        warn!("left out, nobody waits for it: {request:?}");
                    }
                    Some(request) => self.serve(request),
                    None => return,
                },
                Some(p) = pretends.recv() => {
                    let done = self.switcher.set_signal(&p.source, p.signal);
                    let done = done.map(|change| self.tell(change)).map_err(Failed::from);
                    let _ = p.reply.send(done);
                }
            }
        }
    }

    fn frame(&self) -> u64 {
        let ms = self.started.elapsed().as_millis() as u64;
        ms * u64::from(self.rate) / 1000
    }

    fn tell(&self, change: Option<Change>) {
        if let Some(change) = change {
            // An error only means that nobody listens now.
            let _ = self.changes.send(change);
        }
    }

    /// An answer nobody waits for any more is no failure, so the results of `send` are left.
    fn serve(&mut self, request: Request) {
        match request {
            Request::Command { command, reply } => {
                let now = Now {
                    frame: self.frame(),
                    clock: ZonedDateTime::now(),
                };
                let applied = self.switcher.apply(command, &now);
                self.finish(applied, reply);
            }
            Request::SetSettings { settings, reply } => {
                let applied = self.switcher.set_settings(settings);
                self.finish(applied, reply);
            }
            Request::SetView {
                view,
                layout,
                reply,
            } => {
                let applied = self.switcher.set_view(view, layout);
                self.finish(applied, reply);
            }
            Request::Settings { reply } => {
                let _ = reply.send(self.switcher.settings());
            }
            Request::Watch { reply } => {
                let _ = reply.send(Watch {
                    state: self.switcher.state(),
                    changes: self.changes.subscribe(),
                });
            }
        }
    }

    fn finish(&mut self, applied: Result<Applied, CommandError>, reply: oneshot::Sender<Outcome>) {
        let applied = match applied {
            Ok(applied) => applied,
            Err(e) => {
                let _ = reply.send(Outcome::Failed(e.into()));
                return;
            }
        };
        self.tell(applied.change);
        let mut store = false;
        for effect in applied.effects {
            match effect {
                Effect::StartRecording { file } => info!("pretends to record {file}"),
                Effect::StopRecording => info!("pretends to stop recording"),
                Effect::ReloadPage(page) => match self.switcher.set_signal(&page, Signal::Ok) {
                    Ok(change) => self.tell(change),
                    Err(e) => error!("{e}"),
                },
                Effect::Store => store = true,
            }
        }
        let done = Done {
            rev: self.switcher.state().rev,
            ..applied.done
        };
        match &self.saves {
            Some(saves) if store => {
                // The task that stores ends only with this one.
                let _ = saves.send(Save {
                    stored: self.switcher.stored(),
                    done,
                    reply,
                });
            }
            _ => {
                let _ = reply.send(Outcome::Done(done));
            }
        }
    }
}
