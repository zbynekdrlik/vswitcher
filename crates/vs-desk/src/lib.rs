//! The owner of the mixing logic. The simulator and the engine both have one: it does what the server
//! asks for, tells everybody what changed, and stores the settings.
//!
//! It never waits but at its end, so it can live in the thread that makes the program.

mod saves;
mod sources;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use tokio::sync::broadcast;
use tracing::{error, info, warn};
use vs_api::{
    Change, Done, Failed, Health, Outcome, Performance, Reception, Signal, SourceId, State,
};
use vs_core::{Applied, CommandError, Effect, LutFiles, Setup, StoreError, Stored, Switcher};
use vs_link::{Kept, Request, Watch};

use saves::Saves;

pub use sources::strih;

pub struct Desk {
    switcher: Switcher,
    changes: broadcast::Sender<Change>,
    /// None when the settings are not kept.
    saves: Option<Saves>,
    cameras: Vec<Reception>,
    performance: Arc<Performance>,
    /// The time of the picture that is made now, in ms since 1970.
    now_ms: Option<u64>,
    /// The one from which on the state is as it is.
    since_ms: Option<u64>,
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
            performance: Arc::default(),
            now_ms: None,
            since_ms: None,
        };
        if let Some(path) = store {
            let mut luts = LutFiles::beside(&path);
            let is_unread = desk.restore(&path, &mut luts);
            desk.saves = Some(Saves::start(path, luts, is_unread)?);
        }
        Ok(desk)
    }

    /// Says whether there is something that could not be read or used.
    fn restore(&mut self, path: &Path, luts: &mut LutFiles) -> bool {
        match Stored::load(path) {
            Ok(None) => info!("no stored settings yet"),
            Ok(Some(mut stored)) => {
                let (tables, unread) = luts.read(&stored.luts);
                for e in &unread {
                    warn!("the colours of a LUT: {e}");
                }
                stored.lut_tables = Arc::new(tables);
                let left_out = self.switcher.restore(stored);
                luts.leave_others(self.switcher.lut_tables());
                for e in &left_out {
                    warn!("left out of the stored settings: {e}");
                }
                return self.switcher.stored().would_lose(path);
            }
            Err(e) => {
                error!("starts with the default settings: {e}");
                self.switcher.settings_lost();
                return matches!(e, StoreError::Io { .. });
            }
        }
        false
    }

    pub fn switcher(&self) -> &Switcher {
        &self.switcher
    }

    /// The state with the time from which on it holds.
    pub fn state(&self) -> State {
        State {
            at_ms: self.since_ms,
            ..self.switcher.state()
        }
    }

    /// Says which picture of the program is made now, by its time in ns since 1970. What changes from here on holds
    /// from this one on.
    pub fn set_time(&mut self, grid_ns: i64) {
        self.now_ms = u64::try_from(grid_ns / 1_000_000).ok();
        // Before the first picture there is nothing that it could hold for.
        self.since_ms = self.since_ms.or(self.now_ms);
    }

    /// Moves to a frame of the program.
    pub fn step(&mut self, frame: u64) {
        let change = self.switcher.step(frame);
        self.tell(change);
        if let Some(saves) = &mut self.saves {
            let change = self.switcher.set_not_stored(saves.do_not_get_there());
            self.tell(change);
        }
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

    /// Whether vswitcher keeps up. This too hears only whoever asks for it.
    pub fn set_performance(&mut self, performance: Performance) {
        self.performance = Arc::new(performance);
    }

    pub fn performance(&self) -> &Arc<Performance> {
        &self.performance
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
                self.finish(applied, |outcome| reply.send(outcome).is_ok(), act);
            }
            Request::SetView {
                view,
                layout,
                reply,
            } => {
                let applied = self.switcher.set_view(view, layout);
                self.finish(applied, |outcome| reply.send(outcome).is_ok(), act);
            }
            Request::SetLut {
                lut,
                table,
                new,
                reply,
            } => {
                let applied = self.switcher.set_lut(lut, table, new);
                self.finish(applied, |outcome| reply.send(outcome).is_ok(), act);
            }
            Request::Settings { reply } => {
                let _ = reply.send(self.switcher.settings());
            }
            Request::Replace {
                read,
                commands,
                reply,
            } => {
                self.step(frame);
                let now = Kept {
                    settings: self.switcher.settings(),
                    scenes: self.switcher.state().scenes,
                };
                if *read != now {
                    let _ = reply.send(None);
                    return;
                }
                let applied = self.switcher.apply_all(commands, frame);
                self.finish(applied, |outcome| reply.send(Some(outcome)).is_ok(), act);
            }
            Request::Cameras { reply } => {
                let _ = reply.send(self.cameras.clone());
            }
            Request::Performance { reply } => {
                let _ = reply.send(Performance::clone(&self.performance));
            }
            Request::Sound { reply } => {
                self.step(frame);
                let _ = reply.send(self.switcher.heard());
            }
            Request::Watch { reply } => {
                let _ = reply.send(Watch {
                    state: self.state(),
                    changes: self.changes.subscribe(),
                });
            }
            Request::Level { level, reply } => {
                self.switcher.set_level(level);
                let _ = reply.send(Outcome::Done(Done {
                    ok: true,
                    rev: self.switcher.rev(),
                    warning: None,
                }));
            }
        }
    }

    fn finish(
        &mut self,
        applied: Result<Applied, CommandError>,
        reply: impl FnOnce(Outcome) -> bool,
        mut act: impl FnMut(Effect) -> Option<(SourceId, Signal)>,
    ) {
        let applied = match applied {
            Ok(applied) => applied,
            Err(e) => {
                reply(Outcome::Failed(Failed::from(e)));
                return;
            }
        };
        let warning = applied.done.warning;
        self.tell(applied.change);
        for effect in applied.effects {
            if effect == Effect::Store {
                if let Some(saves) = &mut self.saves {
                    saves.save(self.switcher.stored());
                }
            } else if let Some((source, signal)) = act(effect)
                && let Err(e) = self.set_signal(&source, signal)
            {
                error!("{e}");
            }
        }
        // The one who waits hears the number of the state that has everything in it.
        let done = Done {
            ok: true,
            rev: self.switcher.rev(),
            warning,
        };
        reply(Outcome::Done(done));
    }

    fn tell(&mut self, change: Option<Change>) {
        if let Some(mut change) = change {
            change.at_ms = self.now_ms;
            self.since_ms = self.now_ms;
            // An error only means that nobody listens now.
            let _ = self.changes.send(change);
        }
    }
}
