//! Pictures for those who need every one of them in the colours of the cameras, such as a recorder.

use std::sync::Arc;
use std::time::Duration;

use ash::vk;
use card_compute::{DOWNLOADING, DRAWING, DRAWN, Job, Kit, Pass};

use crate::card::{LAST_WORK, Work, groups_for};
use crate::kept::Home;
use crate::layer::finished;
use crate::mix::Mixer;
use crate::offer::Plane;
use crate::{Error, Inputs, Offer, Plan, Size};

const WEAVE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/weave.spv"));

/// Makes the pictures of plans once more, each into the next place of an [`Offer`] in the colours of the
/// cameras. It belongs to one thread, and the program and the views do not wait for it.
pub struct Takes {
    home: Arc<Home>,
    kit: Kit,
    size: Size,
    /// The bytes of the colours of a picture, and as many are its brightness.
    half: usize,
    places: Vec<Place>,
    /// The place whose turn it is.
    next: usize,
    mixer: Mixer,
    weave: Pass,
}

/// What one picture needs on the card.
struct Place {
    /// The card may read its pictures until it is done.
    plan: Option<Plan>,
    submission: u64,
    commands: vk::CommandBuffer,
    /// The colours of the picture.
    woven: vk::Buffer,
}

impl Inputs {
    /// Prepares takes of the pictures that are kept here. So many can be on the card at once, and they hold the
    /// pictures of their plans.
    pub fn takes(&self, places: usize) -> Result<Takes, Error> {
        let home = self.home().ok_or(Error::WithoutCard)?;
        if places == 0 {
            return Err(Error::NothingToOpen);
        }
        // What was let go before the card was done with it still has its memory.
        if !home.card.finished(Work::Takes, Duration::ZERO) {
            return Err(Error::Hanging);
        }
        let size = self.size();
        // The shader writes the colours of two pairs of pixels at once.
        let half = size.bytes() / 2;
        if !half.is_multiple_of(4) {
            return Err(Error::UnusableSize(size));
        }
        let mut kit = home.card.kit();
        let mixer = Mixer::new(&mut kit, home, size, places)?;
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC;
        let places = kit
            .command_buffers(places)?
            .into_iter()
            .map(|commands| {
                Ok(Place {
                    plan: None,
                    submission: 0,
                    commands,
                    woven: kit.card_buffer(half, usage)?,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let buffers = places.iter().enumerate();
        let buffers: Vec<_> = buffers
            .map(|(room, place)| [mixer.mixed(room), place.woven])
            .collect();
        let settings = size_of::<[u32; 2]>() as u32;
        // SAFETY: naga checked the shader when it was built, and it has these bindings and settings. The buffers
        // are of this card, for shaders and not too long, because `Card::check` allowed the size.
        let weave = unsafe { Pass::new(&mut kit, WEAVE, settings, &buffers)? };
        Ok(Takes {
            home: Arc::clone(home),
            kit,
            size,
            half,
            places,
            next: 0,
            mixer,
            weave,
        })
    }
}

impl Takes {
    /// Whether they were prepared on the card of these pictures.
    pub fn are_of(&self, inputs: &Inputs) -> bool {
        inputs
            .home()
            .is_some_and(|home| Arc::ptr_eq(home, &self.home))
    }

    /// Makes the picture of a plan for the slot that starts at `grid_ns` and shows it to those who take the
    /// offer. The card does it later. When it still works on too many others, this waits, at most for
    /// `patience`.
    pub fn make(
        &mut self,
        plan: Plan,
        offer: &mut Offer,
        grid_ns: i64,
        patience: Duration,
    ) -> Result<(), Error> {
        if !offer.is_on(&self.home) {
            return Err(Error::OtherCard);
        }
        if !offer.is_of_cameras() || offer.size() != self.size {
            return Err(Error::WrongPixels(self.size));
        }
        let turn = offer.turn(grid_ns);
        let signal = turn.signal();
        self.draw(plan, patience, &[signal], |job, planes| {
            // SAFETY: `draw` calls this while it records, with all bytes of a picture of this size, and made
            // sure that a copy sees them.
            unsafe { turn.record(job, planes) };
        })?;
        turn.show()
    }

    /// Hands a picture to the card. `give` records where it goes from the buffers with its planes.
    fn draw(
        &mut self,
        plan: Plan,
        patience: Duration,
        signals: &[vk::SemaphoreSubmitInfo],
        give: impl FnOnce(&Job, &[Plane; 2]),
    ) -> Result<(), Error> {
        let room = self.next;
        let place = &mut self.places[room];
        let card = &self.home.card;
        card.wait_for(Work::Takes, place.submission, patience)?;
        // The pictures of the last plan are not needed any more, also when this one fails.
        place.plan = None;
        let recipe = self.mixer.recipe(&self.home, &plan)?;
        let start = self.half as u32;
        let settings = [start, start / 2].map(u32::to_ne_bytes);
        let groups = [groups_for(self.half), 1];
        let planes = [(self.mixer.mixed(room), 0), (place.woven, 0)];
        // SAFETY: the card is done with this place, so its commands and buffers are free. All handles are of
        // this card, and `recipe` checked the pictures. The place holds them until the submission is done. The
        // values to signal are higher than all before: `turn` answers for them.
        place.submission = unsafe {
            let job = card.begin(place.commands, None)?;
            self.mixer.upload(&job, &self.home, room, &recipe);
            self.mixer.mix(&job, room, &recipe);
            job.barrier(DRAWN, DRAWING);
            let settings = settings.as_flattened();
            self.weave.record(&job, room, settings, groups);
            job.barrier(DRAWN, DOWNLOADING);
            give(&job, &planes);
            let layers = finished(card, recipe.layers);
            card.submit(Work::Takes, job, &[layers], signals)?
        };
        place.plan = Some(plan);
        self.next = (room + 1) % self.places.len();
        Ok(())
    }
}

impl Drop for Takes {
    fn drop(&mut self) {
        let plans = self.places.iter_mut().filter_map(|p| p.plan.take());
        let plans: Vec<Plan> = plans.collect();
        let things = (self.kit.take(), plans, Arc::clone(&self.home));
        self.home.card.in_use(Work::Takes, things).let_go(LAST_WORK);
    }
}

/// Another program can take a picture only from a real card (`tests/card` of `vs-engine`). Here is what it would
/// get, on the Vulkan of the processor.
#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::Instant;

    use card_compute::{Mapped, READING, UPLOADED};

    use super::*;
    use crate::gate::Gate;
    use crate::{Choice, Code, Form, Kept, Layer, Renderer, Setup, Share, Side};

    const SIZE: Size = Size {
        width: 34,
        height: 18,
    };
    const SHORT: Duration = Duration::from_millis(30);
    const PATIENCE: Duration = Duration::from_secs(20);

    fn opened(size: Size, pictures: usize) -> (Inputs, Renderer) {
        let setup = Setup {
            choice: Choice::Software,
            size,
            pictures,
            layers: 1,
            slots: 1,
        };
        crate::open(&setup).expect("Vulkan on the processor")
    }

    /// A picture whose bytes differ, and other ones for every number.
    fn camera(inputs: &Inputs, number: usize) -> Kept {
        let size = inputs.size();
        let bytes: Vec<u8> = (0..size.bytes())
            .map(|i| (16 + (i * 7 + i / 251 + number * 50) % 220) as u8)
            .collect();
        inputs.keep(&size.split(&bytes).unwrap()).unwrap()
    }

    fn layer(inputs: &Inputs) -> Layer {
        let Size { width, height } = inputs.size();
        let pixels = [40, 90, 10, 120].repeat((width * height) as usize);
        let mut layers = inputs.layers(PATIENCE).unwrap();
        let stride = width as usize * 4;
        layers
            .make(inputs.size(), Form::Rgba, stride, &pixels)
            .unwrap()
    }

    /// Where the pictures go in place of an offer. It must go after the takes.
    struct Landing {
        _kit: Kit,
        planes: [(vk::Buffer, Mapped); 2],
    }

    impl Landing {
        fn new(inputs: &Inputs) -> Self {
            let mut kit = inputs.home().unwrap().card.kit();
            let bytes = inputs.size().bytes() / 2;
            let mut plane = || {
                kit.system_buffer(bytes, vk::BufferUsageFlags::TRANSFER_DST)
                    .unwrap()
            };
            let planes = [plane(), plane()];
            Self { _kit: kit, planes }
        }

        fn take(&self, takes: &mut Takes, plan: Plan, patience: Duration) -> Result<(), Error> {
            takes.draw(plan, patience, &[], |job, planes| {
                // The take before went to the same place, and it may still be on its way.
                // SAFETY: the commands are being recorded.
                unsafe { job.barrier(UPLOADED, UPLOADED) };
                for ((from, start), (to, mapped)) in planes.iter().zip(&self.planes) {
                    let whole = vk::BufferCopy::default()
                        .src_offset(*start)
                        .size(mapped.len() as u64);
                    // SAFETY: the commands are being recorded, and both buffers have the whole plane.
                    unsafe {
                        let device = job.card().device();
                        device.cmd_copy_buffer(job.commands(), *from, *to, &[whole]);
                    }
                }
                // SAFETY: as above.
                unsafe { job.barrier(UPLOADED, READING) };
            })
        }

        /// What came last, as brightness and as colours. The card must be done.
        fn bytes(&self, takes: &Takes) -> [Vec<u8>; 2] {
            assert!(takes.home.card.finished(Work::Takes, PATIENCE));
            // SAFETY: the card is done with everything it got.
            [0, 1].map(|n| unsafe { self.planes[n].1.bytes() }.to_vec())
        }
    }

    /// The program of the same plan.
    fn program(renderer: &mut Renderer, plan: &Plan) -> [Vec<u8>; 2] {
        renderer.render(0, plan.clone()).unwrap();
        let picture = renderer.finish(0, PATIENCE).unwrap().picture;
        let pairs = picture.u.iter().zip(picture.v);
        let colours = pairs.flat_map(|(u, v)| [*u, *v]).collect();
        [picture.y.to_vec(), colours]
    }

    #[test]
    fn a_take_is_the_program_with_its_colours_in_pairs() {
        for size in [SIZE, Size::FULL_HD] {
            let (inputs, mut renderer) = opened(size, 2);
            let landing = Landing::new(&inputs);
            let mut takes = inputs.takes(2).unwrap();
            let [a, b] = [1, 2].map(|number| camera(&inputs, number));
            let cg = Side {
                picture: b.clone(),
                over: vec![(layer(&inputs), Share::of(3, 4))],
            };
            let square = Size {
                width: 8,
                height: 8,
            };
            let code = Code::new(4, 6, square, (100..164).collect()).unwrap();
            let with_code = Plan {
                code: Some(Arc::new(code)),
                ..Plan::cut(a.clone())
            };
            // More than there are places.
            for plan in [
                Plan::cut(a.clone()),
                with_code,
                Plan::fade(a, cg.clone(), Share::of(1, 3)),
                Plan::cut(cg),
                Plan::cut(b),
            ] {
                let expected = program(&mut renderer, &plan);
                landing.take(&mut takes, plan, PATIENCE).unwrap();
                assert!(landing.bytes(&takes) == expected, "{size}");
            }
        }
    }

    #[test]
    fn it_waits_for_a_free_place_and_leaves_nothing_out() {
        let (inputs, mut renderer) = opened(SIZE, 5);
        let landing = Landing::new(&inputs);
        let mut takes = inputs.takes(2).unwrap();
        let gate = Gate::close(inputs.home().unwrap(), Work::Takes);
        for number in [1, 2] {
            let plan = Plan::cut(camera(&inputs, number));
            landing.take(&mut takes, plan, PATIENCE).unwrap();
        }
        let third = Plan::cut(camera(&inputs, 3));
        let started = Instant::now();
        let late = landing.take(&mut takes, third.clone(), SHORT);
        assert!(matches!(late, Err(Error::Late)));
        assert!(started.elapsed() >= SHORT);
        // The card still reads the first two, and the third is here.
        let _more = [camera(&inputs, 4), camera(&inputs, 5)];
        let size = inputs.size();
        let bytes = vec![0; size.bytes()];
        let another = || inputs.keep(&size.split(&bytes).unwrap());
        assert!(matches!(another(), Err(Error::Full)));

        let opening = thread::spawn(move || {
            thread::sleep(SHORT);
            drop(gate);
        });
        landing.take(&mut takes, third.clone(), PATIENCE).unwrap();
        opening.join().unwrap();
        assert!(landing.bytes(&takes) == program(&mut renderer, &third));
        // It has the place of the first one, which is free again.
        assert!(another().is_ok());
    }

    #[test]
    fn nobody_begins_again_while_the_card_hangs() {
        let (inputs, _renderer) = opened(SIZE, 2);
        let landing = Landing::new(&inputs);
        let mut takes = inputs.takes(1).unwrap();
        let gate = Gate::close(inputs.home().unwrap(), Work::Takes);
        let plan = Plan::cut(camera(&inputs, 1));
        landing.take(&mut takes, plan, PATIENCE).unwrap();
        drop(takes);
        assert!(matches!(inputs.takes(1), Err(Error::Hanging)));
        drop(gate);
        assert!(inputs.takes(1).is_ok());
    }

    #[test]
    fn a_picture_that_the_card_reads_is_not_given_away() {
        let (inputs, _renderer) = opened(SIZE, 1);
        let landing = Landing::new(&inputs);
        let mut takes = inputs.takes(1).unwrap();
        let gate = Gate::close(inputs.home().unwrap(), Work::Takes);
        let plan = Plan::cut(camera(&inputs, 1));
        landing.take(&mut takes, plan, PATIENCE).unwrap();
        // The card is still at work on it.
        drop(takes);
        let size = inputs.size();
        let bytes = vec![0; size.bytes()];
        let another = || inputs.keep(&size.split(&bytes).unwrap());
        assert!(matches!(another(), Err(Error::Full)));
        drop(gate);
        let started = Instant::now();
        while another().is_err() {
            assert!(started.elapsed() < PATIENCE, "the picture is lost for ever");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn what_cannot_be_taken_is_refused() {
        let (inputs, _renderer) = opened(SIZE, 1);
        assert!(matches!(inputs.takes(0), Err(Error::NothingToOpen)));
        let without_card = Inputs::without_card(SIZE, 1).unwrap();
        assert!(matches!(without_card.takes(1), Err(Error::WithoutCard)));
        // Half a pair more than the shader can do.
        let odd = Size {
            width: 2,
            height: 3,
        };
        let refused = opened(odd, 1).0.takes(1).map(|_| ());
        assert!(matches!(refused, Err(Error::UnusableSize(size)) if size == odd));

        let mut takes = inputs.takes(1).unwrap();
        let (others, _renderer) = opened(SIZE, 1);
        assert!(takes.are_of(&inputs) && !takes.are_of(&others));
        assert!(!takes.are_of(&without_card));
        let foreign = Plan::cut(camera(&others, 1));
        let landing = Landing::new(&inputs);
        let refused = landing.take(&mut takes, foreign, PATIENCE);
        assert!(matches!(refused, Err(Error::OtherCard)));
    }
}
