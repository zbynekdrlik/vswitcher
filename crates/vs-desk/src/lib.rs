//! The owner of the mixing logic. The simulator and the engine both have one: it does what the server
//! asks for, tells everybody what changed, and stores the settings.
//!
//! It never waits, so it can live in the thread that makes the program.

mod saves;
mod sources;

use std::path::{Path, PathBuf};

use anyhow::Context;
use tokio::sync::{broadcast, oneshot};
use tracing::{error, info, warn};
use vs_api::{Change, Done, Failed, Health, Outcome, Reception, Signal, SourceId};
use vs_core::{Applied, CommandError, Effect, Setup, Stored, Switcher};
use vs_link::{Request, Watch};

use saves::Saves;

pub use sources::strih;

pub struct Desk {
    switcher: Switcher,
    changes: broadcast::Sender<Change>,
    /// None when the settings are not kept.
    saves: Option<Saves>,
    cameras: Vec<Reception>,
}

impl Desk {
    /// Starts the logic with what is stored in `store`, or without a memory when there is none.
    pub fn open(setup: Setup, store: Option<PathBuf>) -> anyhow::Result<Self> {
        let switcher = Switcher::new(setup).context("vswitcher cannot start with these sources")?;
        let mut desk = Self {
            switcher,
            changes: broadcast::channel(256).0,
            saves: None,
            cameras: Vec::new(),
        };
        if let Some(path) = store {
            desk.restore(&path);
            desk.saves = Some(Saves::start(path)?);
        }
        Ok(desk)
    }

    fn restore(&mut self, path: &Path) {
        match Stored::load(path) {
            Ok(None) => info!("no stored settings yet"),
            Ok(Some(stored)) => {
                for e in self.switcher.restore(stored) {
                    warn!("left out of the stored settings: {e}");
                }
            }
            Err(e) => {
                error!("starts with the default settings: {e}");
                self.switcher.settings_lost();
            }
        }
    }

    pub fn switcher(&self) -> &Switcher {
        &self.switcher
    }

    /// Moves to a frame of the program.
    pub fn step(&mut self, frame: u64) {
        let change = self.switcher.step(frame);
        self.tell(change);
    }

    pub fn set_signal(&mut self, source: &SourceId, signal: Signal) -> Result<(), CommandError> {
        let change = self.switcher.set_signal(source, signal)?;
        self.tell(change);
        Ok(())
    }

    pub fn set_card_failed(&mut self, failed: bool) {
        let change = self.switcher.set_card_failed(failed);
        self.tell(change);
    }

    pub fn set_health(&mut self, health: Health) {
        let change = self.switcher.set_health(health);
        self.tell(change);
    }

    pub fn set_program_unheard(&mut self, unheard: bool) {
        let change = self.switcher.set_program_unheard(unheard);
        self.tell(change);
    }

    /// How the pictures of the cameras come. Only whoever asks for it hears it.
    pub fn set_cameras(&mut self, cameras: Vec<Reception>) {
        self.cameras = cameras;
    }

    /// Does what the server asks for in the frame that is made now. `act` does the part outside the logic
    /// (never [`Effect::Store`]), and says when that changed the signal of a source at once.
    pub fn serve(
        &mut self,
        request: Request,
        frame: u64,
        act: impl FnMut(Effect) -> Option<(SourceId, Signal)>,
    ) {
        if request.is_abandoned() {
            warn!("left out, nobody waits for it: {request:?}");
            return;
        }
        // An answer nobody waits for any more is no failure, so the results of `send` are left.
        match request {
            Request::Command { command, reply } => {
                // What ended by this frame is told also when the command is refused.
                self.step(frame);
                let applied = self.switcher.apply(command, frame);
                self.finish(applied, reply, act);
            }
            Request::SetSettings { settings, reply } => {
                let applied = self.switcher.set_settings(settings);
                self.finish(applied, reply, act);
            }
            Request::SetView {
                view,
                layout,
                reply,
            } => {
                let applied = self.switcher.set_view(view, layout);
                self.finish(applied, reply, act);
            }
            Request::Settings { reply } => {
                let _ = reply.send(self.switcher.settings());
            }
            Request::Cameras { reply } => {
                let _ = reply.send(self.cameras.clone());
            }
            Request::Watch { reply } => {
                let _ = reply.send(Watch {
                    state: self.switcher.state(),
                    changes: self.changes.subscribe(),
                });
            }
        }
    }

    fn finish(
        &mut self,
        applied: Result<Applied, CommandError>,
        reply: oneshot::Sender<Outcome>,
        mut act: impl FnMut(Effect) -> Option<(SourceId, Signal)>,
    ) {
        let applied = match applied {
            Ok(applied) => applied,
            Err(e) => {
                let _ = reply.send(Outcome::Failed(Failed::from(e)));
                return;
            }
        };
        self.tell(applied.change);
        let mut store = false;
        for effect in applied.effects {
            if effect == Effect::Store {
                store = true;
            } else if let Some((source, signal)) = act(effect)
                && let Err(e) = self.set_signal(&source, signal)
            {
                error!("{e}");
            }
        }
        // The one who waits hears the number of the state that has everything in it.
        let done = Done {
            rev: self.switcher.rev(),
            ..applied.done
        };
        self.answer(done, store, reply);
    }

    fn answer(&self, done: Done, store: bool, reply: oneshot::Sender<Outcome>) {
        match &self.saves {
            Some(saves) if store => saves.save(self.switcher.stored(), done, reply),
            _ => {
                let _ = reply.send(Outcome::Done(done));
            }
        }
    }

    fn tell(&self, change: Option<Change>) {
        if let Some(change) = change {
            // An error only means that nobody listens now.
            let _ = self.changes.send(change);
        }
    }
}
