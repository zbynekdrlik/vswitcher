//! Shows pictures on a screen, each of them at its next refresh.

use std::time::Duration;

use anyhow::{Context, bail};
use ash::vk;
use card_share::vulkan::{CardDevice, REQUIRED_EXTENSIONS};
use vs_feed::Offered;

use crate::screen::Screen;

/// How long the card or the screen may take for one picture. More means that it is in trouble.
const PATIENCE: Duration = Duration::from_secs(1);

/// What happens to the images of the screen.
#[cfg(not(test))]
const USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::TRANSFER_DST;
/// The tests read them too: `TRANSFER_SRC` and `TRANSFER_DST`.
#[cfg(test)]
const USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(0b11);

/// `VK_EXT_present_mode_fifo_latest_ready`, which `ash` does not know yet.
mod latest_ready {
    use std::ffi::CStr;

    use ash::vk;

    pub(super) const NAME: &CStr = c"VK_EXT_present_mode_fifo_latest_ready";
    pub(super) const MODE: vk::PresentModeKHR = vk::PresentModeKHR::from_raw(1_000_361_000);

    #[repr(C)]
    pub(super) struct Feature {
        s_type: vk::StructureType,
        p_next: *mut std::ffi::c_void,
        latest_ready: vk::Bool32,
    }

    impl Feature {
        pub(super) fn on() -> Self {
            Self {
                s_type: vk::StructureType::from_raw(1_000_361_000),
                p_next: std::ptr::null_mut(),
                latest_ready: vk::TRUE,
            }
        }
    }

    // SAFETY: it is laid out as the specification says, and it belongs to these.
    unsafe impl vk::ExtendsDeviceCreateInfo for Feature {}
}

/// Pictures go here. The one that was drawn last stays on the screen until the next one.
pub(crate) struct Stage {
    /// The image that is drawn next, when the screen has given one.
    free: Option<u32>,
    images: Vec<vk::Image>,
    size: vk::Extent2D,
    swapchain: vk::SwapchainKHR,
    swapchains: ash::khr::swapchain::Device,
    commands: vk::CommandBuffer,
    pool: vk::CommandPool,
    done: vk::Fence,
    queue: vk::Queue,
    family: u32,
    /// For pictures of the engine. `None` when the card cannot share them.
    sharing: Option<CardDevice>,
    device: ash::Device,
    screen: Screen,
}

