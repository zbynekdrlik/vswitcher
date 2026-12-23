use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use ash::vk;
use card_share::vulkan::{CardPictures, Plane, shapes};
use card_share::{Picture, PixelFormat, ShareSpec};

use super::device::Device;

/// How long the card may take for a copy. It is for a card that hangs.
const PATIENCE: Duration = Duration::from_secs(1);
/// One that is shown, one that the encoder still reads, and one for the next picture.
const SHOTS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Size {
    pub width: u32,
    pub height: u32,
}

/// Copies of the engine's pictures. The engine draws over its own after a while, and one of them may be needed
/// again.
pub(super) struct Shots {
    shots: Vec<Shot>,
    /// The one that was encoded last.
    current: usize,
    size: Size,
    commands: vk::CommandBuffer,
    pool: vk::CommandPool,
    done: vk::Fence,
    /// The card has a copy that was not waited for to its end.
    is_handed: bool,
    memory: Vec<vk::DeviceMemory>,
    device: Arc<Device>,
}

pub(super) struct Shot {
    pub planes: Vec<Plane>,
    /// What the time line of the encoder says when it has read the shot.
    pub read: u64,
}

impl Shots {
    pub fn new(device: &Arc<Device>, size: Size) -> anyhow::Result<Self> {
        let on = &device.vulkan.device;
        // SAFETY: the infos live through the calls, and what is made belongs to this alone.
        let (pool, done) = unsafe {
            let info = vk::CommandPoolCreateInfo::default()
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
                .queue_family_index(device.family);
            (
                on.create_command_pool(&info, None)?,
                on.create_fence(&vk::FenceCreateInfo::default(), None)?,
            )
        };
        // From here on its drop puts away whatever is there.
        let mut shots = Self {
            shots: Vec::new(),
            current: 0,
            size,
            commands: vk::CommandBuffer::null(),
            pool,
            done,
            is_handed: false,
            memory: Vec::new(),
            device: Arc::clone(device),
        };
        let info = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .command_buffer_count(1);
        // SAFETY: the pool is this device's and nobody else has it.
        shots.commands = unsafe { on.allocate_command_buffers(&info)? }[0];
        for _ in 0..SHOTS {
            shots.shots.push(Shot {
                planes: Vec::new(),
                read: 0,
            });
            shots.fill_last()?;
        }
        Ok(shots)
    }

    /// Makes the images of the last shot.
    fn fill_last(&mut self) -> anyhow::Result<()> {
        let on = &self.device.vulkan;
        let spec = ShareSpec {
            width: self.size.width,
            height: self.size.height,
            format: PixelFormat::Yuv422,
            slots: SHOTS,
        };
        for shape in shapes(&spec)? {
            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(shape.format)
                .extent(shape.extent.into())
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC);
            // SAFETY: `info` lives through the call, and formats of one and two bytes can be copied everywhere.
            let image = unsafe { on.device.create_image(&info, None)? };
            let shot = self.shots.last_mut().context("no shot")?;
            shot.planes.push(Plane {
                image,
                format: shape.format,
                extent: shape.extent,
            });
            // SAFETY: the image and the card are of this device and instance.
            let (needs, kinds) = unsafe {
                let instance = &on.instance.vulkan;
                (
                    on.device.get_image_memory_requirements(image),
                    instance.get_physical_device_memory_properties(on.physical),
                )
            };
            let kinds = kinds.memory_types_as_slice().iter().zip(0..);
            let on_card = vk::MemoryPropertyFlags::DEVICE_LOCAL;
            let mut fitting = kinds.filter(|(kind, n)| {
                needs.memory_type_bits & 1 << n != 0 && kind.property_flags.contains(on_card)
            });
            let (_, kind) = fitting.next().context("no memory for a picture")?;
            let info = vk::MemoryAllocateInfo::default()
                .allocation_size(needs.size)
                .memory_type_index(kind);
            // SAFETY: the memory is of a kind that the image can have and of its size, and only for it.
            unsafe {
                let memory = on.device.allocate_memory(&info, None)?;
                self.memory.push(memory);
                on.device.bind_image_memory(image, memory, 0)?;
            }
        }
        Ok(())
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// The shot that is encoded now, and again when nothing newer comes.
    pub fn current(&mut self) -> &mut Shot {
        &mut self.shots[self.current]
    }

