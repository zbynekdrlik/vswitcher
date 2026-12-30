//! A camera's picture made larger on the card, before anybody has it.

use std::sync::Arc;
use std::time::Duration;

use ash::vk;
use card_compute::{DOWNLOADING, DRAWING, DRAWN, Kit, Pass, READING, UPLOADED};

use crate::card::{Work, groups};
use crate::kept::Home;
use crate::{Decoded, Error, Inputs, Kept, Size};

const GROW: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/grow.spv"));

/// The settings of the shader: the size of the picture, and how large it is made.
const SETTINGS: usize = size_of::<[u32; 3]>();

/// What one camera needs on the card for it. It belongs to the thread of the camera.
pub(crate) struct Grower {
    home: Arc<Home>,
    kit: Kit,
    size: Size,
    commands: vk::CommandBuffer,
    came: vk::Buffer,
    grown: vk::Buffer,
    pass: Pass,
    submission: u64,
    /// The picture for which the camera did not wait any longer. The card may still write there.
    late: Option<Kept>,
}

impl Grower {
    pub(crate) fn new(home: &Arc<Home>, size: Size) -> Result<Self, Error> {
        use vk::BufferUsageFlags as Usage;
        // The shader makes four pixels at once, also of the colours, which have half of the columns.
        if !size.width.is_multiple_of(8) {
            return Err(Error::UnusableSize(size));
        }
        let mut kit = home.card.kit();
        let mut buffer = |usage| kit.card_buffer(size.bytes(), Usage::STORAGE_BUFFER | usage);
        let (came, grown) = (buffer(Usage::TRANSFER_DST)?, buffer(Usage::TRANSFER_SRC)?);
        let commands = kit.command_buffers(1)?[0];
        // SAFETY: naga checked the shader when it was built, and it has these bindings and settings. The buffers
        // are of this card, for shaders and not too long, because `Card::check` allowed the size.
        let pass = unsafe { Pass::new(&mut kit, GROW, SETTINGS as u32, &[[came, grown]])? };
        Ok(Self {
            home: Arc::clone(home),
            kit,
            size,
            commands,
            came,
            grown,
            pass,
            submission: 0,
            late: None,
        })
    }

    /// Keeps a picture so many percent large. `None` when the card does not do it within `patience`, or is not
    /// done with an earlier one.
    pub(crate) fn keep(
        &mut self,
        inputs: &Inputs,
        picture: Decoded,
        percent: u32,
        patience: Duration,
    ) -> Result<Option<Kept>, Error> {
        if !self.is_free() {
            return Ok(None);
        }
        // Nobody else has it before the card is done with it.
        let kept = inputs.keep(picture)?;
        let done = self.start(&kept, percent).and_then(|submission| {
            self.submission = submission;
            let card = &self.home.card;
            card.wait_for(Work::Cameras, submission, patience)
        });
        if let Err(e) = done {
            tracing::warn!("the processor makes the picture of a camera larger: {e}");
            self.late = Some(kept);
            return Ok(None);
        }
        Ok(Some(kept))
    }

    /// Whether the card is done with all that it was given.
    fn is_free(&mut self) -> bool {
        let done = self.home.card.is_done(Work::Cameras, self.submission);
        if !matches!(done, Ok(true)) {
            return false;
        }
        self.late = None;
        true
    }

    /// Hands a picture to the card, which was done with the one before. It writes the larger one into the
    /// same place.
    fn start(&self, kept: &Kept, percent: u32) -> Result<u64, Error> {
        let card = &self.home.card;
        let place = kept.offset_on(&self.home)?;
        let settings = [self.size.width, self.size.height, percent].map(u32::to_ne_bytes);
        let settings = settings.as_flattened();
        let groups = [groups(self.size), 1];
        let whole = vk::BufferCopy::default().size(self.size.bytes() as u64);
        let (device, commands) = (card.device(), self.commands);
        // SAFETY: the card is done with the commands and the buffers, and all handles are of it. The copies
        // stay inside the buffers, because a place has the bytes of a picture. Nobody else has the picture,
        // and `keep` holds it until the card is done.
        unsafe {
            let job = card.begin(commands, None)?;
            let to_card = [whole.src_offset(place)];
            device.cmd_copy_buffer(commands, self.home.buffer, self.came, &to_card);
            job.barrier(UPLOADED, DRAWING);
            self.pass.record(&job, 0, settings, groups);
            job.barrier(DRAWN, DOWNLOADING);
            let back = [whole.dst_offset(place)];
            device.cmd_copy_buffer(commands, self.grown, self.home.buffer, &back);
            job.barrier(UPLOADED, READING);
            card.submit(Work::Cameras, job, &[], &[])
        }
    }
}

