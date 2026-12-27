//! The card: finding it, its memory, handing it work, and letting go of it.

use std::cmp::Reverse;
use std::ffi::CStr;
use std::mem::ManuallyDrop;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ash::vk;
use card_share::vulkan::{CardDevice, DMA_BUF_EXTENSIONS, REQUIRED_EXTENSIONS};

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

/// What a card is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// To mix pictures and to share them, if it can.
    Mixing,
    /// To pass on pictures of another program, also those that lie on the card already.
    Passing,
}

/// Work items of one group, as written in the shaders.
const GROUP: u32 = 64;

/// The kinds of work on the card. None waits for another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Work {
    Program,
    /// What is done to the pictures of the cameras before anybody has them. The cameras wait for it.
    Cameras,
    /// What will lie over the pictures of a later program.
    Layers,
    /// The pictures for people. The card does them when the others leave it time.
    Views,
    /// The pictures for a recorder. They may be late.
    Takes,
}

/// An open card. What is made on it is in a [`Kit`](crate::kit::Kit).
pub(crate) struct Card {
    pub(crate) device: ash::Device,
    pub(crate) name: String,
    pub(crate) family: u32,
    pub(crate) clock: Option<Clock>,
    limits: vk::PhysicalDeviceLimits,
    pub(crate) memory: vk::PhysicalDeviceMemoryProperties,
    program: Lane,
    cameras: Lane,
    layers: Lane,
    views: Lane,
    takes: Lane,
    /// For pictures that other programs see. `None` when the card cannot share them.
    pub(crate) sharing: Option<CardDevice>,
    /// Whether it opens pictures that another program has on the card (DMA-BUF).
    pub(crate) opens: bool,
    // Outlives the device.
    instance: ManuallyDrop<Instance>,
}

/// One kind of work: where it is handed to the card, and how far the card is with it.
pub(crate) struct Lane {
    /// Lanes share the last one when the card has fewer.
    pub(crate) queue: Arc<Mutex<vk::Queue>>,
    /// Counts the finished submissions.
    pub(crate) timeline: vk::Semaphore,
    /// The number of the last submission.
    pub(crate) submitted: Mutex<u64>,
}

