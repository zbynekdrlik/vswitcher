//! The card: finding it, its memory, handing it work, and letting go of it.

use std::cmp::Reverse;
use std::mem::ManuallyDrop;
use std::ptr::NonNull;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ash::vk;

use crate::{Error, Size};

/// Which card to open.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Choice {
    /// The fastest kind of card there is. Never a Vulkan that computes on the processor: without a card,
    /// [`cpu::mix`](crate::cpu::mix) is the faster way.
    #[default]
    Best,
    /// The card with this text in its name.
    Named(String),
    /// The Vulkan that computes on the processor (lavapipe). For the tests.
    Software,
}

impl Choice {
    /// How well a card fits, more is better. `None` when it does not.
    fn rank(&self, name: &str, kind: vk::PhysicalDeviceType) -> Option<u8> {
        match self {
            Self::Best => match kind {
                vk::PhysicalDeviceType::DISCRETE_GPU => Some(3),
                vk::PhysicalDeviceType::INTEGRATED_GPU => Some(2),
                vk::PhysicalDeviceType::VIRTUAL_GPU => Some(1),
                _ => None,
            },
            Self::Named(text) => name.contains(text.as_str()).then_some(1),
            Self::Software => (kind == vk::PhysicalDeviceType::CPU).then_some(1),
        }
    }
}

/// How long letting go of a card waits for its last work.
const PATIENCE: Duration = Duration::from_secs(1);

/// Work items of one group, as written in the shaders.
const GROUP: u32 = 64;

/// An open card. Everything made on it lives as long as it does.
pub(crate) struct Card {
    pub(crate) device: ash::Device,
    pub(crate) name: String,
    pub(crate) family: u32,
    pub(crate) clock: Option<Clock>,
    limits: vk::PhysicalDeviceLimits,
    memory: vk::PhysicalDeviceMemoryProperties,
    /// Counts the finished submissions.
    pub(crate) timeline: vk::Semaphore,
    queue: Mutex<Queue>,
    objects: Vec<Object>,
    // Outlives the device, or stays with it when the card hangs.
    instance: ManuallyDrop<Instance>,
}

pub(crate) struct Queue {
    pub(crate) handle: vk::Queue,
    /// The number of the last submission.
    pub(crate) submitted: u64,
}

/// What has to be destroyed before the device.
pub(crate) enum Object {
    Buffer(vk::Buffer),
    Memory(vk::DeviceMemory),
    Semaphore(vk::Semaphore),
    CommandPool(vk::CommandPool),
    QueryPool(vk::QueryPool),
    DescriptorPool(vk::DescriptorPool),
    DescriptorSetLayout(vk::DescriptorSetLayout),
    PipelineLayout(vk::PipelineLayout),
    Pipeline(vk::Pipeline),
}

/// Where a buffer lives.
#[derive(Clone, Copy)]
enum Place {
    Card,
    /// Ordinary memory with the processor's cache, which the card reads and writes over the bus.
    System,
}

impl Place {
    /// What the memory must have, and what it better does not have.
    fn flags(self) -> (vk::MemoryPropertyFlags, vk::MemoryPropertyFlags) {
        use vk::MemoryPropertyFlags as Flags;
        match self {
            Self::Card => (Flags::DEVICE_LOCAL, Flags::HOST_VISIBLE),
            // Coherent, so nothing has to be flushed. Every card in a PC has such memory.
            Self::System => (
                Flags::HOST_VISIBLE | Flags::HOST_CACHED | Flags::HOST_COHERENT,
                Flags::DEVICE_LOCAL,
            ),
        }
    }
}

struct Instance {
    handle: ash::Instance,
    // The library must stay loaded for as long as the instance is used.
    _entry: ash::Entry,
}

impl Instance {
    fn load() -> Result<Self, Error> {
        // SAFETY: loading runs the start code of the system's Vulkan loader, which is made for that.
        let entry = unsafe { ash::Entry::load()? };
        let app = vk::ApplicationInfo::default()
            .application_name(c"vswitcher")
            .api_version(vk::API_VERSION_1_3);
        let info = vk::InstanceCreateInfo::default().application_info(&app);
        // SAFETY: `info` and what it points to live through the call. The instance is destroyed once, in
        // `drop`, before the entry.
        let handle = unsafe { entry.create_instance(&info, None)? };
        Ok(Self {
            handle,
            _entry: entry,
        })
    }