impl Drop for Grower {
    fn drop(&mut self) {
        // The next picture of the camera does not wait for a card that hangs.
        if !self.is_free() {
            let things = (self.kit.take(), self.late.take(), Arc::clone(&self.home));
            self.home.card.in_use(Work::Cameras, things).leave();
        }
    }
}

/// What happens when the card does not get on with its work, and what is left on it.
#[cfg(test)]
mod tests {
    use std::sync::Weak;
    use std::thread;
    use std::time::Instant;

    use super::*;
    use crate::card::LAST_WORK;
    use crate::enlarge::REST;
    use crate::gate::Gate;
    use crate::{Choice, Enlarger, Setup};

    const SIZE: Size = Size {
        width: 64,
        height: 36,
    };
    const SHORT: Duration = Duration::from_millis(30);
    const PATIENCE: Duration = Duration::from_secs(20);

    fn opened(pictures: usize) -> Inputs {
        opened_for(SIZE, pictures)
    }

    fn opened_for(size: Size, pictures: usize) -> Inputs {
        let setup = Setup {
            choice: Choice::Software,
            size,
            pictures,
            layers: 0,
            slots: 1,
        };
        crate::open(&setup).expect("Vulkan on the processor").0
    }

    fn home(inputs: &Inputs) -> &Arc<Home> {
        inputs.home().unwrap()
    }

    /// How often the card was asked.
    fn asked(inputs: &Inputs) -> u64 {
        home(inputs).card.submitted(Work::Cameras)
    }

    /// A picture that is dark on its left and light on its right, a little larger.
    fn keep(inputs: &Inputs, enlarger: &mut Enlarger) -> Result<Kept, Error> {
        let bytes: Vec<u8> = (0..SIZE.bytes()).map(|i| (i % 32 * 6) as u8).collect();
        inputs.keep_enlarged(&SIZE.split(&bytes).unwrap(), 110, enlarger)
    }

    fn bytes(kept: &Kept) -> Vec<u8> {
        let picture = kept.picture();
        [picture.y, picture.u, picture.v].concat()
    }

