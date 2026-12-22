use std::mem::ManuallyDrop;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use ash::vk;

use crate::card::{Card, Mapped, Object, groups};
use crate::kept::Home;
use crate::pass::Pass;
use crate::{Error, Inputs, Picture, Plan, Setup, Size};

const MIX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mix.spv"));

/// Time stamps of one slot: before the upload, and after the upload, the mix and the download.
const STAMPS: usize = 4;

/// How long letting go of the card waits for its last work.
const LAST_WORK: Duration = Duration::from_secs(1);

/// Makes the program on the card. It belongs to one thread.
pub struct Renderer {
    home: Arc<Home>,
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
    pub mix: Duration,
    /// The program back to system memory.
    pub download: Duration,
}

pub(crate) fn open(setup: &Setup) -> Result<(Inputs, Renderer), Error> {
    if setup.pictures == 0 || setup.slots == 0 {
        return Err(Error::NothingToOpen);
    }
    let mut card = Card::open(&setup.choice)?;
    card.check(setup.size)?;

    let commands = command_buffers(&mut card, setup.slots)?;
    let stamps = card
        .clock
        .map(|_| stamp_pool(&mut card, setup.slots))
        .transpose()?;
    let bytes = setup.size.bytes();
    let places = commands
        .into_iter()
        .map(|commands| Place::new(&mut card, commands, bytes))
        .collect::<Result<Vec<_>, _>>()?;
    let buffers: Vec<_> = places
        .iter()
        .map(|place| {
            let Buffers {
                first,
                second,
                program,
            } = place.buffers;
            [first, second, program]
        })
        .collect();
    let mix = Pass::new(&mut card, MIX, size_of::<u32>() as u32, &buffers)?;

    let (inputs, home) = Inputs::on_card(card, setup.size, setup.pictures)?;
    let renderer = Renderer {
        home,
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
        if !card.is_done(place.submission)? {
            return Err(Error::Busy { slot });
        }
        let first = plan.picture.offset_on(&self.home)?;
        let second = match &plan.fade {
            Some((picture, _)) => Some(picture.offset_on(&self.home)?),
            None => None,
        };

        place.slot = None;
        let commands = place.commands;
        let job = Job {
            card,
            commands,
            stamps: self.stamps.map(|pool| (pool, (index * STAMPS) as u32)),
        };
        let whole = |from| {
            vk::BufferCopy::default()
                .src_offset(from)
                .size(self.size.bytes() as u64)
        };
        let share = plan.fade.as_ref().map_or(0, |(_, share)| share.raw());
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
            let groups = groups(self.size);
            self.mix
                .record(card, commands, index, &share.to_ne_bytes(), groups);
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
            card.submit(commands)?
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
        if !self.home.card.wait(place.submission, timeout)? {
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
    pub fn close(self) {
        self.home.wait_for_the_end();
    }

    /// The times of a place whose work is done.
    fn times(&self, index: usize) -> Result<Option<CardTimes>, Error> {
        let card = &self.home.card;
        let (Some(pool), Some(clock)) = (self.stamps, card.clock) else {
            return Ok(None);
        };
        let mut at = [0_u64; STAMPS];
        let first = (index * STAMPS) as u32;
        // SAFETY: the pool has these stamps, and the work that writes them is done.
        unsafe {
            card.device.get_query_pool_results(
                pool,
                first,
                &mut at,
                vk::QueryResultFlags::TYPE_64,
            )?;
        }
        Ok(Some(CardTimes {
            upload: clock.between(at[0], at[1]),
            mix: clock.between(at[1], at[2]),
            download: clock.between(at[2], at[3]),
        }))
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        if !self.home.card.finished(LAST_WORK) {
            // Destroying what the card may still use is not allowed, and waiting longer would hold up the
            // one who lets go.
            tracing::error!(card = self.card(), "the card hangs, its memory stays taken");
            let in_use = InUse(ManuallyDrop::new((
                self.places
                    .iter_mut()
                    .filter_map(|p| p.plan.take())
                    .collect(),
                Arc::clone(&self.home),
            )));
            let waiting = thread::Builder::new()
                .name("hanging-card".into())
                .spawn(move || in_use.give_back());
            if let Err(e) = waiting {
                tracing::error!("nobody waits for the card, its memory is lost: {e}");
            }
        }
    }
}

/// What a hanging card may still use. Dropping it gives nothing back.
struct InUse(ManuallyDrop<(Vec<Plan>, Arc<Home>)>);

impl InUse {
    /// Waits for the card, for ever if it must be, and only then gives everything back.
    fn give_back(self) {
        self.0.1.wait_for_the_end();
        tracing::info!("the card that hung is done");
        drop(ManuallyDrop::into_inner(self.0));
    }
}

impl Home {
    fn wait_for_the_end(&self) {
        while !self.card.finished(LAST_WORK) {
            // Not every failure of the wait takes its time.
            thread::sleep(Duration::from_millis(100));
        }
    }
}

/// The place of a slot. The slots take turns.
fn place(slot: u64, places: usize) -> usize {
    (slot % places as u64) as usize
}

impl Place {
    fn new(card: &mut Card, commands: vk::CommandBuffer, bytes: usize) -> Result<Self, Error> {
        use vk::BufferUsageFlags as Usage;
        let input = Usage::STORAGE_BUFFER | Usage::TRANSFER_DST;
        let output = Usage::STORAGE_BUFFER | Usage::TRANSFER_SRC;
        let buffers = Buffers {
            first: card.card_buffer(bytes, input)?,
            second: card.card_buffer(bytes, input)?,
            program: card.card_buffer(bytes, output)?,
        };
        let (result, mapped) = card.system_buffer(bytes, Usage::TRANSFER_DST)?;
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

type Access = (vk::PipelineStageFlags2, vk::AccessFlags2);

/// The commands of one slot while they are being recorded.
struct Job<'a> {
    card: &'a Card,
    commands: vk::CommandBuffer,
    /// The pool and the first stamp of this slot.
    stamps: Option<(vk::QueryPool, u32)>,
}

impl Job<'_> {
    /// # Safety
    ///
    /// The card does not use the commands, and nobody else records them.
    unsafe fn begin(&self) -> Result<(), Error> {
        let device = &self.card.device;
        let info = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: the pool of the commands allows a new beginning; the caller answers for the rest.
        unsafe {
            device.begin_command_buffer(self.commands, &info)?;
            if let Some((pool, first)) = self.stamps {
                device.cmd_reset_query_pool(self.commands, pool, first, STAMPS as u32);
            }
            self.stamp(0);
        }
        Ok(())
    }

    /// Notes the time at which everything recorded so far is done.
    ///
    /// # Safety
    ///
    /// The commands are being recorded, and this stamp is not among them yet.
    unsafe fn stamp(&self, number: u32) {
        if let Some((pool, first)) = self.stamps {
            let stage = vk::PipelineStageFlags2::ALL_COMMANDS;
            // SAFETY: the stamps of this slot were reset in `begin`; the caller answers for the rest.
            unsafe {
                self.card
                    .device
                    .cmd_write_timestamp2(self.commands, stage, pool, first + number);
            }
        }
    }

    /// What comes later in `to` sees what was written before in `from`.
    ///
    /// # Safety
    ///
    /// The commands are being recorded.
    unsafe fn barrier(&self, from: Access, to: Access) {
        let barriers = [vk::MemoryBarrier2::default()
            .src_stage_mask(from.0)
            .src_access_mask(from.1)
            .dst_stage_mask(to.0)
            .dst_access_mask(to.1)];
        let info = vk::DependencyInfo::default().memory_barriers(&barriers);
        // SAFETY: `info` lives through the call; the caller answers for the commands.
        unsafe {
            self.card.device.cmd_pipeline_barrier2(self.commands, &info);
        }
    }
}

fn command_buffers(card: &mut Card, count: usize) -> Result<Vec<vk::CommandBuffer>, Error> {
    let info = vk::CommandPoolCreateInfo::default()
        .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
        .queue_family_index(card.family);
    // SAFETY: `info` lives through the call.
    let pool = unsafe { card.device.create_command_pool(&info, None)? };
    card.keep(Object::CommandPool(pool));
    let info = vk::CommandBufferAllocateInfo::default()
        .command_pool(pool)
        .level(vk::CommandBufferLevel::PRIMARY)
        .command_buffer_count(count as u32);
    // SAFETY: as above; only the renderer uses the pool, and it belongs to one thread at a time.
    Ok(unsafe { card.device.allocate_command_buffers(&info)? })
}

fn stamp_pool(card: &mut Card, slots: usize) -> Result<vk::QueryPool, Error> {
    let info = vk::QueryPoolCreateInfo::default()
        .query_type(vk::QueryType::TIMESTAMP)
        .query_count((slots * STAMPS) as u32);
    // SAFETY: `info` lives through the call.
    let pool = unsafe { card.device.create_query_pool(&info, None)? };
    card.keep(Object::QueryPool(pool));
    Ok(pool)
}

/// What happens when the card does not get on with its work.
#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::card::timeline;
    use crate::{Choice, Kept, Share};

    const SIZE: Size = Size {
        width: 64,
        height: 36,
    };
    const SHORT: Duration = Duration::from_millis(30);
    const PATIENCE: Duration = Duration::from_secs(20);

    /// Holds up everything that is handed to the card after it, until it is dropped.
    struct Gate {
        home: Arc<Home>,
        semaphore: vk::Semaphore,
    }

    impl Gate {
        fn close(renderer: &Renderer) -> Self {
            let home = Arc::clone(&renderer.home);
            let card = &home.card;
            let semaphore = timeline(&card.device).unwrap();
            let mut queue = card.queue();
            let number = queue.submitted + 1;
            let on = |semaphore, value| {
                [vk::SemaphoreSubmitInfo::default()
                    .semaphore(semaphore)
                    .value(value)
                    .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)]
            };
            let (wait, signal) = (on(semaphore, 1), on(card.timeline, number));
            let info = vk::SubmitInfo2::default()
                .wait_semaphore_infos(&wait)
                .signal_semaphore_infos(&signal);
            // SAFETY: the lock keeps others off the queue, the number is the next one, and the semaphore
            // lives until the queue no longer waits for it.
            unsafe {
                card.device
                    .queue_submit2(queue.handle, &[info], vk::Fence::null())
                    .unwrap();
            }
            queue.submitted = number;
            drop(queue);
            Self { home, semaphore }
        }
    }

    impl Drop for Gate {
        fn drop(&mut self) {
            let device = &self.home.card.device;
            let info = vk::SemaphoreSignalInfo::default()
                .semaphore(self.semaphore)
                .value(1);
            // SAFETY: the semaphore is destroyed when the queue no longer waits for it, and the lock keeps
            // others off the queue.
            unsafe {
                device.signal_semaphore(&info).unwrap();
                let queue = self.home.card.queue();
                device.queue_wait_idle(queue.handle).unwrap();
                device.destroy_semaphore(self.semaphore, None);
            }
        }
    }

    fn opened(pictures: usize, slots: usize) -> (Inputs, Renderer) {
        open(&Setup {
            choice: Choice::Software,
            size: SIZE,
            pictures,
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
        let gate = Gate::close(&renderer);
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
        assert!(!renderer.home.card.finished(SHORT));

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
        assert!(renderer.home.card.finished(PATIENCE));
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
        assert!(renderer.home.card.wait(1, PATIENCE).unwrap());
        renderer.render(1, plan(2)).unwrap();
        assert_eq!(renderer.finish(1, PATIENCE).unwrap().picture.y[0], 2);
    }

    #[test]
    fn a_card_that_hangs_is_let_go_but_keeps_what_it_reads() {
        let (inputs, mut renderer) = opened(2, 1);
        let gate = Gate::close(&renderer);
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
        let gate = Gate::close(&renderer);
        let closing = thread::spawn(move || renderer.close());
        thread::sleep(2 * LAST_WORK);
        assert!(!closing.is_finished());
        drop(gate);
        closing.join().unwrap();
    }
}