impl Stage {
    /// Takes the screen over. It is black after this.
    pub(crate) fn new(screen: Screen) -> anyhow::Result<Self> {
        let instance = &screen.vulkan.instance;
        let surfaces = ash::khr::surface::Instance::new(&screen.vulkan.entry, instance);
        let (card, surface) = (screen.card, screen.surface);
        // SAFETY: the card and the surface are of this instance.
        let (families, extensions, formats, modes, can) = unsafe {
            (
                instance.get_physical_device_queue_family_properties(card),
                instance.enumerate_device_extension_properties(card)?,
                surfaces.get_physical_device_surface_formats(card, surface)?,
                surfaces.get_physical_device_surface_present_modes(card, surface)?,
                surfaces.get_physical_device_surface_capabilities(card, surface)?,
            )
        };
        let shows = |family: u32| {
            // SAFETY: as above, and the card has a family with this number.
            unsafe { surfaces.get_physical_device_surface_support(card, family, surface) }
        };
        let family = (0..)
            .zip(&families)
            .filter(|(_, family)| family.queue_flags.contains(vk::QueueFlags::GRAPHICS))
            .map(|(n, _)| n)
            .find(|n| shows(*n).unwrap_or(false))
            .context("the card cannot draw on this screen")?;
        let has = |name| {
            let mut all = extensions.iter().map(|e| e.extension_name_as_c_str());
            all.any(|found| found == Ok(name))
        };
        let can_share = REQUIRED_EXTENSIONS.into_iter().all(has);
        let has_latest = has(latest_ready::NAME);

        let mut wanted = vec![ash::khr::swapchain::NAME.as_ptr()];
        if can_share {
            wanted.extend(REQUIRED_EXTENSIONS.map(|name| name.as_ptr()));
        }
        let mut timeline = vk::PhysicalDeviceVulkan12Features::default().timeline_semaphore(true);
        let mut latest = latest_ready::Feature::on();
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(family)
            .queue_priorities(&[1.0])];
        let mut info = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queues)
            .push_next(&mut timeline);
        if has_latest {
            wanted.push(latest_ready::NAME.as_ptr());
            info = info.push_next(&mut latest);
        }
        let info = info.enabled_extension_names(&wanted);
        // SAFETY: the card has the family and the extensions, and with them their features. Every card with
        // Vulkan 1.2 counts with semaphores. `info` and what it points to live through the call.
        let device = unsafe { instance.create_device(card, &info, None)? };

        let mode = [latest_ready::MODE, vk::PresentModeKHR::MAILBOX]
            .into_iter()
            .filter(|mode| *mode != latest_ready::MODE || has_latest)
            .find(|mode| modes.contains(mode))
            // Every screen has this one.
            .unwrap_or(vk::PresentModeKHR::FIFO);
        // SAFETY: the family has a queue. The device was made with the extensions when `can_share`, and it
        // and the instance outlive the pictures: whoever takes `sharing` drops it before the stage.
        let (queue, sharing) = unsafe {
            let queue = device.get_device_queue(family, 0);
            let sharing = can_share.then(|| CardDevice::new(instance, card, &device));
            (queue, sharing.transpose())
        };
        let mut stage = Self {
            free: None,
            images: Vec::new(),
            size: screen.size,
            swapchain: vk::SwapchainKHR::null(),
            swapchains: ash::khr::swapchain::Device::new(instance, &device),
            commands: vk::CommandBuffer::null(),
            pool: vk::CommandPool::null(),
            done: vk::Fence::null(),
            queue,
            family,
            sharing: None,
            device,
            screen,
        };
        // From here on `drop` cleans up.
        stage.sharing = sharing?;
        stage.equip(&formats, &can, mode)?;
        stage.black()?;
        Ok(stage)
    }

    fn equip(
        &mut self,
        formats: &[vk::SurfaceFormatKHR],
        can: &vk::SurfaceCapabilitiesKHR,
        mode: vk::PresentModeKHR,
    ) -> anyhow::Result<()> {
        // The bytes of a picture are already what a screen wants, so nothing may convert them.
        let plain = [vk::Format::R8G8B8A8_UNORM, vk::Format::B8G8R8A8_UNORM];
        let format = (plain.iter())
            .find_map(|plain| formats.iter().find(|format| format.format == *plain))
            .context("the screen takes no plain picture")?;
        let most = match can.max_image_count {
            0 => u32::MAX,
            most => most,
        };
        let info = vk::SwapchainCreateInfoKHR::default()
            .surface(self.screen.surface)
            // One on the screen, one that waits for it, one to draw on.
            .min_image_count(can.min_image_count.max(3).min(most))
            .image_format(format.format)
            .image_color_space(format.color_space)
            .image_extent(self.size)
            .image_array_layers(1)
            .image_usage(USAGE)
            .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
            .pre_transform(can.current_transform)
            .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
            .present_mode(mode)
            .clipped(true);
        let pool = vk::CommandPoolCreateInfo::default()
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
            .queue_family_index(self.family);
        // SAFETY: the surface belongs to the device's instance and takes this format, mode and number of
        // images. All of it is made on this device, and the infos live through the calls.
        unsafe {
            self.swapchain = self.swapchains.create_swapchain(&info, None)?;
            self.images = self.swapchains.get_swapchain_images(self.swapchain)?;
            self.done = self.device.create_fence(&Default::default(), None)?;
            self.pool = self.device.create_command_pool(&pool, None)?;
            let info = vk::CommandBufferAllocateInfo::default()
                .command_pool(self.pool)
                .command_buffer_count(1);
            self.commands = self.device.allocate_command_buffers(&info)?[0];
        }
        Ok(())
    }

    /// What pictures of the engine are opened with. It has to be dropped before the stage.
    pub(crate) fn sharing(&self) -> Option<CardDevice> {
        self.sharing.clone()
    }

    /// Waits until there is something to draw on.
    pub(crate) fn prepare(&mut self) -> anyhow::Result<()> {
        if self.free.is_some() {
            return Ok(());
        }
        let patience = PATIENCE.as_nanos() as u64;
        // SAFETY: nobody uses the fence, and only this thread the swapchain.
        let (image, _) = unsafe {
            let next = &self.swapchains;
            next.acquire_next_image(self.swapchain, patience, vk::Semaphore::null(), self.done)?
        };
        self.wait()?;
        self.free = Some(image);
        Ok(())
    }

    /// Draws a picture of the engine. It is on the screen after [`present`](Self::present).
    pub(crate) fn draw(&mut self, offered: &Offered<'_>) -> anyhow::Result<()> {
        let planes = offered.pictures.planes(offered.picture);
        let from = planes.first().context("the picture is gone")?.image;
        let size = vk::Extent2D {
            width: offered.width,
            height: offered.height,
        };
        let (picture, family) = (offered.picture, self.family);
        let take = |commands| {
            // SAFETY: the commands are recorded for this family, outside of a pass.
            unsafe {
                offered.pictures.record_acquire(
                    commands,
                    picture,
                    family,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::AccessFlags::TRANSFER_READ,
                );
            }
        };
        // SAFETY: the image is `GENERAL` and has this size. The follower keeps it until this is done.
        unsafe { self.copy(from, size, take) }
    }

    pub(crate) fn black(&mut self) -> anyhow::Result<()> {
        self.draw_nothing()?;
        self.present()
    }

    fn draw_nothing(&mut self) -> anyhow::Result<()> {
        self.prepare()?;
        // SAFETY: there is no picture.
        unsafe { self.record(|_, _| {}) }
    }

    /// Draws `from` in the middle, as large as it fits.
    ///
    /// # Safety
    /// `from` is an image of this device with this size in the layout `GENERAL`, which can be read after the
    /// commands of `take`, and stays so until this comes back.
    unsafe fn copy(
        &mut self,
        from: vk::Image,
        size: vk::Extent2D,
        take: impl FnOnce(vk::CommandBuffer),
    ) -> anyhow::Result<()> {
        let layers = layers();
        let whole = vk::ImageBlit::default()
            .src_subresource(layers)
            .src_offsets([corner(0, 0, 0), corner(size.width, size.height, 1)])
            .dst_subresource(layers)
            .dst_offsets(fit(size, self.size));
        let device = self.device.clone();
        let draw = |commands, to| {
            take(commands);
            // SAFETY: the caller answers for `from`; `to` is ready to be drawn on. The places are inside.
            unsafe {
                device.cmd_blit_image(
                    commands,
                    from,
                    vk::ImageLayout::GENERAL,
                    to,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &[whole],
                    vk::Filter::LINEAR,
                );
            }
        };
        // SAFETY: the caller's contract.
        unsafe { self.record(draw) }
    }

    /// Makes the free image black, draws on it and waits until the card is done.
    ///
    /// # Safety
    /// What `draw` records is right for this device and the image, which is `TRANSFER_DST_OPTIMAL`.
    unsafe fn record(
        &mut self,
        draw: impl FnOnce(vk::CommandBuffer, vk::Image),
    ) -> anyhow::Result<()> {
        let free = self.free.context("there is nothing to draw on")?;
        let (commands, to) = (self.commands, self.images[free as usize]);
        let all = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .level_count(1)
            .layer_count(1);
        let ready = vk::ImageMemoryBarrier::default()
            .image(to)
            .subresource_range(all)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
        let between = vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
        let shown = ready
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::empty());
        let work = [commands];
        let work = [vk::SubmitInfo::default().command_buffers(&work)];
        let once = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        let transfer = vk::PipelineStageFlags::TRANSFER;
        let end = vk::PipelineStageFlags::BOTTOM_OF_PIPE;
        let none = vk::DependencyFlags::empty();
        // SAFETY: the card is done with the commands since the last `wait`, and the screen has given the image
        // away. The queue is used only here.
        unsafe {
            let device = &self.device;
            device.begin_command_buffer(commands, &once)?;
            device.cmd_pipeline_barrier(commands, transfer, transfer, none, &[], &[], &[ready]);
            device.cmd_clear_color_image(
                commands,
                to,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &vk::ClearColorValue {
                    float32: [0.0, 0.0, 0.0, 1.0],
                },
                &[all],
            );
            device.cmd_pipeline_barrier(commands, transfer, transfer, none, &[between], &[], &[]);
            draw(commands, to);
            device.cmd_pipeline_barrier(commands, transfer, end, none, &[], &[], &[shown]);
            device.end_command_buffer(commands)?;
            device.queue_submit(self.queue, &work, self.done)?;
        }
        self.wait()
    }

    /// Shows what was drawn last.
    pub(crate) fn present(&mut self) -> anyhow::Result<()> {
        let image = [self.free.take().context("nothing was drawn")?];
        let swapchain = [self.swapchain];
        let info = vk::PresentInfoKHR::default()
            .swapchains(&swapchain)
            .image_indices(&image);
        // SAFETY: the image was given by the screen, and the card is done with it: `record` has waited.
        unsafe { self.swapchains.queue_present(self.queue, &info)? };
        Ok(())
    }

    fn wait(&self) -> anyhow::Result<()> {
        let done = [self.done];
        // SAFETY: the fence is of this device and was given to one piece of work.
        unsafe {
            let waited = (self.device).wait_for_fences(&done, true, PATIENCE.as_nanos() as u64);
            if waited == Err(vk::Result::TIMEOUT) {
                bail!("the card does not answer");
            }
            waited?;
            self.device.reset_fences(&done)?;
        }
        Ok(())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        // SAFETY: after the wait the card uses none of it, and nobody else has it. What was not made is null.
        // When the card never ends its work, this does not come back, and systemd ends the process.
        unsafe {
            let _ = self.device.device_wait_idle();
            self.device.destroy_command_pool(self.pool, None);
            self.device.destroy_fence(self.done, None);
            self.swapchains.destroy_swapchain(self.swapchain, None);
            self.device.destroy_device(None);
        }
    }
}

