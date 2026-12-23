use std::sync::Arc;
use std::time::Duration;

use ash::vk;

use crate::card::{Card, Mapped, Purpose, Work, groups};
use crate::in_use::InUse;
use crate::job::{Job, STAMPS, Stamps};
use crate::kept::Home;
use crate::kit::Kit;
use crate::layer::{Over, finished};
use crate::pass::Pass;
use crate::{Error, Inputs, Picture, Plan, Setup, Size};

const MIX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mix.spv"));

/// The settings of the shader: how much of the second picture, the bytes of a picture, and the layers.
const SETTINGS: usize = size_of::<[u32; 2]>() + size_of::<Over>();

/// Makes the program on the card. It belongs to one thread.
pub struct Renderer {
    pub(crate) home: Arc<Home>,
    kit: Kit,
    size: Size,
    places: Vec<Place>,
    mix: Pass,
    stamps: Option<vk::QueryPool>,
}

/// What one slot needs on the card. The slots take turns in the places.
struct Place {
    /// The slot that was rendered here last.
    slot: Option<u64>,
    /// Its pictures. The card may read them until it is done with the slot.
    plan: Option<Plan>,
    /// Its submission.
    submission: u64,
    commands: vk::CommandBuffer,
    /// On the card.
    buffers: Buffers,
    /// The program in system memory.
    result: vk::Buffer,
    bytes: Mapped,
}

#[derive(Clone, Copy)]
struct Buffers {
    first: vk::Buffer,
    second: vk::Buffer,
    program: vk::Buffer,
}

/// A finished program picture.
#[derive(Debug)]
pub struct Program<'a> {
    pub picture: Picture<'a>,
    /// `None` when the card cannot tell.
    pub times: Option<CardTimes>,
}

/// How long the card worked on a slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardTimes {
    /// The pictures from system memory to the card.
    pub upload: Duration,
    pub draw: Duration,
    /// The result back to system memory.
    pub download: Duration,
}

impl CardTimes {
    pub(crate) fn new([upload, draw, download]: [Duration; STAMPS - 1]) -> Self {
        Self {
            upload,
            draw,
            download,
        }
    }
}

pub(crate) fn open(setup: &Setup) -> Result<(Inputs, Renderer), Error> {
    if setup.pictures == 0 || setup.slots == 0 {
        return Err(Error::NothingToOpen);
    }
    let card = Arc::new(Card::open(&setup.choice, Purpose::Mixing)?);
    card.check(setup.size)?;

    let mut kit = Kit::new(&card);
    let stamps = kit.stamp_pool(setup.slots * STAMPS)?;
    let bytes = setup.size.bytes();
    let places = kit
        .command_buffers(setup.slots)?
        .into_iter()
        .map(|commands| Place::new(&mut kit, commands, bytes))
        .collect::<Result<Vec<_>, _>>()?;
    let (inputs, home) = Inputs::on_card(card, setup.size, setup.pictures, setup.layers)?;
    let buffers: Vec<_> = places
        .iter()
        .map(|place| {
            let Buffers {
                first,
                second,
                program,
            } = place.buffers;
            [first, second, home.layers, program]
        })
        .collect();
    let mix = Pass::new(&mut kit, MIX, SETTINGS as u32, &buffers)?;
    let renderer = Renderer {
        home,
        kit,
        size: setup.size,
        places,
        mix,
        stamps,
    };
    Ok((inputs, renderer))
}

impl Renderer {
    /// The name of the card.
    pub fn card(&self) -> &str {
        &self.home.card.name
    }

