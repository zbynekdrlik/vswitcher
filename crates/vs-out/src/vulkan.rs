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
}

impl Drop for Vulkan {
    fn drop(&mut self) {
        // SAFETY: what was made with it is gone, and nobody else has it.
        unsafe { self.instance.destroy_instance(None) };
    }
}