fn layers() -> vk::ImageSubresourceLayers {
    vk::ImageSubresourceLayers::default()
        .aspect_mask(vk::ImageAspectFlags::COLOR)
        .layer_count(1)
}

fn corner(x: u32, y: u32, z: i32) -> vk::Offset3D {
    let (x, y) = (x as i32, y as i32);
    vk::Offset3D { x, y, z }
}

/// The place of a picture on a screen: in the middle, whole and in its own shape.
fn fit(picture: vk::Extent2D, screen: vk::Extent2D) -> [vk::Offset3D; 2] {
    let scaled = |a: u32, b: u32, c: u32| (u64::from(a) * u64::from(b) / u64::from(c)) as u32;
    let width = scaled(picture.width, screen.height, picture.height).min(screen.width);
    let height = scaled(picture.height, screen.width, picture.width).min(screen.height);
    let (x, y) = ((screen.width - width) / 2, (screen.height - height) / 2);
    [corner(x, y, 0), corner(x + width, y + height, 1)]
}

#[cfg(test)]
mod tests {
    use std::thread::sleep;
    use std::time::Instant;

    use super::*;

    /// An image of the engine, or a place where a picture is read.
    struct Held {
        image: vk::Image,
        buffer: vk::Buffer,
        bytes: *mut u8,
        memory: [vk::DeviceMemory; 2],
        size: vk::Extent2D,
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const BLACK: [u8; 4] = [0, 0, 0, 255];

