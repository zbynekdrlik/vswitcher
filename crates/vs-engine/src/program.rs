use std::sync::Arc;

use tokio::sync::mpsc::Receiver;
use tracing::warn;
use vs_api::{Command, ErrorCode, Failed, Outcome, Signal, SourceId, State};
use vs_core::OnAir;
use vs_desk::Desk;
use vs_gpu::{Error, Kept, Picture, Plan, Share, Size};
use vs_server::Request;

use crate::gallery::Moment;
use crate::mixing::Mixing;

/// The most requests served in one slot. The others wait for the next one.
const REQUESTS: usize = 64;

/// What a camera has for the slot that is made now.
#[derive(Clone, Debug)]
pub struct Shown {
    pub camera: SourceId,
    pub picture: Option<Kept>,
    pub signal: Signal,
}

/// Makes the program of one slot after another. It knows no clock: the same pictures and the same
/// commands always give the same program.
pub struct Program {
    desk: Desk,
    requests: Receiver<Request>,
    mixing: Mixing,
    size: Size,
    black: Vec<u8>,
    /// Counts the slots from the start. Unlike them it never goes back, also when the clock does.
    frame: u64,
    /// What the last program was made of.
    plan: Option<Plan>,
    /// The state as it was given out last. It is made again only when it changed.
    state: Option<Arc<State>>,
}

impl Program {
    pub fn new(desk: Desk, requests: Receiver<Request>, mixing: Mixing, size: Size) -> Self {
        let mut program = Self {
            desk,
            requests,
            mixing,
            size,
            black: black(size),
            frame: 0,
            plan: None,
            state: None,
        };
        program.tell_about_the_card();
        program
    }

    pub fn mixing(&self) -> &Mixing {
        &self.mixing
    }

    /// Makes the program of the next slot and hands it to `send`. `missed` slots before it had none.
    pub fn make(
        &mut self,
        missed: u64,
        shown: &[Shown],
        send: impl FnOnce(&Picture),
    ) -> Result<(), Error> {
        self.frame += 1 + missed;
        for _ in 0..REQUESTS {
            let Ok(request) = self.requests.try_recv() else {
                break;
            };
            self.serve(request);
        }
        self.desk.step(self.frame);
        for camera in shown {
            if let Err(e) = self.desk.set_signal(&camera.camera, camera.signal) {
                warn!("{e}");
            }
        }
        let OnAir { program, fade } = self.desk.switcher().on_air();
        let to = self.picture(program.as_ref(), shown)?;
        let plan = match fade {
            None => Plan::cut(to),
            Some(fade) => {
                let from = self.picture(fade.from.as_ref(), shown)?;
                Plan::fade(from, to, Share::of(fade.passed, fade.frames))
            }
        };
        self.plan = Some(plan.clone());
        self.mixing.make(self.frame, plan, send)?;
        self.tell_about_the_card();
        Ok(())
    }

    /// What the views of the last program are made of. `None` before the first one.
    /// The slot starts at `grid_ns`.
    pub fn moment(&mut self, grid_ns: i64, shown: Vec<Shown>) -> Option<Moment> {
        Some(Moment {
            frame: self.frame,
            grid_ns,
            state: self.state(),
            program: self.plan.clone()?,
            shown,
            has_card: self.mixing.has_card(),
        })
    }

    fn state(&mut self) -> Arc<State> {
        let switcher = self.desk.switcher();
        match &self.state {
            Some(state) if state.rev == switcher.rev() => Arc::clone(state),
            _ => Arc::clone(self.state.insert(Arc::new(switcher.state()))),
        }
    }

    fn serve(&mut self, request: Request) {
        let missing = match &request {
            Request::Command { command, .. } => missing(command),
            _ => None,
        };
        match (request, missing) {
            (Request::Command { reply, .. }, Some(what)) => {
                let text = format!("this vswitcher has no {what} yet");
                // An answer nobody waits for any more is no failure.
                let _ = reply.send(Outcome::Failed(Failed::new(ErrorCode::NotSupported, text)));
            }
            (request, _) => self.desk.serve(request, self.frame, |_| None),
        }
    }

    /// Whether the program goes nowhere, for the alerts.
    pub fn set_unheard(&mut self, unheard: bool) {
        self.desk.set_program_unheard(unheard);
    }

    fn tell_about_the_card(&mut self) {
        self.desk.set_card_failed(!self.mixing.has_card());
    }

    /// The picture of a camera, or black when there is none.
    fn picture(&self, camera: Option<&SourceId>, shown: &[Shown]) -> Result<Kept, Error> {
        let shown = shown.iter().find(|shown| Some(&shown.camera) == camera);
        match shown.and_then(|shown| shown.picture.clone()) {
            Some(picture) => Ok(picture),
            None => {
                let black = self.size.split(&self.black)?;
                self.mixing.shelf().keep(&black)
            }
        }
    }
}

/// What a command needs that the engine does not have yet (#5 and #6). Without this the state would show a
/// recording that nobody makes.
fn missing(command: &Command) -> Option<&'static str> {
    match command {
        Command::Cg(_) => Some("CG"),
        Command::Reload(_) => Some("web pages"),
        Command::Recording(_) => Some("recording"),
        _ => None,
    }
}

/// Black in the limited range that the cameras use.
fn black(size: Size) -> Vec<u8> {
    let mut bytes = vec![128; size.bytes()];
    bytes[..size.bytes() / 2].fill(16);
    bytes
}