/// Where a buffer lives.
#[derive(Clone, Copy)]
pub(crate) enum Place {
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
    fn find(&self, choice: &Choice, purpose: Purpose) -> Result<Found, Error> {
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
                let family = family_for(purpose, properties.api_version, &families)?;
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
                        queues: families[family].queue_count,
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

impl Instance {
    /// Whether the card can share its pictures, and whether it can open those of other programs, which only one
    /// for passing on needs. The driver can still refuse it.
    fn sharing(&self, found: &Found, purpose: Purpose) -> (bool, bool) {
        // SAFETY: the card comes from this instance.
        let all = unsafe {
            self.handle
                .enumerate_device_extension_properties(found.card)
        };
        let all = all.unwrap_or_else(|e| {
            tracing::warn!("{} does not say what it can do: {e}", found.name);
            Vec::new()
        });
        let has = |name: &&CStr| {
            all.iter()
                .any(|extension| extension.extension_name_as_c_str() == Ok(*name))
        };
        let shares = REQUIRED_EXTENSIONS.iter().all(has);
        let opens = purpose == Purpose::Passing && DMA_BUF_EXTENSIONS.iter().all(has);
        (shares, shares && opens)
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
    queues: u32,
    clock: Option<Clock>,
    limits: vk::PhysicalDeviceLimits,
}

impl Card {
    pub(crate) fn open(choice: &Choice, purpose: Purpose) -> Result<Self, Error> {
        let instance = Instance::load()?;
        let found = instance.find(choice, purpose)?;

        // The program and the cameras first, the views and the takes when there is time.
        let priorities = [1.0, 1.0, 0.5, 0.0, 0.0];
        let count = priorities.len().min(found.queues as usize);
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(found.family)
            .queue_priorities(&priorities[..count])];
        // Every card with Vulkan 1.3 has these two.
        let mut features12 = vk::PhysicalDeviceVulkan12Features::default().timeline_semaphore(true);
        let mut features13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
        let (shares, opens) = instance.sharing(&found, purpose);
        let mut extensions = Vec::new();
        if shares {
            extensions.extend(REQUIRED_EXTENSIONS.map(CStr::as_ptr));
        }
        if opens {
            extensions.extend(DMA_BUF_EXTENSIONS.map(CStr::as_ptr));
        }
        let info = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queues)
            .enabled_extension_names(&extensions)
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
        let [program, cameras, layers, views, takes] = lanes(&device, found.family, count)
            .inspect_err(|_| {
                // SAFETY: nothing is left of what was made on the device, and nobody uses it after this.
                unsafe { device.destroy_device(None) };
            })?;
        let sharing = shares.then(|| {
            // SAFETY: the device was made from this card and instance, for Vulkan 1.3, with the extensions
            // and the feature. All of them live as long as the `Card`, and an offer holds the `Card`.
            unsafe { CardDevice::new(&instance.handle, found.card, &device) }
        });
        let sharing = sharing.transpose().unwrap_or_else(|e| {
            tracing::warn!("{} shares no pictures: {e}", found.name);
            None
        });

        tracing::info!(
            card = found.name,
            queues = count,
            shares,
            opens,
            "the card is open"
        );
        Ok(Self {
            device,
            name: found.name,
            family: found.family,
            clock: found.clock,
            limits: found.limits,
            memory,
            program,
            cameras,
            layers,
            views,
            takes,
            sharing,
            opens,
            instance: ManuallyDrop::new(instance),
        })
    }

    pub(crate) fn lane(&self, work: Work) -> &Lane {
        match work {
            Work::Program => &self.program,
            Work::Cameras => &self.cameras,
            Work::Layers => &self.layers,
            Work::Views => &self.views,
            Work::Takes => &self.takes,
        }
    }

    /// Whether the shaders can work on pictures of this size.
    pub(crate) fn check(&self, size: Size) -> Result<(), Error> {
        if usable(size, &self.limits) {
            Ok(())
        } else {
            Err(Error::UnusableSize(size))
        }
    }

    /// The most bytes a shader can work with at once.
    pub(crate) fn can_bind(&self) -> usize {
        self.limits.max_storage_buffer_range as usize
    }

    /// Whether the shaders can make a view of this size, in groups of `group` x `group` pixels.
    pub(crate) fn check_view(&self, size: Size, group: u32) -> Result<(), Error> {
        if view_usable(size, group, &self.limits) {
            Ok(())
        } else {
            Err(Error::UnusableSize(size))
        }
    }

    /// Hands recorded commands to the card and gives the number of the submission. They start after
    /// `waits`, and when they are done, the card also does `signals`. They see the pictures of the cameras as
    /// the card left them.
    ///
    /// # Safety
    ///
    /// The commands are recorded completely and not on the card already, and everything they use stays
    /// untouched until the submission is done. The semaphores count up, are of this card, and the values to
    /// signal are higher than all before.
    pub(crate) unsafe fn submit(
        &self,
        work: Work,
        commands: vk::CommandBuffer,
        waits: &[vk::SemaphoreSubmitInfo],
        signals: &[vk::SemaphoreSubmitInfo],
    ) -> Result<u64, Error> {
        let lane = self.lane(work);
        let mut submitted = held(&lane.submitted);
        let number = *submitted + 1;
        let commands = [vk::CommandBufferSubmitInfo::default().command_buffer(commands)];
        let mut before = waits.to_vec();
        before.push(self.cameras_done()?);
        let own = [counted(lane.timeline, number)];
        let infos = [
            vk::SubmitInfo2::default()
                .wait_semaphore_infos(&before)
                .command_buffer_infos(&commands)
                .signal_semaphore_infos(&own),
            // What is signalled later waits for all that was handed over before.
            vk::SubmitInfo2::default().signal_semaphore_infos(signals),
        ];
        // SAFETY: the lock keeps other threads off the queue, and the number is higher than all before.
        // The caller answers for the commands and the other semaphores.
        unsafe {
            self.device
                .queue_submit2(*held(&lane.queue), &infos, vk::Fence::null())?;
        }
        *submitted = number;
        Ok(number)
    }

    /// A wait for what the card has done for the cameras. It is over at once: a camera gives a picture out only
    /// when the card is done with it. But only one who waited on the card sees what it wrote before.
    fn cameras_done(&self) -> Result<vk::SemaphoreSubmitInfo<'static>, Error> {
        let timeline = self.cameras.timeline;
        // SAFETY: the semaphore lives as long as the card.
        let done = unsafe { self.device.get_semaphore_counter_value(timeline)? };
        Ok(counted(timeline, done))
    }