    impl Stage {
        /// Memory that the processor sees too.
        fn held(&self, size: vk::Extent2D) -> Held {
            let device = &self.device;
            let instance = &self.screen.vulkan.instance;
            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(vk::Format::R8G8B8A8_UNORM)
                .extent(size.into())
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .usage(vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST);
            let bytes = u64::from(size.width * size.height * 4);
            let space = vk::BufferCreateInfo::default()
                .size(bytes)
                .usage(vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST);
            // SAFETY: everything is made on this device; the infos live through the calls.
            unsafe {
                let kinds = instance.get_physical_device_memory_properties(self.screen.card);
                let visible =
                    vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
                let get = |needs: vk::MemoryRequirements| {
                    let fits = |n: &u32| {
                        let kind = kinds.memory_types[*n as usize];
                        needs.memory_type_bits >> n & 1 == 1
                            && kind.property_flags.contains(visible)
                    };
                    let info = vk::MemoryAllocateInfo::default()
                        .allocation_size(needs.size)
                        .memory_type_index((0..kinds.memory_type_count).find(fits).unwrap());
                    device.allocate_memory(&info, None).unwrap()
                };
                let image = device.create_image(&info, None).unwrap();
                let for_image = get(device.get_image_memory_requirements(image));
                device.bind_image_memory(image, for_image, 0).unwrap();
                let buffer = device.create_buffer(&space, None).unwrap();
                let for_buffer = get(device.get_buffer_memory_requirements(buffer));
                device.bind_buffer_memory(buffer, for_buffer, 0).unwrap();
                let flags = vk::MemoryMapFlags::empty();
                let start = device.map_memory(for_buffer, 0, vk::WHOLE_SIZE, flags);
                Held {
                    image,
                    buffer,
                    bytes: start.unwrap().cast(),
                    memory: [for_image, for_buffer],
                    size,
                }
            }
        }

