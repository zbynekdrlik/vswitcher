//! What pictures are shown on: a connector of the card, taken away from the desktop.

use std::ptr::{NonNull, null};

use anyhow::{Context, anyhow, bail};
use ash::vk;
use tracing::info;
use x11_dl::xlib::{self, Xlib};

use crate::vulkan::Vulkan;
use crate::{Mode, connector};

/// Shows nobody else's pictures for as long as it lives.
pub(crate) struct Screen {
    pub(crate) card: vk::PhysicalDevice,
    pub(crate) surface: vk::SurfaceKHR,
    pub(crate) size: vk::Extent2D,
    // The connector goes back before the instance that took it.
    _taken: Option<Taken>,
    pub(crate) vulkan: Vulkan,
}

impl Screen {
    /// Takes the connector with this name and sets its mode.
    pub(crate) fn take(name: &str, wanted: Option<Mode>) -> anyhow::Result<Self> {
        let output = connector::free(name)?;
        let vulkan = Vulkan::load(&[
            ash::khr::surface::NAME,
            ash::khr::display::NAME,
            ash::ext::direct_mode_display::NAME,
            ash::ext::acquire_xlib_display::NAME,
        ])?;
        let taken = Taken::new(&vulkan, output.into())
            .with_context(|| format!("{name} cannot be taken"))?;
        let displays = ash::khr::display::Instance::new(&vulkan.entry, &vulkan.instance);
        let (card, display) = (taken.card, taken.display);

        // SAFETY: the display is of this card, which is of this instance.
        let offered = unsafe { displays.get_display_mode_properties(card, display)? };
        let modes: Vec<_> = offered
            .iter()
            .map(|mode| Mode::of(&mode.parameters))
            .collect();
        if modes.is_empty() {
            bail!("there is no screen on {name}");
        }
        let own = taken.own_size(&displays)?;
        let chosen = Mode::pick(&modes, own, wanted).with_context(|| {
            let modes: Vec<_> = modes.iter().map(Mode::to_string).collect();
            format!("the screen on {name} has only {}", modes.join(", "))
        })?;
        let mode = &offered[chosen];
        let size = mode.parameters.visible_region;
        let (plane, stack) = taken.plane(&displays)?;
        let info = vk::DisplaySurfaceCreateInfoKHR::default()
            .display_mode(mode.display_mode)
            .plane_index(plane)
            .plane_stack_index(stack)
            .transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
            .global_alpha(1.0)
            .alpha_mode(vk::DisplayPlaneAlphaFlagsKHR::OPAQUE)
            .image_extent(size);
        // SAFETY: the mode is of the taken display and the plane can show it. `info` lives through the call.
        let surface = unsafe { displays.create_display_plane_surface(&info, None)? };
        info!("{name} is taken, {}", modes[chosen]);
        Ok(Self {
            card,
            surface,
            size,
            _taken: Some(taken),
            vulkan,
        })
    }

    /// A screen that nobody sees, on the Vulkan that computes on the processor.
    #[cfg(test)]
    pub(crate) fn pretended(width: u32, height: u32) -> Self {
        let names = [ash::khr::surface::NAME, ash::ext::headless_surface::NAME];
        let vulkan = Vulkan::load(&names).unwrap();
        // SAFETY: the instance is alive and has the extension.
        let (card, surface) = unsafe {
            let is_software = |card: &vk::PhysicalDevice| {
                let card = vulkan.instance.get_physical_device_properties(*card);
                card.device_type == vk::PhysicalDeviceType::CPU
            };
            let cards = vulkan.instance.enumerate_physical_devices().unwrap();
            let card = cards.into_iter().find(is_software);
            let make = ash::ext::headless_surface::Instance::new(&vulkan.entry, &vulkan.instance);
            let surface = make.create_headless_surface(&Default::default(), None);
            (
                card.expect("mesa-vulkan-drivers is missing"),
                surface.unwrap(),
            )
        };
        Self {
            card,
            surface,
            size: vk::Extent2D { width, height },
            _taken: None,
            vulkan,
        }
    }

