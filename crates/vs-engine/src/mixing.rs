use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use tracing::{error, info, warn};
use vs_gpu::{Error, Inputs, Kept, Picture, Plan, Renderer, Setup, cpu};

/// So many slots in a row that the card does not make in time, and it is given up.
const MISSES: u32 = 3;
/// Where the cameras put their pictures now. It changes when the card is opened again.
#[derive(Clone)]
pub struct Shelf(Arc<Mutex<Inputs>>);

impl Shelf {
    pub fn keep(&self, picture: &Picture) -> Result<Kept, Error> {
        let inputs = self.inputs().clone();
        inputs.keep(picture)
    }

    fn inputs(&self) -> MutexGuard<'_, Inputs> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Makes the program picture of every slot: on the graphics card, and when that fails, on the
/// processor, from the same pictures and to the same bytes. The card is then opened again meanwhile.
pub struct Mixing {
    setup: Setup,
    /// How long a slot waits for the card.
    patience: Duration,
    /// The time between two attempts to open the card.
    again: Duration,
    shelf: Shelf,
    renderer: Option<Renderer>,
    /// Opens the card again.
    opening: Option<Receiver<(Inputs, Renderer)>>,
    /// Slots in a row that the card did not make.
    misses: u32,
    /// For the program made by the processor.
    own: Vec<u8>,
    by_processor: u64,
}

impl Mixing {
    /// Opens the card. Without one the processor starts, and the card is tried again and again.
    /// `patience` is how long a slot waits for the card, `again` the time between two attempts.
    pub fn start(setup: Setup, patience: Duration, again: Duration) -> Result<Self, Error> {
        let (inputs, renderer) = match vs_gpu::open(&setup) {
            Ok((inputs, renderer)) => (inputs, Some(renderer)),
            Err(e) => {
                error!("the processor makes the program: {e}");
                (Inputs::without_card(setup.size, setup.pictures)?, None)
            }
        };
        let mut mixing = Self {
            patience,
            again,
            shelf: Shelf(Arc::new(Mutex::new(inputs))),
            opening: None,
            misses: 0,
            own: vec![0; setup.size.bytes()],
            by_processor: 0,
            renderer,
            setup,
        };
        if mixing.renderer.is_none() {
            mixing.open_again();
        }
        Ok(mixing)
    }

    pub fn shelf(&self) -> Shelf {
        self.shelf.clone()
    }

    pub fn has_card(&self) -> bool {
        self.renderer.is_some()
    }

    /// Programs made by the processor since the start.
    pub fn by_processor(&self) -> u64 {
        self.by_processor
    }

    /// Makes the program of a slot and hands it to `send`.
    pub fn make(
        &mut self,
        slot: u64,
        plan: Plan,
        send: impl FnOnce(&Picture),
    ) -> Result<(), Error> {
        self.look_for_the_card();
        if let Some(renderer) = &mut self.renderer {
            let made = renderer
                .render(slot, plan.clone())
                .and_then(|()| renderer.finish(slot, self.patience));
            match made {
                Ok(program) => {
                    self.misses = 0;
                    send(&program.picture);
                    return Ok(());
                }
                // A picture from before the card was opened again. It has nothing to do with the card.
                Err(Error::OtherCard) => {}
                Err(e @ (Error::TimedOut { .. } | Error::Busy { .. })) => {
                    warn!("slot {slot} is made by the processor: {e}");
                    self.misses += 1;
                    if self.misses == MISSES {
                        self.give_up();
                    }
                }
                Err(e) => {
                    error!("slot {slot} is made by the processor: {e}");
                    self.give_up();
                }
            }
        }
        self.by_processor += 1;
        cpu::mix(&plan, &mut self.setup.size.split_mut(&mut self.own)?)?;
        send(&self.setup.size.split(&self.own)?);
        Ok(())
    }

    fn give_up(&mut self) {
        error!("the graphics card is given up until it is opened again");
        self.misses = 0;
        // Letting go of a card that hangs takes a second, and the program must go on.
        let renderer = self.renderer.take();
        thread::spawn(move || drop(renderer));
        self.open_again();
    }

    fn open_again(&mut self) {
        let (opened, opening) = channel();
        let (setup, again) = (self.setup.clone(), self.again);
        thread::spawn(move || {
            loop {
                thread::sleep(again);
                match vs_gpu::open(&setup) {
                    // Nobody waits for the card after a stop.
                    Ok(card) => return drop(opened.send(card)),
                    Err(e) => warn!("the graphics card cannot be opened: {e}"),
                }
            }
        });
        self.opening = Some(opening);
    }

    fn look_for_the_card(&mut self) {
        let Some(opening) = &self.opening else {
            return;
        };
        match opening.try_recv() {
            Ok((inputs, renderer)) => {
                info!("the graphics card {} is back", renderer.card());
                let old = std::mem::replace(&mut *self.shelf.inputs(), inputs);
                self.renderer = Some(renderer);
                self.opening = None;
                // The last one who has a picture of the old card closes it, which takes a while. By then
                // it is no longer the thread of the program.
                let again = self.again;
                thread::spawn(move || {
                    thread::sleep(again);
                    drop(old);
                });
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                error!("the thread that opens the graphics card ended, it is started again");
                self.open_again();
            }
        }
    }
}