    /// The best card for the choice, and the queue family to use on it.
    fn find(&self, choice: &Choice) -> Result<Found, Error> {
        // SAFETY: the instance is alive.
        let cards = unsafe { self.handle.enumerate_physical_devices()? };
        let mut names = Vec::new();
        cards
            .into_iter()
            .filter_map(|card| {
                // SAFETY: the card comes from this instance.
                let (properties, families) = unsafe {
                    (
                        self.handle.get_physical_device_properties(card),
                        self.handle
                            .get_physical_device_queue_family_properties(card),
                    )
                };
                let name = properties
                    .device_name_as_c_str()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                names.push(name.clone());
                let rank = choice.rank(&name, properties.device_type)?;
                let family = compute_family(properties.api_version, &families)?;
                let clock = Clock::new(
                    families[family].timestamp_valid_bits,
                    properties.limits.timestamp_period,
                );
                Some((
                    rank,
                    Found {
                        card,
                        name,
                        family: family as u32,
                        clock,
                        limits: properties.limits,
                    },
                ))
            })
            // The first of equals.
            .min_by_key(|(rank, _)| Reverse(*rank))
            .map(|(_, found)| found)
            .ok_or_else(|| Error::NoCard {
                choice: choice.clone(),
                found: names,
            })
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: `Card` destroys its device first, and nothing else uses the instance.
        unsafe { self.handle.destroy_instance(None) };
    }
}

struct Found {
    card: vk::PhysicalDevice,
    name: String,
    family: u32,
    clock: Option<Clock>,
    limits: vk::PhysicalDeviceLimits,
}

