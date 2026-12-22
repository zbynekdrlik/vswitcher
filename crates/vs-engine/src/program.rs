use tokio::sync::mpsc::Receiver;
use tracing::{info, warn};
use vs_api::{Signal, SourceId};
use vs_core::{Effect, OnAir};
use vs_desk::Desk;
use vs_gpu::{Error, Kept, Picture, Plan, Share, Size};
use vs_server::Request;

use crate::mixing::Mixing;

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
        while let Ok(request) = self.requests.try_recv() {
            self.desk.serve(request, self.frame, act);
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
        self.mixing.make(self.frame, plan, send)?;
        self.tell_about_the_card();
        Ok(())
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

/// Black in the limited range that the cameras use.
fn black(size: Size) -> Vec<u8> {
    let mut bytes = vec![128; size.bytes()];
    bytes[..size.bytes() / 2].fill(16);
    bytes
}

/// The recorder and the pages come later (#6 and #5).
fn act(effect: Effect) -> Option<(SourceId, Signal)> {
    info!("nobody does this yet: {effect:?}");
    None
}