    /// The one that the next picture is copied to.
    pub fn next(&self) -> &Shot {
        &self.shots[(self.current + 1) % SHOTS]
    }

    /// What the time line of the encoder says when it has read all of them.
    pub fn last_read(&self) -> u64 {
        self.shots.iter().map(|shot| shot.read).max().unwrap_or(0)
    }

    /// Whether the card still works on the last copy.
    pub fn is_copying(&self) -> bool {
        self.is_handed && {
            // SAFETY: the fence is this device's and lives as long as this.
            let state = unsafe { self.device.vulkan.device.get_fence_status(self.done) };
            matches!(state, Ok(false))
        }
    }

    /// Makes the picture that was copied last the current one.
    pub fn turn(&mut self) {
        self.current = (self.current + 1) % SHOTS;
    }

    /// Copies a picture of the engine to the next shot, which nobody reads any more. After an error the card may
    /// still work on it.
    pub fn copy(&mut self, pictures: &CardPictures, picture: &Picture) -> anyhow::Result<()> {
        let on = &self.device.vulkan.device;
        let commands = self.commands;
        let from = pictures.planes(picture);
        let to = &self.shots[(self.current + 1) % SHOTS].planes;
        let new: Vec<_> = to.iter().map(|plane| fill(plane.image)).collect();
        let once = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: the last work with the commands and the fence is over, because this waits for it below. The
        // images are of this device. Those of the engine have the size and the formats of the shot, which was
        // seen when they were opened, and are in `GENERAL` once they are taken over. The caller keeps
        // everything until the copy is done.
        unsafe {
            on.begin_command_buffer(commands, &once)?;
            pictures.record_acquire(
                commands,
                picture,
                self.device.family,
                vk::PipelineStageFlags::TRANSFER,
                vk::AccessFlags::TRANSFER_READ,
            );
            on.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &new,
            );
            for (from, to) in from.iter().zip(to) {
                on.cmd_copy_image(
                    commands,
                    from.image,
                    vk::ImageLayout::GENERAL,
                    to.image,
                    vk::ImageLayout::GENERAL,
                    &[whole(to.extent)],
                );
            }
            on.end_command_buffer(commands)?;
            let commands = [commands];
            let work = vk::SubmitInfo::default().command_buffers(&commands);
            on.queue_submit(self.device.queue, &[work], self.done)?;
            self.is_handed = true;
            on.wait_for_fences(&[self.done], true, PATIENCE.as_nanos() as u64)
                .context("the card does not copy")?;
            on.reset_fences(&[self.done])?;
        }
        self.is_handed = false;
        Ok(())
    }
}

impl Drop for Shots {
    fn drop(&mut self) {
        let on = &self.device.vulkan.device;
        let planes = self.shots.iter().flat_map(|shot| &shot.planes);
        // SAFETY: all of it is this shot's alone. The copies are over, and so is the encoder: `Works` drops it
        // before.
        unsafe {
            planes.for_each(|plane| on.destroy_image(plane.image, None));
            for memory in &self.memory {
                on.free_memory(*memory, None);
            }
            on.destroy_fence(self.done, None);
            on.destroy_command_pool(self.pool, None);
        }
    }
}

/// Makes an image ready to be written to. What was in it goes.
fn fill(image: vk::Image) -> vk::ImageMemoryBarrier<'static> {
    vk::ImageMemoryBarrier::default()
        .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
        .old_layout(vk::ImageLayout::UNDEFINED)
        .new_layout(vk::ImageLayout::GENERAL)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(Plane::RANGE)
}

fn whole(extent: vk::Extent2D) -> vk::ImageCopy {
    let layers = vk::ImageSubresourceLayers::default()
        .aspect_mask(vk::ImageAspectFlags::COLOR)
        .layer_count(1);
    vk::ImageCopy::default()
        .src_subresource(layers)
        .dst_subresource(layers)
        .extent(extent.into())
}