    fn until(what: &str, mut is_so: impl FnMut() -> bool) {
        let started = Instant::now();
        while !is_so() {
            assert!(started.elapsed() < PATIENCE, "{what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_card_makes_the_same_picture_as_the_processor() {
        let mut enlarger = Enlarger::new(PATIENCE);
        // The colours of the last two have rows that a shader cannot write, so the processor makes them.
        let sizes = [(8, 2), (16, 6), (104, 80), (10, 6), (12, 2)];
        for (width, height) in sizes {
            let size = Size { width, height };
            // Every pixel is another than its neighbours, and nothing repeats.
            let noise = (0..size.bytes() as u64).map(|i| (i * i * 7919 % 65_521 % 251) as u8);
            let noise: Vec<u8> = noise.collect();
            let picture = size.split(&noise).unwrap();
            let inputs = opened_for(size, 1);
            let without = Inputs::without_card(size, 1).unwrap();
            let percents = [101, 105, 110, 133, 200, 350];
            for percent in percents {
                let mut made = |inputs: &Inputs| {
                    bytes(
                        &inputs
                            .keep_enlarged(&picture, percent, &mut enlarger)
                            .unwrap(),
                    )
                };
                let (of_card, of_processor) = (made(&inputs), made(&without));
                assert_ne!(of_processor, noise);
                assert_near(&of_card, &of_processor);
            }
            let by_card = width % 8 == 0;
            assert_eq!(
                asked(&inputs),
                if by_card { percents.len() as u64 } else { 0 }
            );
        }
    }

    /// The processor has its shares in whole numbers, and the card in broken ones.
    fn assert_near(one: &[u8], other: &[u8]) {
        assert_eq!(one.len(), other.len());
        let apart = one.iter().zip(other).map(|(a, b)| a.abs_diff(*b));
        assert!(apart.max().unwrap() <= 2, "{one:?} {other:?}");
    }

    #[test]
    fn the_processor_does_it_while_the_card_does_not_get_on() {
        let inputs = opened(3);
        let mut enlarger = Enlarger::new(PATIENCE);
        // With a shader that was used before the card is quick.
        let of_card = bytes(&keep(&inputs, &mut enlarger).unwrap());
        assert_eq!(asked(&inputs), 1);

        let gate = Gate::close(home(&inputs), Work::Cameras);
        enlarger.patience = SHORT;
        let started = Instant::now();
        let first = keep(&inputs, &mut enlarger).unwrap();
        assert!(started.elapsed() >= SHORT);
        let of_processor = bytes(&first);
        assert_near(&of_card, &of_processor);
        // The gate counts as one.
        assert_eq!(asked(&inputs), 3);

        // The next one does not wait, and the place that the card may still write to is not free.
        enlarger.patience = PATIENCE;
        let started = Instant::now();
        let second = keep(&inputs, &mut enlarger).unwrap();
        assert!(started.elapsed() < PATIENCE);
        assert_eq!((bytes(&second), asked(&inputs)), (of_processor, 3));
        assert!(matches!(keep(&inputs, &mut enlarger), Err(Error::Full)));

        drop((gate, first));
        let done = || home(&inputs).card.finished(Work::Cameras, Duration::ZERO);
        until("the card is never done", done);
        // The card is left alone for a while, and then it is asked again, and the late place is free.
        let resting = Instant::now();
        drop(keep(&inputs, &mut enlarger).unwrap());
        assert_eq!(asked(&inputs), 3);
        until("the card is never asked again", || {
            drop(keep(&inputs, &mut enlarger).unwrap());
            asked(&inputs) > 3
        });
        assert!(resting.elapsed() > REST / 2);
        let all = [(); 2].map(|()| keep(&inputs, &mut enlarger).unwrap());
        assert_eq!((bytes(&all[0]), asked(&inputs)), (of_card, 6));
    }

    #[test]
    fn a_card_that_hangs_keeps_the_place_it_writes_to() {
        let inputs = opened(2);
        let mut enlarger = Enlarger::new(SHORT);
        let gate = Gate::close(home(&inputs), Work::Cameras);
        let kept = keep(&inputs, &mut enlarger).unwrap();
        // The camera goes on at once.
        let started = Instant::now();
        drop(enlarger);
        assert!(started.elapsed() < LAST_WORK / 2);
        // As it came, because the card would keep the place of another larger one, too.
        let grey = vec![9; SIZE.bytes()];
        let as_it_came = || inputs.keep(&SIZE.split(&grey).unwrap());
        assert!(matches!(as_it_came(), Err(Error::Full)));

        drop(gate);
        until("the place is lost for ever", || as_it_came().is_ok());
        drop(kept);
    }

    #[test]
    fn nothing_stays_on_a_card_that_is_not_used_any_more() {
        let open = |enlarger: &mut Enlarger| {
            let inputs = opened(1);
            drop(keep(&inputs, enlarger).unwrap());
            assert_eq!(asked(&inputs), 1);
            let of = Arc::downgrade(home(&inputs));
            (inputs, of)
        };
        let is_closed = |of: &Weak<Home>| of.strong_count() == 0;

        let mut enlarger = Enlarger::new(PATIENCE);
        let (inputs, first) = open(&mut enlarger);
        drop(inputs);
        assert!(!is_closed(&first), "the camera may still go on with it");
        let (inputs, second) = open(&mut enlarger);
        assert!(is_closed(&first), "it uses the next card");
        drop(inputs);
        let without = Inputs::without_card(SIZE, 1).unwrap();
        drop(keep(&without, &mut enlarger).unwrap());
        assert!(is_closed(&second), "there is no card any more");
    }

    /// The driver takes longer for a new shader than a picture has to spare.
    #[test]
    fn a_camera_has_on_the_card_what_it_needs_before_it_is_made_larger() {
        let inputs = opened(1);
        let mut enlarger = Enlarger::new(PATIENCE);
        let grey = vec![9; SIZE.bytes()];
        let as_it_came = |inputs: &Inputs, enlarger: &mut Enlarger| {
            let picture = SIZE.split(&grey).unwrap();
            let kept = inputs.keep_enlarged(&picture, 100, enlarger).unwrap();
            assert_eq!(bytes(&kept), grey);
        };
        as_it_came(&inputs, &mut enlarger);
        assert_eq!(asked(&inputs), 0, "there is no work for the card yet");
        let of = Arc::downgrade(home(&inputs));
        drop(inputs);
        assert_eq!(of.strong_count(), 1, "it is not ready for the next picture");
        let without = Inputs::without_card(SIZE, 1).unwrap();
        as_it_came(&without, &mut enlarger);
        assert_eq!(of.strong_count(), 0, "there is no card any more");
    }
}
