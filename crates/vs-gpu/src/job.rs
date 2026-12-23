//! One piece of work while it is being recorded.

use std::time::Duration;

use ash::vk;

use crate::Error;
use crate::card::Card;

pub(crate) type Access = (vk::PipelineStageFlags2, vk::AccessFlags2);

pub(crate) const UPLOADED: Access = (
    vk::PipelineStageFlags2::ALL_TRANSFER,
    vk::AccessFlags2::TRANSFER_WRITE,
);
pub(crate) const DRAWN: Access = (
    vk::PipelineStageFlags2::COMPUTE_SHADER,
    vk::AccessFlags2::SHADER_STORAGE_WRITE,
);
pub(crate) const DRAWING: Access = (
    vk::PipelineStageFlags2::COMPUTE_SHADER,
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::SHADER_STORAGE_READ.as_raw()
            | vk::AccessFlags2::SHADER_STORAGE_WRITE.as_raw(),
    ),
);
pub(crate) const DOWNLOADING: Access = (
    vk::PipelineStageFlags2::ALL_TRANSFER,
    vk::AccessFlags2::TRANSFER_READ,
);
pub(crate) const READING: Access = (vk::PipelineStageFlags2::HOST, vk::AccessFlags2::HOST_READ);

/// What a finished picture is for: a shader or a copy.
pub(crate) const USING: Access = (
    vk::PipelineStageFlags2::from_raw(
        vk::PipelineStageFlags2::COMPUTE_SHADER.as_raw()
            | vk::PipelineStageFlags2::ALL_TRANSFER.as_raw(),
    ),
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::SHADER_STORAGE_READ.as_raw() | vk::AccessFlags2::TRANSFER_READ.as_raw(),
    ),
);

/// The commands of one slot while they are being recorded.
pub(crate) struct Job<'a> {
    pub(crate) card: &'a Card,
    pub(crate) commands: vk::CommandBuffer,
    pub(crate) stamps: Option<Stamps>,
}

/// The time stamps of one slot: a run of them in a pool.
#[derive(Clone, Copy)]
pub(crate) struct Stamps {
    pub(crate) pool: vk::QueryPool,
    pub(crate) first: u32,
}

/// How many there are: before the upload, and after the upload, the drawing and the download.
pub(crate) const STAMPS: usize = 4;

impl Stamps {
    /// The stamps of the place with this number.
    pub(crate) fn of(pool: vk::QueryPool, place: usize) -> Self {
        Self {
            pool,
            first: (place * STAMPS) as u32,
        }
    }

    /// The times between them, once the work that writes them is done.
    pub(crate) fn read(self, card: &Card) -> Result<Option<[Duration; STAMPS - 1]>, Error> {
        let Some(clock) = card.clock else {
            return Ok(None);
        };
        let mut at = [0_u64; STAMPS];
        let flags = vk::QueryResultFlags::TYPE_64;
        // SAFETY: the pool has these stamps, and the work that writes them is done.
        unsafe {
            card.device
                .get_query_pool_results(self.pool, self.first, &mut at, flags)?;
        }
        Ok(Some(std::array::from_fn(|i| {
            clock.between(at[i], at[i + 1])
        })))
    }
}

impl Job<'_> {
    /// # Safety
    ///
    /// The card does not use the commands, and nobody else records them.
    pub(crate) unsafe fn begin(&self) -> Result<(), Error> {
        let device = &self.card.device;
        let info = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: the pool of the commands allows a new beginning; the caller answers for the rest.
        unsafe {
            device.begin_command_buffer(self.commands, &info)?;
            if let Some(Stamps { pool, first }) = self.stamps {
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
    pub(crate) unsafe fn stamp(&self, number: u32) {
        if let Some(Stamps { pool, first }) = self.stamps {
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
    pub(crate) unsafe fn barrier(&self, from: Access, to: Access) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawing_is_reading_and_writing() {
        use vk::AccessFlags2 as Access;
        assert!(DRAWING.1.contains(Access::SHADER_STORAGE_READ));
        assert!(DRAWING.1.contains(Access::SHADER_STORAGE_WRITE));
    }

    #[test]
    fn using_is_reading_in_a_shader_or_a_copy() {
        use vk::{AccessFlags2 as Access, PipelineStageFlags2 as Stage};
        assert!(
            USING
                .0
                .contains(Stage::COMPUTE_SHADER | Stage::ALL_TRANSFER)
        );
        assert!(USING.1.contains(Access::SHADER_STORAGE_READ));
        assert!(USING.1.contains(Access::TRANSFER_READ));
    }

    #[test]
    fn every_place_has_stamps_of_its_own() {
        let first = |place| Stamps::of(vk::QueryPool::null(), place).first;
        assert_eq!([0, 1, 2].map(first), [0, 4, 8]);
    }
}