    pub(crate) fn is_done(&self, work: Work, submission: u64) -> Result<bool, Error> {
        let timeline = self.lane(work).timeline;
        // SAFETY: the semaphore lives as long as the card.
        let done = unsafe { self.device.get_semaphore_counter_value(timeline)? };
        Ok(done >= submission)
    }

    /// Waits until a submission is done. False when the time ran out first.
    pub(crate) fn wait(
        &self,
        work: Work,
        submission: u64,
        timeout: Duration,
    ) -> Result<bool, Error> {
        let (semaphores, values) = ([self.lane(work).timeline], [submission]);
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

    /// The same for one who goes on only when the card is done. With every trouble but a lost card, which does
    /// nothing any more, it may still work, and that is [`Error::Late`].
    pub(crate) fn wait_for(
        &self,
        work: Work,
        submission: u64,
        timeout: Duration,
    ) -> Result<(), Error> {
        match self.wait(work, submission, timeout) {
            Ok(true) => Ok(()),
            Err(Error::Lost) => Err(Error::Lost),
            Ok(false) | Err(_) => Err(Error::Late),
        }
    }

    /// Whether the card finishes all work of this kind within `patience`. What a lost card was doing
    /// counts as done.
    pub(crate) fn finished(&self, work: Work, patience: Duration) -> bool {
        let last = *held(&self.lane(work).submitted);
        matches!(self.wait(work, last, patience), Ok(true) | Err(Error::Lost))
    }
}

/// Takes a lock whose content is whole at any moment, also when somebody panicked with it.
pub(crate) fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The lanes of the program, the cameras, the layers, the views and the takes on a device that was made with
/// `queues` queues.
fn lanes(device: &ash::Device, family: u32, queues: usize) -> Result<[Lane; 5], Error> {
    let queue = |index| {
        // SAFETY: the device has as many queues of this family.
        let queue = unsafe { device.get_device_queue(family, index) };
        Arc::new(Mutex::new(queue))
    };
    let queues: Vec<_> = (0..queues as u32).map(queue).collect();
    let mut timelines = Vec::new();
    for _ in 0..5 {
        let made = timeline(device).inspect_err(|_| {
            for before in &timelines {
                // SAFETY: nobody has used the semaphore, and nobody will.
                unsafe { device.destroy_semaphore(*before, None) };
            }
        })?;
        timelines.push(made);
    }
    Ok(std::array::from_fn(|n| Lane {
        queue: Arc::clone(&queues[n.min(queues.len() - 1)]),
        timeline: timelines[n],
        submitted: Mutex::new(0),
    }))
}

impl Drop for Card {
    fn drop(&mut self) {
        // SAFETY: every kit holds the card, so all that was made on it is gone, and whoever handed it work
        // waited for the end of it first. The semaphores go, then the device, then the instance, each once.
        unsafe {
            let first = [&self.program, &self.cameras, &self.layers];
            for lane in first.into_iter().chain([&self.views, &self.takes]) {
                self.device.destroy_semaphore(lane.timeline, None);
            }
            self.device.destroy_device(None);
            ManuallyDrop::drop(&mut self.instance);
        }
    }
}

/// A piece of memory that the card sees too. Nobody else has the same piece.
pub(crate) struct Mapped {
    pub(crate) start: NonNull<u8>,
    pub(crate) len: usize,
}

// SAFETY: the memory belongs to the process, not to a thread, and only this value leads to it.
unsafe impl Send for Mapped {}
// SAFETY: through a shared reference the bytes can only be read.
unsafe impl Sync for Mapped {}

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

/// Sets a semaphore that counts to `value`, once all work before it is done.
pub(crate) fn counted(semaphore: vk::Semaphore, value: u64) -> vk::SemaphoreSubmitInfo<'static> {
    vk::SemaphoreSubmitInfo::default()
        .semaphore(semaphore)
        .value(value)
        .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
}

/// The number of work groups for a picture.
pub(crate) fn groups(size: Size) -> u32 {
    groups_for(size.bytes())
}

/// The same for so many bytes: every item does four.
pub(crate) fn groups_for(bytes: usize) -> u32 {
    (bytes as u64).div_ceil(4 * u64::from(GROUP)) as u32
}

/// The bytes of settings that the shaders need.
pub(crate) const SETTINGS: u32 = 160;
/// The most buffers that one of them has: that of a field of a view.
const BUFFERS: u32 = 5;