        fn let_go(&self, held: Held) {
            // SAFETY: it was made on this device and the card is done with it.
            unsafe {
                self.device.destroy_image(held.image, None);
                self.device.destroy_buffer(held.buffer, None);
                for memory in held.memory {
                    self.device.free_memory(memory, None);
                }
            }
        }

        /// Draws a picture whose left half is red and whose right half is blue.
        fn draw_halves(&mut self, width: u32, height: u32) {
            let held = self.held(vk::Extent2D { width, height });
            for n in 0..width * height {
                let color = if n % width < width / 2 { RED } else { BLUE };
                // SAFETY: the memory has four bytes for each of them.
                unsafe {
                    let place = held.bytes.add(n as usize * 4);
                    place.cast::<[u8; 4]>().write_unaligned(color);
                }
            }
            self.prepare().unwrap();
            let device = self.device.clone();
            let (image, buffer, size) = (held.image, held.buffer, held.size);
            let take = |commands| {
                let whole = [region(size)];
                let to = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
                // SAFETY: both have this size and are of this device.
                unsafe {
                    turn(&device, commands, image, vk::ImageLayout::UNDEFINED, to);
                    device.cmd_copy_buffer_to_image(commands, buffer, image, to, &whole);
                    turn(&device, commands, image, to, vk::ImageLayout::GENERAL);
                }
            };
            // SAFETY: `take` makes it ready, and it lives until the end.
            unsafe { self.copy(image, size, take).unwrap() };
            self.let_go(held);
        }

        /// The colour at each of these places of what was drawn last, before it is shown.
        fn colors<const N: usize>(&self, places: [(u32, u32); N]) -> [[u8; 4]; N] {
            let held = self.held(self.size);
            let image = self.images[self.free.unwrap() as usize];
            let shown = vk::ImageLayout::PRESENT_SRC_KHR;
            let from = vk::ImageLayout::TRANSFER_SRC_OPTIMAL;
            let work = [self.commands];
            let work = [vk::SubmitInfo::default().command_buffers(&work)];
            // SAFETY: the card is done with the commands and the image, which is ours until it is shown.
            unsafe {
                let (device, commands) = (&self.device, self.commands);
                (device.begin_command_buffer(commands, &Default::default())).unwrap();
                turn(device, commands, image, shown, from);
                let whole = [region(self.size)];
                device.cmd_copy_image_to_buffer(commands, image, from, held.buffer, &whole);
                turn(device, commands, image, from, shown);
                device.end_command_buffer(commands).unwrap();
                device.queue_submit(self.queue, &work, self.done).unwrap();
            }
            self.wait().unwrap();
            let colors = places.map(|(x, y)| {
                let place = (y * self.size.width + x) as usize * 4;
                // SAFETY: the place is inside of the picture.
                unsafe { held.bytes.add(place).cast::<[u8; 4]>().read_unaligned() }
            });
            self.let_go(held);
            colors
        }
    }

    fn region(size: vk::Extent2D) -> vk::BufferImageCopy {
        vk::BufferImageCopy::default()
            .image_subresource(layers())
            .image_extent(size.into())
    }

