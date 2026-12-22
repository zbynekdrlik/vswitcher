use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use jiff::ZonedDateTime;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::{Instant, interval};
use tracing::{error, info};
use vs_api::{Change, ErrorCode, Failed, Outcome, Signal, SourceId, SourceKind};
use vs_core::{Applied, CommandError, Effect, Mixer, Now, Setup, Stored};
use vs_server::{Link, Request, Watch};

/// Asks for a source to pretend another signal.
#[derive(Debug)]
pub(crate) struct Pretend {
    pub source: SourceId,
    pub signal: Signal,
    pub reply: oneshot::Sender<Result<(), Failed>>,
}

/// A running mixer without pictures.
#[derive(Clone, Debug)]
pub struct Simulator {
    /// For the server.
    pub link: Link,
    pub(crate) pretend: mpsc::Sender<Pretend>,
}

/// Starts the mixer. Settings and layouts are kept in `store`, or nowhere without one.
pub async fn start(setup: Setup, store: Option<PathBuf>) -> anyhow::Result<Simulator> {
    let rate = setup.rate;
    let mut mixer = Mixer::new(setup).context("the mixer cannot start with these sources")?;
    if let Some(path) = store.clone() {
        let stored = tokio::task::spawn_blocking(move || Stored::load(&path)).await??;
        if let Some(stored) = stored {
            mixer
                .restore(stored)
                .context("the stored settings do not fit the sources")?;
        }
    }
    for source in mixer.state().sources {
        if source.kind != SourceKind::Composition {
            mixer.set_signal(&source.id, Signal::Ok)?;
        }
    }
    let (link, requests) = Link::new();
    let (pretend, pretends) = mpsc::channel(8);
    let owner = Owner {
        mixer,
        rate,
        started: Instant::now(),
        changes: broadcast::channel(256).0,
        store,
    };
    tokio::spawn(owner.run(requests, pretends));
    Ok(Simulator { link, pretend })
}

struct Owner {
    mixer: Mixer,
    rate: u32,
    started: Instant,
    changes: broadcast::Sender<Change>,
    store: Option<PathBuf>,
}

impl Owner {
    async fn run(
        mut self,
        mut requests: mpsc::Receiver<Request>,
        mut pretends: mpsc::Receiver<Pretend>,
    ) {
        let mut frames = interval(Duration::from_secs(1) / self.rate);
        loop {
            tokio::select! {
                _ = frames.tick() => {
                    let frame = self.frame();
                    let change = self.mixer.step(frame);
                    self.tell(change);
                }
                request = requests.recv() => match request {
                    Some(request) => self.serve(request).await,
                    None => return,
                },
                Some(p) = pretends.recv() => {
                    let done = self.mixer.set_signal(&p.source, p.signal);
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
    async fn serve(&mut self, request: Request) {
        match request {
            Request::Command { command, reply } => {
                let now = Now {
                    frame: self.frame(),
                    clock: ZonedDateTime::now(),
                };
                let applied = self.mixer.apply(command, &now);
                let _ = reply.send(self.finish(applied).await);
            }
            Request::SetSettings { settings, reply } => {
                let applied = self.mixer.set_settings(settings);
                let _ = reply.send(self.finish(applied).await);
            }
            Request::SetView {
                view,
                layout,
                reply,
            } => {
                let applied = self.mixer.set_view(view, layout);
                let _ = reply.send(self.finish(applied).await);
            }
            Request::Settings { reply } => {
                let _ = reply.send(self.mixer.settings());
            }
            Request::Watch { reply } => {
                let _ = reply.send(Watch {
                    state: self.mixer.state(),
                    changes: self.changes.subscribe(),
                });
            }
        }
    }

    async fn finish(&mut self, applied: Result<Applied, CommandError>) -> Outcome {
        let applied = match applied {
            Ok(applied) => applied,
            Err(e) => return Outcome::Failed(e.into()),
        };
        self.tell(applied.change);
        for effect in applied.effects {
            match effect {
                Effect::StartRecording { file } => info!("pretends to record {file}"),
                Effect::StopRecording => info!("pretends to stop recording"),
                Effect::ReloadPage(page) => match self.mixer.set_signal(&page, Signal::Ok) {
                    Ok(change) => self.tell(change),
                    Err(e) => error!("{e}"),
                },
                Effect::Store => {
                    if let Err(e) = self.save().await {
                        error!("{e:#}");
                        return Outcome::Failed(Failed::new(
                            ErrorCode::NotStored,
                            format!("{e:#}"),
                        ));
                    }
                }
            }
        }
        let rev = self.mixer.state().rev;
        Outcome::Done(vs_api::Done {
            rev,
            ..applied.done
        })
    }

    async fn save(&self) -> anyhow::Result<()> {
        let Some(path) = self.store.clone() else {
            return Ok(());
        };
        let stored = self.mixer.stored();
        tokio::task::spawn_blocking(move || stored.save(&path)).await??;
        Ok(())
    }
}
