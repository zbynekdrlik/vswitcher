//! The mixing of a plan on the card, in one of several rooms. The program and the takes both use it.

use std::sync::Arc;

use ash::vk;

use crate::card::groups;
use crate::job::Job;
use crate::kept::Home;
use crate::kit::Kit;
use crate::layer::Over;
use crate::pass::Pass;
use crate::{Error, Plan, Size};

const MIX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mix.spv"));

/// The settings of the shader: how much of the second picture, the bytes of a picture, and the layers.
const SETTINGS: usize = size_of::<([u32; 2], Over)>();

pub(crate) struct Mixer {
    size: Size,
    pass: Pass,
    rooms: Vec<Room>,
}

/// What one plan needs on the card.
#[derive(Clone, Copy)]
struct Room {
    first: vk::Buffer,
    second: vk::Buffer,
    mixed: vk::Buffer,
}

/// What the card has to do for a plan.
pub(crate) struct Recipe {
    /// Where the pictures are in the buffer of the kept ones.
    first: u64,
    second: Option<u64>,
    settings: Vec<u8>,
    /// The last work on the layers in it.
    pub(crate) layers: u64,
}

impl Mixer {
    pub(crate) fn new(kit: &mut Kit, home: &Home, size: Size, rooms: usize) -> Result<Self, Error> {
        use vk::BufferUsageFlags as Usage;
        let input = Usage::STORAGE_BUFFER | Usage::TRANSFER_DST;
        let output = Usage::STORAGE_BUFFER | Usage::TRANSFER_SRC;
        let mut room = || {
            Ok(Room {
                first: kit.card_buffer(size.bytes(), input)?,
                second: kit.card_buffer(size.bytes(), input)?,
                mixed: kit.card_buffer(size.bytes(), output)?,
            })
        };
        let rooms = (0..rooms)
            .map(|_| room())
            .collect::<Result<Vec<_>, Error>>()?;
        let buffers = rooms.iter().map(|room| {
            let Room {
                first,
                second,
                mixed,
            } = *room;
            [first, second, home.layers, mixed]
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
        let share = plan.fade.as_ref().map_or(0, |(_, share)| share.raw());
        let mut settings = [share, self.size.bytes() as u32].to_vec();
        settings.extend(over.as_flattened());
        Ok(Recipe {
            first: plan.first.picture.offset_on(home)?,
            second,
            settings: settings.into_iter().flat_map(u32::to_ne_bytes).collect(),
            layers,
        })
    }

    /// Records the way of the pictures to the card.
    ///
    /// # Safety
    ///
    /// The commands are being recorded for the card of `home`, for which the recipe was made. Until they are
    /// done, nobody else uses the room, and the pictures of the plan stay.
    pub(crate) unsafe fn upload(&self, job: &Job, home: &Home, room: usize, recipe: &Recipe) {
        let Room { first, second, .. } = self.rooms[room];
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
    }

    /// The picture that was mixed in a room, its planes one after another.
    pub(crate) fn mixed(&self, room: usize) -> vk::Buffer {
        self.rooms[room].mixed
    }
}