    /// # Safety
    /// The image is of this device and has the first layout.
    unsafe fn turn(
        device: &ash::Device,
        commands: vk::CommandBuffer,
        image: vk::Image,
        from: vk::ImageLayout,
        to: vk::ImageLayout,
    ) {
        let whole = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .level_count(1)
            .layer_count(1);
        let any = vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE;
        let turn = [vk::ImageMemoryBarrier::default()
            .image(image)
            .subresource_range(whole)
            .old_layout(from)
            .new_layout(to)
            .src_access_mask(any)
            .dst_access_mask(any)];
        let all = vk::PipelineStageFlags::ALL_COMMANDS;
        let none = vk::DependencyFlags::empty();
        // SAFETY: the caller's contract.
        unsafe { device.cmd_pipeline_barrier(commands, all, all, none, &[], &[], &turn) };
    }

    fn stage(width: u32, height: u32) -> Stage {
        Stage::new(Screen::pretended(width, height)).unwrap()
    }

    #[test]
    fn a_picture_fills_the_screen() {
        let mut stage = stage(192, 108);
        // Twice as large as the screen, and more pictures than the screen has images.
        for _ in 0..5 {
            stage.draw_halves(384, 216);
            let seen = stage.colors([(0, 0), (95, 107), (96, 0), (191, 107)]);
            assert_eq!(seen, [RED, RED, BLUE, BLUE]);
            stage.present().unwrap();
        }
    }

    #[test]
    fn a_picture_of_another_shape_is_whole_with_black_around_it() {
        // 16 : 9 on 16 : 10 has 5 lines above and 5 under it.
        let mut tall = stage(160, 100);
        tall.draw_halves(160, 90);
        let seen = tall.colors([(0, 4), (0, 5), (159, 94), (159, 95)]);
        assert_eq!(seen, [BLACK, RED, BLUE, BLACK]);
        // On 2 : 1 it has 10 columns on each side. Nothing of the last picture stays there.
        let mut wide = stage(200, 100);
        wide.draw_halves(200, 100);
        wide.draw_halves(320, 180);
        let seen = wide.colors([(10, 0), (11, 0), (187, 99), (188, 99)]);
        assert_eq!(seen, [BLACK, RED, BLUE, BLACK]);
    }

    #[test]
    fn it_is_black_when_there_is_nothing_to_show() {
        let mut stage = stage(64, 36);
        stage.draw_halves(64, 36);
        stage.draw_nothing().unwrap();
        assert_eq!(stage.colors([(0, 0), (63, 35)]), [BLACK; 2]);
        stage.present().unwrap();
        // Only what was drawn can be shown.
        stage.black().unwrap();
        stage.prepare().unwrap();
        stage.black().unwrap();
        assert!(stage.free.is_none(), "it is on the screen now");
    }

    /// Without a screen it is tried for ever, so nothing may stay behind. Each test is a process of its own.
    #[test]
    fn a_stage_that_ends_leaves_no_threads() {
        let threads = || std::fs::read_dir("/proc/self/task").unwrap().count();
        let before = threads();
        drop(stage(64, 36));
        let end = Instant::now() + Duration::from_secs(20);
        while threads() > before {
            assert!(Instant::now() < end, "{} are left", threads() - before);
            sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn what_was_not_drawn_is_not_shown() {
        let mut stage = stage(64, 36);
        assert!(stage.present().is_err());
        // Whoever draws twice shows the second picture.
        stage.draw_halves(64, 36);
        let free = stage.free;
        stage.draw_halves(64, 36);
        assert_eq!(stage.free, free);
    }

    #[test]
    fn a_picture_fits_in_the_middle() {
        let fit = |width, height, to: (u32, u32)| {
            let to = vk::Extent2D {
                width: to.0,
                height: to.1,
            };
            fit(vk::Extent2D { width, height }, to).map(|corner| (corner.x, corner.y, corner.z))
        };
        let full_hd = (1920, 1080);
        assert_eq!(fit(1920, 1080, full_hd), [(0, 0, 0), (1920, 1080, 1)]);
        assert_eq!(fit(2560, 1440, full_hd), [(0, 0, 0), (1920, 1080, 1)]);
        assert_eq!(fit(1920, 1080, (2560, 1600)), [(0, 80, 0), (2560, 1520, 1)]);
        assert_eq!(
            fit(1920, 1080, (3440, 1440)),
            [(440, 0, 0), (3000, 1440, 1)]
        );
        assert_eq!(fit(1080, 1920, full_hd), [(656, 0, 0), (1263, 1080, 1)]);
    }
}