impl Card {
    pub(crate) fn open(choice: &Choice) -> Result<Self, Error> {
        let instance = Instance::load()?;
        let found = instance.find(choice)?;

        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(found.family)
            .queue_priorities(&[1.0])];
        // Every card with Vulkan 1.3 has these two.
        let mut features12 = vk::PhysicalDeviceVulkan12Features::default().timeline_semaphore(true);
        let mut features13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
        let info = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queues)
            .push_next(&mut features12)
            .push_next(&mut features13);
        // SAFETY: the card and the family come from this instance, and `info` lives through the call.
        let (memory, device) = unsafe {
            let handle = &instance.handle;
            (
                handle.get_physical_device_memory_properties(found.card),
                handle.create_device(found.card, &info, None)?,
            )
        };
        // SAFETY: the family was asked for with one queue.
        let queue = unsafe { device.get_device_queue(found.family, 0) };
        let timeline = timeline(&device).inspect_err(|_| {
            // SAFETY: nothing else was made on the device, and nobody uses it after this.
            unsafe { device.destroy_device(None) };
        })?;

        tracing::info!(card = found.name, "the card is open");
        Ok(Self {
            device,
            name: found.name,
            family: found.family,
            clock: found.clock,
            limits: found.limits,
            memory,
            timeline,
            queue: Mutex::new(Queue {
                handle: queue,
                submitted: 0,
            }),
            objects: vec![Object::Semaphore(timeline)],
            instance: ManuallyDrop::new(instance),
        })
    }

    /// Hands over something made on this card, to be destroyed with it.
    pub(crate) fn keep(&mut self, object: Object) {
        self.objects.push(object);
    }

    /// Whether the shaders can work on pictures of this size.
    pub(crate) fn check(&self, size: Size) -> Result<(), Error> {
        if usable(size, &self.limits) {
            Ok(())
        } else {
            Err(Error::UnusableSize(size))
        }
    }

    /// Memory of the card itself.
    pub(crate) fn card_buffer(
        &mut self,
        bytes: usize,
        usage: vk::BufferUsageFlags,
    ) -> Result<vk::Buffer, Error> {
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
        // stays mapped until it is freed with the card.
        let start = unsafe {
            self.device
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
        let buffer = unsafe { self.device.create_buffer(&info, None)? };
        self.keep(Object::Buffer(buffer));

        // SAFETY: the buffer was made on this device.
        let needs = unsafe { self.device.get_buffer_memory_requirements(buffer) };
        let kind = memory_type(
            self.memory.memory_types_as_slice(),
            needs.memory_type_bits,
            place,
        )
        .ok_or(Error::NoMemoryType)?;
        let info = vk::MemoryAllocateInfo::default()
            .allocation_size(needs.size)
            .memory_type_index(kind);
        // SAFETY: `info` lives through the call.
        let memory = unsafe { self.device.allocate_memory(&info, None)? };
        self.keep(Object::Memory(memory));
        // SAFETY: the memory was made for this buffer, which has none yet.
        unsafe { self.device.bind_buffer_memory(buffer, memory, 0)? };
        Ok((buffer, memory))
    }

    /// Hands recorded commands to the card and gives the number of the submission.
    ///
    /// # Safety
    ///
    /// The commands are recorded completely and not on the card already, and everything they use stays
    /// untouched until the submission is done.
    pub(crate) unsafe fn submit(&self, commands: vk::CommandBuffer) -> Result<u64, Error> {
        let mut queue = self.queue();
        let number = queue.submitted + 1;
        let commands = [vk::CommandBufferSubmitInfo::default().command_buffer(commands)];
        let signal = [vk::SemaphoreSubmitInfo::default()
            .semaphore(self.timeline)
            .value(number)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
        let info = vk::SubmitInfo2::default()
            .command_buffer_infos(&commands)
            .signal_semaphore_infos(&signal);
        // SAFETY: the lock keeps other threads off the queue, and the number is higher than all before.
        // The caller answers for the commands.
        unsafe {
            self.device
                .queue_submit2(queue.handle, &[info], vk::Fence::null())?;
        }
        queue.submitted = number;
        Ok(number)
    }

    pub(crate) fn is_done(&self, submission: u64) -> Result<bool, Error> {
        // SAFETY: the semaphore lives as long as the card.
        let done = unsafe { self.device.get_semaphore_counter_value(self.timeline)? };
        Ok(done >= submission)
    }

    /// Waits until a submission is done. False when the time ran out first.
    pub(crate) fn wait(&self, submission: u64, timeout: Duration) -> Result<bool, Error> {
        let (semaphores, values) = ([self.timeline], [submission]);
        let info = vk::SemaphoreWaitInfo::default()
            .semaphores(&semaphores)
            .values(&values);
        let timeout = u64::try_from(timeout.as_nanos()).unwrap_or(u64::MAX);
        // SAFETY: the semaphore lives as long as the card, and `info` through the call.
        match unsafe { self.device.wait_semaphores(&info, timeout) } {
            Ok(()) => Ok(true),
            Err(vk::Result::TIMEOUT) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    /// Whether the card finishes all its work within `patience`. What a lost card was doing counts as
    /// done.
    pub(crate) fn finished(&self, patience: Duration) -> bool {
        let last = self.queue().submitted;
        matches!(self.wait(last, patience), Ok(true) | Err(Error::Lost))
    }

    pub(crate) fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        if !self.finished(PATIENCE) {
            // Destroying what the card may still use is not allowed, and waiting longer would hold up the
            // one who lets go.
            tracing::error!(card = self.name, "the card hangs, its memory stays taken");
            return;
        }
        // SAFETY: the card is done with everything, and nobody else has the objects. They go in the
        // opposite order of their making, then the device, then the instance, each once.
        unsafe {
            while let Some(object) = self.objects.pop() {
                object.destroy(&self.device);
            }
            self.device.destroy_device(None);
            ManuallyDrop::drop(&mut self.instance);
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
                Self::Semaphore(it) => device.destroy_semaphore(it, None),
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

/// A piece of memory that the card sees too. Nobody else has the same piece.
pub(crate) struct Mapped {
    start: NonNull<u8>,
    len: usize,
}

// SAFETY: the memory belongs to the process, not to a thread, and only this value leads to it.
unsafe impl Send for Mapped {}

impl Mapped {
    /// Cuts the memory into pieces of the same length.
    ///
    /// # Safety
    ///
    /// The card this belongs to is open and does not touch this memory yet.
    pub(crate) unsafe fn pieces(mut self, len: usize) -> Vec<Self> {
        // SAFETY: the caller answers for it.
        let bytes = unsafe { self.bytes_mut() };
        bytes
            .chunks_exact_mut(len)
            .map(|piece| Self {
                start: NonNull::from(piece).cast(),
                len,
            })
            .collect()
    }

    /// # Safety
    ///
    /// The card this belongs to is open and does not write here while the bytes are borrowed.
    pub(crate) unsafe fn bytes(&self) -> &[u8] {
        // SAFETY: the memory is mapped for as long as the card is open; the caller answers for the rest.
        unsafe { std::slice::from_raw_parts(self.start.as_ptr(), self.len) }
    }

    /// # Safety
    ///
    /// The card this belongs to is open and does not touch this memory while the bytes are borrowed.
    pub(crate) unsafe fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as in `bytes`, and `&mut self` keeps other borrows away.
        unsafe { std::slice::from_raw_parts_mut(self.start.as_ptr(), self.len) }
    }
}

/// Reads the card's time stamps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Clock {
    /// The bits of a time stamp that count.
    mask: u64,
    nanoseconds: f64,
}

impl Clock {
    /// `None` when the queue has no time stamps.
    fn new(valid_bits: u32, nanoseconds: f32) -> Option<Self> {
        let unused = 64_u32.checked_sub(valid_bits)?;
        Some(Self {
            mask: u64::MAX.checked_shr(unused)?,
            nanoseconds: f64::from(nanoseconds),
        })
    }

    /// The time between two stamps, also when the count started again from 0 in between.
    pub(crate) fn between(self, from: u64, to: u64) -> Duration {
        let ticks = to.wrapping_sub(from) & self.mask;
        Duration::from_nanos((ticks as f64 * self.nanoseconds) as u64)
    }
}

/// A semaphore that counts from 0.
pub(crate) fn timeline(device: &ash::Device) -> Result<vk::Semaphore, Error> {
    let mut kind = vk::SemaphoreTypeCreateInfo::default()
        .semaphore_type(vk::SemaphoreType::TIMELINE)
        .initial_value(0);
    let info = vk::SemaphoreCreateInfo::default().push_next(&mut kind);
    // SAFETY: `info` lives through the call.
    Ok(unsafe { device.create_semaphore(&info, None)? })
}

/// The number of work groups for a picture: every item does four bytes.
pub(crate) fn groups(size: Size) -> u32 {
    (size.bytes() as u64).div_ceil(4 * u64::from(GROUP)) as u32
}

fn usable(size: Size, limits: &vk::PhysicalDeviceLimits) -> bool {
    let bytes = size.bytes() as u64;
    bytes > 0
        && size.width.is_multiple_of(2)
        && bytes <= u64::from(limits.max_storage_buffer_range)
        && groups(size) <= limits.max_compute_work_group_count[0]
}

/// The queue family for a card, `None` when the card cannot do what is needed. A family that only computes
/// comes first: it does not share its time with drawing.
fn compute_family(version: u32, families: &[vk::QueueFamilyProperties]) -> Option<usize> {
    if version < vk::API_VERSION_1_3 {
        return None;
    }
    let with = |wanted, unwanted| {
        families.iter().position(|family| {
            family.queue_flags.contains(wanted) && !family.queue_flags.intersects(unwanted)
        })
    };
    with(vk::QueueFlags::COMPUTE, vk::QueueFlags::GRAPHICS)
        .or_else(|| with(vk::QueueFlags::COMPUTE, vk::QueueFlags::empty()))
}

fn memory_type(types: &[vk::MemoryType], allowed: u32, place: Place) -> Option<u32> {
    let (wanted, unwanted) = place.flags();
    let with = |unwanted| {
        types.iter().enumerate().position(|(i, memory)| {
            allowed & (1 << i) != 0
                && memory.property_flags.contains(wanted)
                && !memory.property_flags.intersects(unwanted)
        })
    };
    with(unwanted)
        .or_else(|| with(vk::MemoryPropertyFlags::empty()))
        .map(|i| i as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_card_is_a_real_one() {
        let rank = |kind| Choice::Best.rank("card", kind);
        let discrete = rank(vk::PhysicalDeviceType::DISCRETE_GPU);
        let integrated = rank(vk::PhysicalDeviceType::INTEGRATED_GPU);
        let virtual_one = rank(vk::PhysicalDeviceType::VIRTUAL_GPU);
        assert!(discrete > integrated && integrated > virtual_one && virtual_one.is_some());
        assert_eq!(rank(vk::PhysicalDeviceType::CPU), None);
    }

    #[test]
    fn a_card_is_chosen_by_name_or_kind() {
        let named = Choice::Named("RTX 5050".into());
        let kind = vk::PhysicalDeviceType::DISCRETE_GPU;
        assert!(named.rank("NVIDIA GeForce RTX 5050", kind).is_some());
        assert!(named.rank("NVIDIA GeForce RTX 2070", kind).is_none());
        assert!(Choice::Software.rank("card", kind).is_none());
        assert!(
            Choice::Software
                .rank("llvmpipe", vk::PhysicalDeviceType::CPU)
                .is_some()
        );
    }

    #[test]
    fn a_family_that_only_computes_comes_first() {
        let family = |flags| vk::QueueFamilyProperties::default().queue_flags(flags);
        let (graphics, compute) = (vk::QueueFlags::GRAPHICS, vk::QueueFlags::COMPUTE);
        let transfer = vk::QueueFlags::TRANSFER;

        let all = [
            family(graphics | compute),
            family(transfer),
            family(compute),
        ];
        let version = vk::API_VERSION_1_3;
        assert_eq!(compute_family(version, &all), Some(2));
        assert_eq!(compute_family(version, &all[..2]), Some(0));
        assert_eq!(compute_family(version, &all[1..2]), None);
        assert_eq!(
            compute_family(vk::make_api_version(0, 1, 4, 0), &all),
            Some(2)
        );
        assert_eq!(compute_family(vk::API_VERSION_1_2, &all), None);
    }

    #[test]
    fn pictures_wait_in_system_memory() {
        use vk::MemoryPropertyFlags as Flags;
        let system = Flags::HOST_VISIBLE | Flags::HOST_COHERENT | Flags::HOST_CACHED;
        let kind = |flags| vk::MemoryType::default().property_flags(flags);
        let types = [
            kind(Flags::DEVICE_LOCAL | system),
            kind(Flags::HOST_VISIBLE | Flags::HOST_COHERENT),
            kind(Flags::DEVICE_LOCAL),
            kind(system),
        ];
        assert_eq!(memory_type(&types, 0b1111, Place::System), Some(3));
        assert_eq!(memory_type(&types, 0b1111, Place::Card), Some(2));
        // The only memory there is, as on lavapipe.
        assert_eq!(memory_type(&types, 0b0001, Place::System), Some(0));
        assert_eq!(memory_type(&types, 0b0001, Place::Card), Some(0));
        assert_eq!(memory_type(&types, 0b0010, Place::System), None);
    }

    #[test]
    fn time_stamps_become_times() {
        assert_eq!(Clock::new(0, 1.0), None);
        let clock = Clock::new(64, 2.0).unwrap();
        assert_eq!(clock.between(1_000, 1_500), Duration::from_micros(1));
        // A count of 36 bits that started again.
        let short = Clock::new(36, 1.0).unwrap();
        assert_eq!(short.between((1 << 36) - 10, 20), Duration::from_nanos(30));
    }

    #[test]
    fn a_size_must_fit_the_card() {
        let limits = vk::PhysicalDeviceLimits {
            max_storage_buffer_range: 1 << 20,
            max_compute_work_group_count: [100, 1, 1],
            ..Default::default()
        };
        let usable = |width, height| usable(Size { width, height }, &limits);
        // 100 groups of 64 items with four bytes each.
        assert!(usable(128, 100));
        assert!(!usable(128, 101));
        assert!(usable(2, 1));
        assert!(!usable(127, 100));
        assert!(!usable(0, 100));
        assert!(!usable(100, 0));
        assert!(!usable(u32::MAX - 1, u32::MAX));

        let limits = vk::PhysicalDeviceLimits {
            max_storage_buffer_range: 200,
            ..limits
        };
        let usable = |width, height| super::usable(Size { width, height }, &limits);
        assert!(usable(100, 1));
        assert!(!usable(102, 1));
    }
}