    /// The whole of the desktop from `DISPLAY` instead of a connector, on the first card.
    #[cfg(all(test, feature = "card"))]
    pub(crate) fn desktop(width: u32, height: u32) -> Self {
        let names = [ash::khr::surface::NAME, ash::khr::xlib_surface::NAME];
        let vulkan = Vulkan::load(&names).unwrap();
        let desktop = Desktop::open().unwrap();
        // SAFETY: X is connected and the instance has the extension. The connection stays for ever.
        let (card, surface) = unsafe {
            let (x, connection) = (&desktop.x, desktop.connection.as_ptr());
            let root = (x.XDefaultRootWindow)(connection);
            let window = (x.XCreateSimpleWindow)(connection, root, 0, 0, width, height, 0, 0, 0);
            (x.XMapWindow)(connection, window);
            (x.XSync)(connection, 0);
            let info = vk::XlibSurfaceCreateInfoKHR::default()
                .dpy(desktop.raw())
                .window(window);
            let make = ash::khr::xlib_surface::Instance::new(&vulkan.entry, &vulkan.instance);
            let surface = make.create_xlib_surface(&info, None).unwrap();
            let cards = vulkan.instance.enumerate_physical_devices().unwrap();
            (cards[0], surface)
        };
        std::mem::forget(desktop);
        Self {
            card,
            surface,
            size: vk::Extent2D { width, height },
            _taken: None,
            vulkan,
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let surfaces = ash::khr::surface::Instance::new(&self.vulkan.entry, &self.vulkan.instance);
        // SAFETY: what showed pictures on it is gone, and nobody else has it.
        unsafe { surfaces.destroy_surface(self.surface, None) };
    }
}

/// A connector that is ours.
struct Taken {
    card: vk::PhysicalDevice,
    display: vk::DisplayKHR,
    direct: ash::ext::direct_mode_display::Instance,
    _x: Desktop,
}

impl Taken {
    /// `output` is its number in X.
    fn new(vulkan: &Vulkan, output: u64) -> anyhow::Result<Self> {
        let x = Desktop::open()?;
        let take = ash::ext::acquire_xlib_display::Instance::new(&vulkan.entry, &vulkan.instance);
        let (card, display) = Self::find(vulkan, &take, &x, output)?;
        // SAFETY: the display is of this card, and X stays connected for as long as the connector is ours.
        unsafe { (take.fp().acquire_xlib_display_ext)(card, x.raw(), display).result()? };
        Ok(Self {
            card,
            display,
            direct: ash::ext::direct_mode_display::Instance::new(&vulkan.entry, &vulkan.instance),
            _x: x,
        })
    }

    /// The card that has the connector, and its name for it.
    fn find(
        vulkan: &Vulkan,
        take: &ash::ext::acquire_xlib_display::Instance,
        x: &Desktop,
        output: u64,
    ) -> anyhow::Result<(vk::PhysicalDevice, vk::DisplayKHR)> {
        // SAFETY: the cards are of this instance, which has the extension, and X is connected.
        unsafe {
            let mut cards = vulkan.instance.enumerate_physical_devices()?;
            let is_built_in = |card: &vk::PhysicalDevice| {
                let card = vulkan.instance.get_physical_device_properties(*card);
                card.device_type != vk::PhysicalDeviceType::DISCRETE_GPU
            };
            cards.sort_by_key(is_built_in);
            for card in cards {
                let mut display = vk::DisplayKHR::null();
                let ask = take.fp().get_rand_r_output_display_ext;
                let known = ask(card, x.raw(), output, &mut display).result();
                if known.is_ok() && display != vk::DisplayKHR::null() {
                    return Ok((card, display));
                }
            }
        }
        bail!("no graphics card has it")
    }

    /// The size that the screen is made for.
    fn own_size(&self, displays: &ash::khr::display::Instance) -> anyhow::Result<(u32, u32)> {
        // SAFETY: the card is of the instance that `displays` is of.
        let all = unsafe { displays.get_physical_device_display_properties(self.card)? };
        let ours = all.iter().find(|about| about.display == self.display);
        let size = ours
            .context("the card forgot the connector")?
            .physical_resolution;
        Ok((size.width, size.height))
    }

    /// A plane that can show pictures on the connector, and its place among the planes.
    fn plane(&self, displays: &ash::khr::display::Instance) -> anyhow::Result<(u32, u32)> {
        // SAFETY: the card is of the instance that `displays` is of, and the number is below their count.
        unsafe {
            let planes = displays.get_physical_device_display_plane_properties(self.card)?;
            for (n, plane) in (0..).zip(&planes) {
                let is_free =
                    [vk::DisplayKHR::null(), self.display].contains(&plane.current_display);
                let shown = displays.get_display_plane_supported_displays(self.card, n)?;
                if is_free && shown.contains(&self.display) {
                    return Ok((n, plane.current_stack_index));
                }
            }
        }
        bail!("the card has nothing free to show pictures with")
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        // SAFETY: the display was taken by `new`, and nothing is shown on it any more. There is nobody to
        // tell when it does not work.
        let _ = unsafe { (self.direct.fp().release_display_ext)(self.card, self.display) };
    }
}

/// A connection to X as the graphics driver wants it.
struct Desktop {
    x: Xlib,
    connection: NonNull<xlib::Display>,
}

impl Desktop {
    fn open() -> anyhow::Result<Self> {
        let x = Xlib::open().map_err(|e| anyhow!("no library for X: {e}"))?;
        // SAFETY: without a name it is the one from `DISPLAY`.
        let connection = NonNull::new(unsafe { (x.XOpenDisplay)(null()) }).context("no X")?;
        Ok(Self { x, connection })
    }

    fn raw(&self) -> *mut vk::Display {
        self.connection.as_ptr().cast()
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        // SAFETY: it was opened by `open` and nobody uses it any more.
        unsafe { (self.x.XCloseDisplay)(self.connection.as_ptr()) };
    }
}
