//! What is made on a card: memory, commands, shaders.

use std::ptr::NonNull;
use std::sync::Arc;

use ash::vk;

use crate::Error;
use crate::card::{Card, Mapped, Place, memory_type};

/// Makes things on a card and destroys them, all together, when it is dropped. Whoever hands the card work
/// with them waits for the end of it first.
pub(crate) struct Kit {
    pub(crate) card: Arc<Card>,
    objects: Vec<Object>,
}

/// What has to be destroyed before the device.
pub(crate) enum Object {
    Buffer(vk::Buffer),
    Memory(vk::DeviceMemory),
    CommandPool(vk::CommandPool),
    QueryPool(vk::QueryPool),
    DescriptorPool(vk::DescriptorPool),
    DescriptorSetLayout(vk::DescriptorSetLayout),
    PipelineLayout(vk::PipelineLayout),
    Pipeline(vk::Pipeline),
}

impl Kit {
    pub(crate) fn new(card: &Arc<Card>) -> Self {
        Self {
            card: Arc::clone(card),
            objects: Vec::new(),
        }
    }

    /// Takes over everything made so far and leaves an empty kit behind.
    pub(crate) fn take(&mut self) -> Self {
        let empty = Self::new(&self.card);
        std::mem::replace(self, empty)
    }

    /// How many things were made with it.
    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.objects.len()
    }

    /// Hands over something made on this card, to be destroyed with the kit.
    pub(crate) fn keep(&mut self, object: Object) {
        self.objects.push(object);
    }

    /// Memory of the card itself.
    pub(crate) fn card_buffer(
        &mut self,
        bytes: usize,
        usage: vk::BufferUsageFlags,
    ) -> Result<vk::Buffer, Error> {
        // Vulkan forbids it, but no driver says so.
        debug_assert!(!usage.is_empty(), "a buffer for nothing");
        let (buffer, _) = self.buffer(bytes, usage, Place::Card)?;
        Ok(buffer)
    }

    /// Memory that the processor and the card both see.
    pub(crate) fn system_buffer(
        &mut self,
        bytes: usize,
        usage: vk::BufferUsageFlags,
    ) -> Result<(vk::Buffer, Mapped), Error> {
        let (buffer, memory) = self.buffer(bytes, usage, Place::System)?;
        // SAFETY: the memory is visible to the processor, at least `bytes` long and not mapped yet. It
        // stays mapped until it is freed with the kit.
        let start = unsafe {
            self.card
                .device
                .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())?
        };
        let start = NonNull::new(start.cast()).ok_or(vk::Result::ERROR_MEMORY_MAP_FAILED)?;
        Ok((buffer, Mapped { start, len: bytes }))
    }

    fn buffer(
        &mut self,
        bytes: usize,
        usage: vk::BufferUsageFlags,
        place: Place,
    ) -> Result<(vk::Buffer, vk::DeviceMemory), Error> {
        let info = vk::BufferCreateInfo::default()
            .size(bytes as u64)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: `info` lives through the call.
        let buffer = unsafe { self.card.device.create_buffer(&info, None)? };
        self.keep(Object::Buffer(buffer));

        let device = &self.card.device;
        // SAFETY: the buffer was made on this device.
        let needs = unsafe { device.get_buffer_memory_requirements(buffer) };
        let kind = memory_type(
            self.card.memory.memory_types_as_slice(),
            needs.memory_type_bits,
            place,
        )
        .ok_or(Error::NoMemoryType)?;
        let info = vk::MemoryAllocateInfo::default()
            .allocation_size(needs.size)
            .memory_type_index(kind);
        // SAFETY: `info` lives through the call.
        let memory = unsafe { device.allocate_memory(&info, None)? };
        // SAFETY: the memory was made for this buffer, which has none yet.
        let bound = unsafe { device.bind_buffer_memory(buffer, memory, 0) };
        self.keep(Object::Memory(memory));
        bound?;
        Ok((buffer, memory))
    }

    /// Commands for `count` pieces of work at once. They belong to one thread at a time.
    pub(crate) fn command_buffers(
        &mut self,
        count: usize,
    ) -> Result<Vec<vk::CommandBuffer>, Error> {
        let info = vk::CommandPoolCreateInfo::default()
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
            .queue_family_index(self.card.family);
        // SAFETY: `info` lives through the call.
        let pool = unsafe { self.card.device.create_command_pool(&info, None)? };
        self.keep(Object::CommandPool(pool));
        let info = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(count as u32);
        // SAFETY: as above; nobody else has the pool.
        Ok(unsafe { self.card.device.allocate_command_buffers(&info)? })
    }

    /// `None` when the card has no time stamps.
    pub(crate) fn stamp_pool(&mut self, stamps: usize) -> Result<Option<vk::QueryPool>, Error> {
        if self.card.clock.is_none() {
            return Ok(None);
        }
        let info = vk::QueryPoolCreateInfo::default()
            .query_type(vk::QueryType::TIMESTAMP)
            .query_count(stamps as u32);
        // SAFETY: `info` lives through the call.
        let pool = unsafe { self.card.device.create_query_pool(&info, None)? };
        self.keep(Object::QueryPool(pool));
        Ok(Some(pool))
    }
}

impl Drop for Kit {
    fn drop(&mut self) {
        // The opposite order of their making.
        while let Some(object) = self.objects.pop() {
            // SAFETY: the objects were made on this device, nobody else has them, and the work with them has
            // ended.
            unsafe { object.destroy(&self.card.device) };
        }
    }
}

impl Object {
    /// # Safety
    ///
    /// The object was made on this device, the card does not use it, and nobody will again.
    unsafe fn destroy(self, device: &ash::Device) {
        // SAFETY: the caller answers for it.
        unsafe {
            match self {
                Self::Buffer(it) => device.destroy_buffer(it, None),
                Self::Memory(it) => device.free_memory(it, None),
                Self::CommandPool(it) => device.destroy_command_pool(it, None),
                Self::QueryPool(it) => device.destroy_query_pool(it, None),
                Self::DescriptorPool(it) => device.destroy_descriptor_pool(it, None),
                Self::DescriptorSetLayout(it) => device.destroy_descriptor_set_layout(it, None),
                Self::PipelineLayout(it) => device.destroy_pipeline_layout(it, None),
                Self::Pipeline(it) => device.destroy_pipeline(it, None),
            }
        }
    }
}
