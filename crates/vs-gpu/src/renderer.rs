use std::sync::Arc;
use std::time::Duration;

use ash::vk;

use crate::card::{Card, Mapped, Object, groups};
use crate::inputs::{Inputs, Shared, place};
use crate::pass::Pass;
use crate::{Error, Picture, Plan, Setup};

const MIX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mix.spv"));

/// Time stamps of one slot: before the upload, and after the upload, the mix and the download.
const STAMPS: usize = 4;

/// Makes the program on the card. It belongs to one thread.
pub struct Renderer {
    shared: Arc<Shared>,
    places: Vec<Place>,
    mix: Pass,
    stamps: Option<vk::QueryPool>,
}

/// What one slot needs on the card. The slots take turns in the places.
struct Place {
    /// The slot that was rendered here last.
    slot: Option<u64>,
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
    if setup.inputs == 0 || setup.slots == 0 {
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

    let shared = Arc::new(Shared::new(card, setup.size, setup.inputs, setup.slots)?);
    let inputs = Inputs {
        shared: Arc::clone(&shared),
    };
    let renderer = Renderer {
        shared,
        places,
        mix,
        stamps,
    };
    Ok((inputs, renderer))
}

impl Renderer {
    /// The name of the card.
    pub fn card(&self) -> &str {
        &self.shared.card.name
    }

