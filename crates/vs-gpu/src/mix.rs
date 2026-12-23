//! The mixing of a plan on the card, in one of several rooms. The program and the takes both use it.

use std::sync::Arc;

use ash::vk;

use crate::card::{Mapped, groups};
use crate::job::{Access, DRAWN, Job, UPLOADED};
use crate::kept::Home;
use crate::kit::Kit;
use crate::layer::Over;
use crate::pass::Pass;
use crate::{Code, Error, Plan, Size};

const MIX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mix.spv"));

/// The settings of the shader: how much of the second picture, the bytes of a picture, and the layers.
const SETTINGS: usize = size_of::<([u32; 2], Over)>();

/// What the finished picture is for: a shader or a copy.
const USING: Access = (
    vk::PipelineStageFlags2::from_raw(
        vk::PipelineStageFlags2::COMPUTE_SHADER.as_raw()
            | vk::PipelineStageFlags2::ALL_TRANSFER.as_raw(),
    ),
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::SHADER_STORAGE_READ.as_raw() | vk::AccessFlags2::TRANSFER_READ.as_raw(),
    ),
);

pub(crate) struct Mixer {
    size: Size,
    pass: Pass,
    rooms: Vec<Room>,
}

/// What one plan needs on the card.
struct Room {
    first: vk::Buffer,
    second: vk::Buffer,
    mixed: vk::Buffer,
    /// The code over it, in system memory.
    code: vk::Buffer,
    code_bytes: Mapped,
}

/// What the card has to do for a plan.
pub(crate) struct Recipe {
    /// Where the pictures are in the buffer of the kept ones.
    first: u64,
    second: Option<u64>,
    settings: Vec<u8>,
    /// The last work on the layers in it.
    pub(crate) layers: u64,
    code: Option<Arc<Code>>,
}

impl Mixer {
    pub(crate) fn new(kit: &mut Kit, home: &Home, size: Size, rooms: usize) -> Result<Self, Error> {
        use vk::BufferUsageFlags as Usage;
        let input = Usage::STORAGE_BUFFER | Usage::TRANSFER_DST;
        let output = Usage::STORAGE_BUFFER | Usage::TRANSFER_SRC | Usage::TRANSFER_DST;
        let mut room = || {
            let (code, code_bytes) = kit.system_buffer(Code::MOST_BYTES, Usage::TRANSFER_SRC)?;
            Ok(Room {
                first: kit.card_buffer(size.bytes(), input)?,
                second: kit.card_buffer(size.bytes(), input)?,
                mixed: kit.card_buffer(size.bytes(), output)?,
                code,
                code_bytes,
            })
        };
        let rooms = (0..rooms)
            .map(|_| room())
            .collect::<Result<Vec<_>, Error>>()?;
        let buffers = rooms.iter().map(|room| {
            // In the order of the shader.
            [room.first, room.second, home.layers, room.mixed]
        });
        let buffers: Vec<_> = buffers.collect();
        Ok(Self {
            size,
            pass: Pass::new(kit, MIX, SETTINGS as u32, &buffers)?,
            rooms,
        })
    }

    /// `home` is the one that was given to [`new`](Self::new).
    pub(crate) fn recipe(&self, home: &Arc<Home>, plan: &Plan) -> Result<Recipe, Error> {
        let second = match &plan.fade {
            Some((side, _)) => Some(side.picture.offset_on(home)?),
            None => None,
        };
        let (over, layers) = plan.over_on(home)?;
        if let Some(code) = &plan.code {
            code.check(self.size)?;
        }
        let share = plan.fade.as_ref().map_or(0, |(_, share)| share.raw());
        let mut settings = [share, self.size.bytes() as u32].to_vec();
        settings.extend(over.as_flattened());
        Ok(Recipe {
            first: plan.first.picture.offset_on(home)?,
            second,
            settings: settings.into_iter().flat_map(u32::to_ne_bytes).collect(),
            layers,
            code: plan.code.clone(),
        })
    }

    /// Records the way of the pictures to the card, and writes the code where the card reads it.
    ///
    /// # Safety
    ///
    /// The commands are being recorded for the card of `home`, for which the recipe was made. Until they are
    /// done, nobody else uses the room, and the pictures of the plan stay.
    pub(crate) unsafe fn upload(&mut self, job: &Job, home: &Home, room: usize, recipe: &Recipe) {
        let room = &mut self.rooms[room];
        let (first, second) = (room.first, room.second);
        if let Some(code) = &recipe.code {
            // SAFETY: the card is open and does not use the room, the caller answers for it.
            code.write(unsafe { room.code_bytes.bytes_mut() });
        }
        let copy = |from: u64, to| {
            let whole = vk::BufferCopy::default()
                .src_offset(from)
                .size(self.size.bytes() as u64);
            let device = &job.card.device;
            // SAFETY: both buffers have a whole picture there. The caller answers for the rest.
            unsafe { device.cmd_copy_buffer(job.commands, home.buffer, to, &[whole]) };
        };
        copy(recipe.first, first);
        if let Some(from) = recipe.second {
            copy(from, second);
        }
    }

    /// Records the mixing. What comes later in the shaders or in a copy still needs a barrier.
    ///
    /// # Safety
    ///
    /// As for [`upload`](Self::upload), which was recorded before.
    pub(crate) unsafe fn mix(&self, job: &Job, room: usize, recipe: &Recipe) {
        let copied = (
            vk::PipelineStageFlags2::COPY,
            vk::AccessFlags2::TRANSFER_WRITE,
        );
        let read = (
            vk::PipelineStageFlags2::COMPUTE_SHADER,
            vk::AccessFlags2::SHADER_STORAGE_READ,
        );
        let groups = [groups(self.size), 1];
        // SAFETY: the caller answers for it, and the settings are those of the shader.
        unsafe {
            job.barrier(copied, read);
            self.pass
                .record(job.card, job.commands, room, &recipe.settings, groups);
        }
        if let Some(code) = &recipe.code {
            let Room {
                mixed, code: from, ..
            } = self.rooms[room];
            let runs = code.runs(self.size);
            let runs = runs.map(|run| run.map(|bytes| bytes as u64));
            let runs = runs.map(|[from, to, bytes]| {
                let run = vk::BufferCopy::default().src_offset(from);
                run.dst_offset(to).size(bytes)
            });
            let runs: Vec<_> = runs.collect();
            // SAFETY: `upload` wrote the code, and `recipe` checked that it lies inside the picture.
            unsafe {
                job.barrier(DRAWN, UPLOADED);
                let device = &job.card.device;
                device.cmd_copy_buffer(job.commands, from, mixed, &runs);
                job.barrier(UPLOADED, USING);
            }
        }
    }

    /// The picture that was mixed in a room, its planes one after another.
    pub(crate) fn mixed(&self, room: usize) -> vk::Buffer {
        self.rooms[room].mixed
    }
}