    /// Starts the program of a slot and does not wait for it. The card holds the pictures of the plan until
    /// the place of the slot is used again, that is for as many slots as there are places.
    pub fn render(&mut self, slot: u64, plan: Plan) -> Result<(), Error> {
        let index = place(slot, self.places.len());
        let place = &mut self.places[index];
        let card = &self.home.card;
        if !card.is_done(Work::Program, place.submission)? {
            return Err(Error::Busy { slot });
        }
        let first = plan.first.picture.offset_on(&self.home)?;
        let second = match &plan.fade {
            Some((side, _)) => Some(side.picture.offset_on(&self.home)?),
            None => None,
        };
        let (over, layers) = plan.over_on(&self.home)?;

        place.slot = None;
        let commands = place.commands;
        let job = Job {
            card,
            commands,
            stamps: self.stamps.map(|pool| Stamps::of(pool, index)),
        };
        let whole = |from| {
            vk::BufferCopy::default()
                .src_offset(from)
                .size(self.size.bytes() as u64)
        };
        let share = plan.fade.as_ref().map_or(0, |(_, share)| share.raw());
        let mut settings = [share, self.size.bytes() as u32].to_vec();
        settings.extend(over.as_flattened());
        let settings: Vec<u8> = settings.into_iter().flat_map(u32::to_ne_bytes).collect();
        // SAFETY: the card is done with this place, so its commands and buffers are free. All handles are
        // of this card, and the copies stay inside the buffers. The place holds the pictures until the
        // submission is done, so nobody writes there.
        let submission = unsafe {
            job.begin()?;
            let device = &card.device;
            let from = self.home.buffer;
            device.cmd_copy_buffer(commands, from, place.buffers.first, &[whole(first)]);
            if let Some(second) = second {
                device.cmd_copy_buffer(commands, from, place.buffers.second, &[whole(second)]);
            }
            job.stamp(1);

            job.barrier(
                (
                    vk::PipelineStageFlags2::COPY,
                    vk::AccessFlags2::TRANSFER_WRITE,
                ),
                (
                    vk::PipelineStageFlags2::COMPUTE_SHADER,
                    vk::AccessFlags2::SHADER_STORAGE_READ,
                ),
            );
            let groups = [groups(self.size), 1];
            self.mix.record(card, commands, index, &settings, groups);
            job.stamp(2);

            job.barrier(
                (
                    vk::PipelineStageFlags2::COMPUTE_SHADER,
                    vk::AccessFlags2::SHADER_STORAGE_WRITE,
                ),
                (
                    vk::PipelineStageFlags2::COPY,
                    vk::AccessFlags2::TRANSFER_READ,
                ),
            );
            device.cmd_copy_buffer(commands, place.buffers.program, place.result, &[whole(0)]);
            job.barrier(
                (
                    vk::PipelineStageFlags2::COPY,
                    vk::AccessFlags2::TRANSFER_WRITE,
                ),
                (vk::PipelineStageFlags2::HOST, vk::AccessFlags2::HOST_READ),
            );
            job.stamp(3);
            device.end_command_buffer(commands)?;
            card.submit(Work::Program, commands, &[finished(card, layers)], &[])?
        };
        place.plan = Some(plan);
        place.submission = submission;
        place.slot = Some(slot);
        Ok(())
    }

    /// Waits for the program of a slot, at most for `timeout`. The picture can be read until the next
    /// [`render`](Self::render).
    pub fn finish(&self, slot: u64, timeout: Duration) -> Result<Program<'_>, Error> {
        let index = place(slot, self.places.len());
        let place = &self.places[index];
        if place.slot != Some(slot) {
            return Err(Error::NotRendered { slot });
        }
        let card = &self.home.card;
        if !card.wait(Work::Program, place.submission, timeout)? {
            return Err(Error::TimedOut { slot });
        }
        // SAFETY: the card is open and done with this place. The next work for it needs `&mut self`.
        let bytes = unsafe { place.bytes.bytes() };
        Ok(Program {
            picture: self.size.split(bytes)?,
            times: self.times(index)?,
        })
    }

    /// Lets go of the card when it is done with its last work, however long that takes. Dropping does not
    /// wait for a card that hangs.
    pub fn close(mut self) {
        self.in_use().give_back();
    }

    /// The times of a place whose work is done.
    fn times(&self, index: usize) -> Result<Option<CardTimes>, Error> {
        let Some(pool) = self.stamps else {
            return Ok(None);
        };
        let times = Stamps::of(pool, index).read(&self.home.card)?;
        Ok(times.map(CardTimes::new))
    }

    /// Everything the card may still use. Nothing works after this.
    fn in_use(&mut self) -> InUse<Vec<Plan>> {
        let plans = self.places.iter_mut().filter_map(|p| p.plan.take());
        InUse::new(Work::Program, self.kit.take(), plans.collect(), &self.home)
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.in_use().let_go();
    }
}

/// The place of a slot. The slots take turns.
pub(crate) fn place(slot: u64, places: usize) -> usize {
    (slot % places as u64) as usize
}

impl Place {
    fn new(kit: &mut Kit, commands: vk::CommandBuffer, bytes: usize) -> Result<Self, Error> {
        use vk::BufferUsageFlags as Usage;
        let input = Usage::STORAGE_BUFFER | Usage::TRANSFER_DST;
        let output = Usage::STORAGE_BUFFER | Usage::TRANSFER_SRC;
        let buffers = Buffers {
            first: kit.card_buffer(bytes, input)?,
            second: kit.card_buffer(bytes, input)?,
            program: kit.card_buffer(bytes, output)?,
        };
        let (result, mapped) = kit.system_buffer(bytes, Usage::TRANSFER_DST)?;
        Ok(Self {
            slot: None,
            plan: None,
            submission: 0,
            commands,
            buffers,
            result,
            bytes: mapped,
        })
    }
}