fn usable(size: Size, limits: &vk::PhysicalDeviceLimits) -> bool {
    let bytes = size.bytes() as u64;
    bytes > 0
        && size.width.is_multiple_of(2)
        && bytes <= u64::from(limits.max_storage_buffer_range)
        // The settings of a field of a view, with what lies over it, are the longest. The least that Vulkan promises
        // is less; every card of a strih has 256. So it is with the buffers, of which it promises 4.
        && limits.max_push_constants_size >= SETTINGS
        && limits.max_per_stage_descriptor_storage_buffers >= BUFFERS
        && groups(size) <= limits.max_compute_work_group_count[0]
}

fn view_usable(size: Size, group: u32, limits: &vk::PhysicalDeviceLimits) -> bool {
    let bytes = (u64::from(size.width) * u64::from(size.height)).saturating_mul(4);
    let most = limits.max_compute_work_group_count;
    bytes > 0
        && bytes <= u64::from(limits.max_storage_buffer_range)
        && size.width.div_ceil(group) <= most[0]
        && size.height.div_ceil(group) <= most[1]
}

/// The queue family for a card, `None` when the card cannot do what is needed. For mixing one that only
/// computes comes first: it does not share its time with drawing. Only one that draws can change the order of
/// the colours while it copies.
fn family_for(
    purpose: Purpose,
    version: u32,
    families: &[vk::QueueFamilyProperties],
) -> Option<usize> {
    if version < vk::API_VERSION_1_3 {
        return None;
    }
    let with = |wanted, unwanted| {
        families.iter().position(|family| {
            family.queue_flags.contains(wanted) && !family.queue_flags.intersects(unwanted)
        })
    };
    match purpose {
        Purpose::Mixing => with(vk::QueueFlags::COMPUTE, vk::QueueFlags::GRAPHICS)
            .or_else(|| with(vk::QueueFlags::COMPUTE, vk::QueueFlags::empty())),
        Purpose::Passing => with(vk::QueueFlags::GRAPHICS, vk::QueueFlags::empty()),
    }
}

pub(crate) fn memory_type(types: &[vk::MemoryType], allowed: u32, place: Place) -> Option<u32> {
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
    fn a_family_that_only_computes_comes_first_for_mixing() {
        let family = |flags| vk::QueueFamilyProperties::default().queue_flags(flags);
        let (graphics, compute) = (vk::QueueFlags::GRAPHICS, vk::QueueFlags::COMPUTE);
        let transfer = vk::QueueFlags::TRANSFER;

        let all = [
            family(graphics | compute),
            family(transfer),
            family(compute),
        ];
        let version = vk::API_VERSION_1_3;
        let mixing = |version, families| family_for(Purpose::Mixing, version, families);
        assert_eq!(mixing(version, &all), Some(2));
        assert_eq!(mixing(version, &all[..2]), Some(0));
        assert_eq!(mixing(version, &all[1..2]), None);
        assert_eq!(mixing(vk::make_api_version(0, 1, 4, 0), &all), Some(2));
        assert_eq!(mixing(vk::API_VERSION_1_2, &all), None);

        let passing = |families| family_for(Purpose::Passing, version, families);
        assert_eq!(passing(&all[1..]), None);
        assert_eq!(passing(&all[..]), Some(0));
        assert_eq!(passing(&[all[2], all[0]]), Some(1));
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
            max_push_constants_size: SETTINGS,
            max_per_stage_descriptor_storage_buffers: BUFFERS,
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
            max_push_constants_size: SETTINGS,
            ..limits
        };
        let usable = |width, height| super::usable(Size { width, height }, &limits);
        assert!(usable(100, 1));
        assert!(!usable(102, 1));

        let limits = vk::PhysicalDeviceLimits {
            max_per_stage_descriptor_storage_buffers: BUFFERS - 1,
            ..limits
        };
        assert!(!super::usable(
            Size {
                width: 100,
                height: 1
            },
            &limits
        ));
    }

    #[test]
    fn a_view_must_fit_the_card() {
        let limits = vk::PhysicalDeviceLimits {
            max_storage_buffer_range: 4 * 1000,
            max_push_constants_size: SETTINGS,
            max_compute_work_group_count: [10, 20, 1],
            ..Default::default()
        };
        let usable = |width, height| view_usable(Size { width, height }, 8, &limits);
        assert!(usable(10, 100));
        assert!(!usable(10, 101));
        assert!(usable(80, 1));
        assert!(!usable(81, 1));
        assert!(usable(1, 160));
        assert!(!usable(1, 161));
        assert!(!usable(0, 5));
        assert!(!usable(5, 0));
        assert!(!usable(u32::MAX, u32::MAX));
    }
}
