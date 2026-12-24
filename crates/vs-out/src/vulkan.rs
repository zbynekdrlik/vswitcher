use std::ffi::CStr;

use ash::vk;

/// The library and what is asked of all cards. Everything made with it has to go before it.
pub(crate) struct Vulkan {
    pub(crate) entry: ash::Entry,
    pub(crate) instance: ash::Instance,
}

impl Vulkan {
    pub(crate) fn load(extensions: &[&CStr]) -> anyhow::Result<Self> {
        // SAFETY: loading runs the start code of the system's Vulkan loader, which is made for that.
        let entry = unsafe { ash::Entry::load()? };
        let app = vk::ApplicationInfo::default()
            .application_name(c"vswitcher-output")
            .api_version(vk::API_VERSION_1_3);
        let extensions: Vec<_> = extensions.iter().map(|name| name.as_ptr()).collect();
        let info = vk::InstanceCreateInfo::default()
            .application_info(&app)
            .enabled_extension_names(&extensions);
        // SAFETY: `info` and what it points to live through the call.
        let instance = unsafe { entry.create_instance(&info, None)? };
        Ok(Self { entry, instance })
    }

    /// All cards, and those that are built into a processor last.
    pub(crate) fn cards(&self) -> anyhow::Result<Vec<vk::PhysicalDevice>> {
        // SAFETY: the instance is alive, and the cards are its own.
        unsafe {
            let mut cards = self.instance.enumerate_physical_devices()?;
            cards.sort_by_key(|card| {
                let card = self.instance.get_physical_device_properties(*card);
                is_built_in(card.device_type)
            });
            Ok(cards)
        }
    }
}

fn is_built_in(card: vk::PhysicalDeviceType) -> bool {
    card != vk::PhysicalDeviceType::DISCRETE_GPU
}

impl Drop for Vulkan {
    fn drop(&mut self) {
        // SAFETY: what was made with it is gone, and nobody else has it.
        unsafe { self.instance.destroy_instance(None) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_of_its_own_comes_before_one_in_a_processor() {
        use vk::PhysicalDeviceType as Type;
        let mut cards = [Type::CPU, Type::INTEGRATED_GPU, Type::DISCRETE_GPU];
        cards.sort_by_key(|card| is_built_in(*card));
        assert_eq!(cards[0], Type::DISCRETE_GPU);
    }

    #[test]
    fn it_finds_what_can_draw_here() {
        let vulkan = Vulkan::load(&[]).unwrap();
        let cards = vulkan.cards().unwrap();
        assert!(!cards.is_empty(), "mesa-vulkan-drivers is missing");
    }
}