/// What happens when the card does not get on with its work.
#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::Instant;

    use super::*;
    use crate::gate::Gate;
    use crate::in_use::LAST_WORK;
    use crate::{Choice, Kept, Share};

    const SIZE: Size = Size {
        width: 64,
        height: 36,
    };
    const SHORT: Duration = Duration::from_millis(30);
    const PATIENCE: Duration = Duration::from_secs(20);

    fn opened(pictures: usize, slots: usize) -> (Inputs, Renderer) {
        open(&Setup {
            choice: Choice::Software,
            size: SIZE,
            pictures,
            layers: 0,
            slots,
        })
        .expect("Vulkan on the processor")
    }

    fn grey(inputs: &Inputs, level: u8) -> Result<Kept, Error> {
        inputs.keep(&SIZE.split(&vec![level; SIZE.bytes()]).unwrap())
    }

    #[test]
    fn a_wait_that_runs_out_is_told_and_the_slot_still_comes() {
        let (inputs, mut renderer) = opened(4, 2);
        let grey = |level| grey(&inputs, level);
        let gate = Gate::close(&renderer.home, Work::Program);
        let fade = Plan::fade(grey(0).unwrap(), grey(10).unwrap(), Share::of(1, 2));
        renderer.render(0, fade).unwrap();
        renderer.render(1, Plan::cut(grey(102).unwrap())).unwrap();

        let started = Instant::now();
        for slot in [0, 1] {
            assert!(matches!(
                renderer.finish(slot, SHORT),
                Err(Error::TimedOut { slot: late }) if late == slot
            ));
        }
        assert!(started.elapsed() >= 2 * SHORT);
        assert!(started.elapsed() < PATIENCE);
        assert!(!renderer.home.card.finished(Work::Program, SHORT));

        // The card may still read its three pictures, although nobody else has them.
        let last = grey(77).unwrap();
        assert!(matches!(grey(1), Err(Error::Full)));
        assert!(matches!(
            renderer.render(2, Plan::cut(last.clone())),
            Err(Error::Busy { slot: 2 })
        ));

        drop(gate);
        let level = |renderer: &Renderer, slot| {
            let program = renderer.finish(slot, PATIENCE).unwrap();
            assert!(program.picture.y.iter().all(|y| *y == program.picture.y[0]));
            program.picture.y[0]
        };
        assert_eq!(level(&renderer, 0), 5);
        assert_eq!(level(&renderer, 1), 102);
        assert!(renderer.home.card.finished(Work::Program, PATIENCE));
        renderer.render(2, Plan::cut(last)).unwrap();
        assert_eq!(level(&renderer, 2), 77);
        // Slot 2 took the place of slot 0, so the pictures of the fade are free again.
        let free = [grey(1), grey(1)];
        assert!(free.iter().all(Result::is_ok));
        assert!(matches!(grey(1), Err(Error::Full)));
    }

    #[test]
    fn a_place_nobody_waited_for_is_used_again() {
        let (inputs, mut renderer) = opened(2, 1);
        let plan = |level| Plan::cut(grey(&inputs, level).unwrap());
        renderer.render(0, plan(1)).unwrap();
        assert!(renderer.home.card.wait(Work::Program, 1, PATIENCE).unwrap());
        renderer.render(1, plan(2)).unwrap();
        assert_eq!(renderer.finish(1, PATIENCE).unwrap().picture.y[0], 2);
    }

    #[test]
    fn a_card_that_hangs_is_let_go_but_keeps_what_it_reads() {
        let (inputs, mut renderer) = opened(2, 1);
        let gate = Gate::close(&renderer.home, Work::Program);
        let plan = Plan::cut(grey(&inputs, 1).unwrap());
        renderer.render(0, plan).unwrap();

        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(renderer);
            done.send(()).unwrap();
        });
        wait.recv_timeout(PATIENCE).expect("letting go has an end");
        let _last = grey(&inputs, 2).unwrap();
        assert!(matches!(grey(&inputs, 3), Err(Error::Full)));

        // It comes to itself after all, and nothing stays taken.
        drop(gate);
        let started = Instant::now();
        while grey(&inputs, 3).is_err() {
            assert!(started.elapsed() < PATIENCE, "the picture is lost for ever");
            thread::sleep(Duration::from_millis(5));
        }
        let home = Arc::downgrade(inputs.home().unwrap());
        drop((inputs, _last));
        while home.strong_count() > 0 {
            assert!(started.elapsed() < PATIENCE, "the card is never closed");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_card_is_closed_by_the_one_who_waits() {
        let (inputs, renderer) = opened(1, 1);
        renderer.close();
        let home = Arc::downgrade(inputs.home().unwrap());
        let kept = grey(&inputs, 1).unwrap();
        let every = Duration::from_millis(5);
        let closing = thread::spawn(move || inputs.close_when_last(every));
        thread::sleep(20 * every);
        assert!(!closing.is_finished(), "a picture is still in use");
        drop(kept);
        closing.join().unwrap();
        assert_eq!(home.strong_count(), 0);
    }

    #[test]
    fn closing_waits_for_the_last_work() {
        let (_inputs, renderer) = opened(1, 1);
        let gate = Gate::close(&renderer.home, Work::Program);
        let closing = thread::spawn(move || renderer.close());
        thread::sleep(2 * LAST_WORK);
        assert!(!closing.is_finished());
        drop(gate);
        closing.join().unwrap();
    }
}
