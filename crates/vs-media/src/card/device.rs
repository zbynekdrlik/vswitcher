use std::ffi::CStr;

use anyhow::{Context, ensure};
use ash::vk;
use card_encode::vulkan::{EncodeDevice, Requirements};
use card_share::vulkan::{CardDevice, REQUIRED_EXTENSIONS};

/// The queue for the copies here. The encoder has the next one of the same family.
const OWN: u32 = 0;
const OF_ENCODER: u32 = 1;

/// A card, opened to take pictures of the engine and to encode them.
pub(super) struct Device {
    // These have to go before the device, so they are the first here.
    pub encode: EncodeDevice,
    pub sharing: CardDevice,
    /// Only for one thread at a time: the reel that the device belongs to.
    pub queue: vk::Queue,
    /// The family of `queue`, from which the encoder copies, too.
    pub family: u32,
    pub vulkan: Vulkan,
}

/// The handles that everything else is made with.
pub(super) struct Vulkan {
    pub device: ash::Device,
    pub physical: vk::PhysicalDevice,
    pub instance: Instance,
}

pub(super) struct Instance {
    pub vulkan: ash::Instance,
    /// Keeps the library loaded.
    _entry: ash::Entry,
}

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: what was made with it is gone, and nobody else has it.
        unsafe { self.vulkan.destroy_instance(None) };
    }
}

impl Drop for Vulkan {
    fn drop(&mut self) {
        // SAFETY: what was made on it is gone, and nobody else has it.
        unsafe { self.device.destroy_device(None) };
    }
}

impl Instance {
    fn load() -> anyhow::Result<Self> {
        // SAFETY: loading runs the start code of the system's Vulkan loader, which is made for that.
        let entry = unsafe { ash::Entry::load()? };
        let app = vk::ApplicationInfo::default()
            .application_name(c"vswitcher-media")
            .api_version(vk::API_VERSION_1_3);
        let info = vk::InstanceCreateInfo::default().application_info(&app);
        // SAFETY: `info` and what it points to live through the call.
        let vulkan = unsafe { entry.create_instance(&info, None)? };
        Ok(Self {
            vulkan,
            _entry: entry,
        })
    }

    /// The card with this text in its name, or the fastest kind of card that encodes.
    fn choose(&self, name: Option<&str>) -> anyhow::Result<(vk::PhysicalDevice, Requirements)> {
        // SAFETY: the instance is alive.
        let cards = unsafe { self.vulkan.enumerate_physical_devices()? };
        let mut chosen: Option<(u8, _, _)> = None;
        let mut why = String::from("there is none");
        for card in cards {
            // SAFETY: the card is one of this instance.
            let is = unsafe { self.vulkan.get_physical_device_properties(card) };
            let its_name = is.device_name_as_c_str().unwrap_or(c"?").to_string_lossy();
            if name.is_some_and(|name| !its_name.contains(name)) {
                continue;
            }
            // SAFETY: as above; the instance is of Vulkan 1.3 and comes from the system's loader.
            let needs = match unsafe { Requirements::of(&self.vulkan, card) } {
                Ok(needs) => needs,
                Err(cannot) => {
                    why = format!("{its_name}: {cannot}");
                    continue;
                }
            };
            let rank = match is.device_type {
                vk::PhysicalDeviceType::DISCRETE_GPU => 2,
                vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
                _ => 0,
            };
            if chosen.as_ref().is_none_or(|(best, ..)| rank > *best) {
                chosen = Some((rank, card, needs));
            }
        }
        let (_, card, needs) = chosen.with_context(|| format!("no card that encodes: {why}"))?;
        Ok((card, needs))
    }
}

impl Device {
    /// Whether the card still does something for it. Nobody may use it at the moment.
    pub fn works(&self) -> bool {
        // SAFETY: the queue is this device's, and nobody else has it now.
        unsafe { self.vulkan.device.queue_wait_idle(self.queue) }.is_ok()
    }

    pub fn open(name: Option<&str>) -> anyhow::Result<Self> {
        let instance = Instance::load()?;
        let (physical, needs) = instance.choose(name)?;
        let family = needs.copy_family;
        // SAFETY: the card is one of this instance.
        let families =
            unsafe { (instance.vulkan).get_physical_device_queue_family_properties(physical) };
        let queues = families[family as usize].queue_count;
        ensure!(
            queues > OF_ENCODER && family != needs.encode_family,
            "the card has too few queues"
        );
        let vulkan = Vulkan {
            device: make(&instance, physical, &needs)?,
            physical,
            instance,
        };
        let on = &vulkan.instance.vulkan;
        // SAFETY: the device was made with what both ask for. The queue `OF_ENCODER` is for the encoder alone.
        // `Device` drops both before the device, and whatever is made with the encoder has a share of it.
        let (encode, sharing) = unsafe {
            let encode = EncodeDevice::new(on, physical, &vulkan.device, OF_ENCODER)?;
            (encode, CardDevice::new(on, physical, &vulkan.device)?)
        };
        // SAFETY: the device was made with this queue.
        let queue = unsafe { vulkan.device.get_device_queue(family, OWN) };
        Ok(Self {
            encode,
            sharing,
            queue,
            family,
            vulkan,
        })
    }
}

fn make(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    needs: &Requirements,
) -> anyhow::Result<ash::Device> {
    let mut extensions: Vec<&CStr> = needs.extensions.clone();
    extensions.extend(REQUIRED_EXTENSIONS);
    extensions.sort_unstable();
    extensions.dedup();
    let extensions: Vec<_> = extensions.iter().map(|name| name.as_ptr()).collect();
    let queues = [
        vk::DeviceQueueCreateInfo::default()
            .queue_family_index(needs.copy_family)
            .queue_priorities(&[1.0, 1.0]),
        vk::DeviceQueueCreateInfo::default()
            .queue_family_index(needs.encode_family)
            .queue_priorities(&[1.0]),
    ];
    let mut timeline =
        vk::PhysicalDeviceTimelineSemaphoreFeatures::default().timeline_semaphore(true);
    let mut order = vk::PhysicalDeviceSynchronization2Features::default().synchronization2(true);
    let mut colour =
        vk::PhysicalDeviceSamplerYcbcrConversionFeatures::default().sampler_ycbcr_conversion(true);
    let mut full =
        vk::PhysicalDeviceYcbcr2Plane444FormatsFeaturesEXT::default().ycbcr2plane444_formats(true);
    let info = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queues)
        .enabled_extension_names(&extensions)
        .push_next(&mut timeline)
        .push_next(&mut order)
        .push_next(&mut colour)
        .push_next(&mut full);
    // SAFETY: the card has the extensions, features and queues that `Requirements` found, and `info` lives
    // through the call.
    Ok(unsafe { instance.vulkan.create_device(physical, &info, None)? })
}