    /// Starts the program of a slot and does not wait for it. Only the pictures that the plan names go to
    /// the card.
    pub fn render(&mut self, slot: u64, plan: &Plan) -> Result<(), Error> {
        let index = place(slot, self.places.len());
        let place = &mut self.places[index];
        let card = &self.shared.card;
        if !card.is_done(place.submission)? {
            return Err(Error::Busy { slot });
        }
        // The pictures stay locked until the card has the commands. Only this thread holds two of them,
        // and never the same one twice: a picture faded into itself is that picture.
        let mut first = self.shared.picture(slot, plan.picture)?;
        let fade = plan.fade.filter(|(input, _)| *input != plan.picture);
        let mut second = match fade {
            Some((input, share)) => Some((self.shared.picture(slot, input)?, share)),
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
                .size(self.shared.size.bytes() as u64)
        };
        let share = second.as_ref().map_or(0, |(_, share)| share.raw());
        // SAFETY: the card is done with this place, so its commands and buffers are free. All handles are
        // of this card, and the copies stay inside the buffers. The pictures are locked until their
        // `reader` is set, and from then on nobody writes there before the submission is done.
        let submission = unsafe {
            job.begin()?;
            let device = &card.device;
            let from = self.shared.buffer;
            device.cmd_copy_buffer(commands, from, place.buffers.first, &[whole(first.offset)]);
            if let Some((second, _)) = &second {
                let to = place.buffers.second;
                device.cmd_copy_buffer(commands, from, to, &[whole(second.offset)]);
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
            let groups = groups(self.shared.size);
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
        first.reader = submission;
        if let Some((second, _)) = &mut second {
            second.reader = submission;
        }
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
        if !self.shared.card.wait(place.submission, timeout)? {
            return Err(Error::TimedOut { slot });
        }
        // SAFETY: the card is open and done with this place. The next work for it needs `&mut self`.
        let bytes = unsafe { place.bytes.bytes() };
        Ok(Program {
            picture: self.shared.size.split(bytes)?,
            times: self.times(index)?,
        })
    }

    /// The times of a place whose work is done.
    fn times(&self, index: usize) -> Result<Option<CardTimes>, Error> {
        let card = &self.shared.card;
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
    use crate::{Choice, Share, Size};

    const SIZE: Size = Size {
        width: 64,
        height: 36,
    };
    const SHORT: Duration = Duration::from_millis(30);
    const PATIENCE: Duration = Duration::from_secs(20);

    /// Holds up everything that is handed to the card after it, until it is dropped.
    struct Gate {
        shared: Arc<Shared>,
        semaphore: vk::Semaphore,
    }

    impl Gate {
        fn close(renderer: &Renderer) -> Self {
            let shared = Arc::clone(&renderer.shared);
            let card = &shared.card;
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
            Self { shared, semaphore }
        }
    }

    impl Drop for Gate {
        fn drop(&mut self) {
            let device = &self.shared.card.device;
            let info = vk::SemaphoreSignalInfo::default()
                .semaphore(self.semaphore)
                .value(1);
            // SAFETY: the semaphore is destroyed when the queue no longer waits for it, and the lock keeps
            // others off the queue.
            unsafe {
                device.signal_semaphore(&info).unwrap();
                let queue = self.shared.card.queue();
                device.queue_wait_idle(queue.handle).unwrap();
                device.destroy_semaphore(self.semaphore, None);
            }
        }
    }

    fn opened(inputs: usize, slots: usize) -> (Inputs, Renderer) {
        open(&Setup {
            choice: Choice::Software,
            size: SIZE,
            inputs,
            slots,
        })
        .expect("Vulkan on the processor")
    }

    fn grey(level: u8) -> Vec<u8> {
        vec![level; SIZE.bytes()]
    }

    #[test]
    fn a_wait_that_runs_out_is_told_and_the_slot_still_comes() {
        let (inputs, mut renderer) = opened(3, 2);
        let write = |slot, input, level| {
            let picture = grey(level);
            inputs.write(slot, input, &SIZE.split(&picture).unwrap())
        };
        for input in 0..3 {
            write(0, input, 10 * input as u8).unwrap();
            write(1, input, 100 + input as u8).unwrap();
        }
        let gate = Gate::close(&renderer);
        let half = Share::of(1, 2);
        renderer.render(0, &Plan::fade(0, 1, half)).unwrap();
        renderer.render(1, &Plan::cut(2)).unwrap();

        let started = Instant::now();
        for slot in [0, 1] {
            assert!(matches!(
                renderer.finish(slot, SHORT),
                Err(Error::TimedOut { slot: late }) if late == slot
            ));
        }
        assert!(started.elapsed() >= 2 * SHORT);
        assert!(started.elapsed() < PATIENCE);
        assert!(!renderer.shared.card.finished(SHORT));

        // The card may still read the two pictures of the fade, and only those.
        assert!(matches!(write(2, 0, 1), Err(Error::Busy { slot: 2 })));
        assert!(matches!(write(2, 1, 1), Err(Error::Busy { slot: 2 })));
        write(2, 2, 77).unwrap();
        assert!(matches!(
            renderer.render(2, &Plan::cut(2)),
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
        assert!(renderer.shared.card.finished(PATIENCE));
        write(2, 0, 1).unwrap();
        renderer.render(2, &Plan::cut(2)).unwrap();
        assert_eq!(level(&renderer, 2), 77);
    }

    #[test]
    fn a_place_nobody_waited_for_is_used_again() {
        let (inputs, mut renderer) = opened(1, 1);
        let picture = grey(1);
        let picture = SIZE.split(&picture).unwrap();
        inputs.write(0, 0, &picture).unwrap();
        renderer.render(0, &Plan::cut(0)).unwrap();
        assert!(renderer.shared.card.wait(1, PATIENCE).unwrap());
        inputs.write(1, 0, &picture).unwrap();
        renderer.render(1, &Plan::cut(0)).unwrap();
        assert_eq!(renderer.finish(1, PATIENCE).unwrap().picture, picture);
    }

    #[test]
    fn a_card_that_hangs_is_let_go() {
        let (inputs, mut renderer) = opened(1, 1);
        let picture = grey(1);
        inputs.write(0, 0, &SIZE.split(&picture).unwrap()).unwrap();
        // Nobody opens this one.
        std::mem::forget(Gate::close(&renderer));
        renderer.render(0, &Plan::cut(0)).unwrap();
        // The gate has a share in the card, so the last one has to go by hand.
        let shared = Arc::as_ptr(&renderer.shared);
        // SAFETY: this is the share of the forgotten gate.
        unsafe { Arc::decrement_strong_count(shared) };

        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop((inputs, renderer));
            done.send(()).unwrap();
        });
        wait.recv_timeout(PATIENCE).expect("letting go has an end");
    }
}
