//! The multiview as vswitcher draws it. It never leaves the graphics card: the engine offers its pictures
//! there, and this window copies each of them for itself.
//!
//! `wgpu` knows nothing of pictures of other programs, so this is the only part of the crate with `unsafe`.
#![allow(unsafe_code)]
#![deny(clippy::undocumented_unsafe_blocks)]

use std::io;
use std::iter::{empty, once};
use std::mem::{forget, take};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use card_share::vulkan::ash::vk::{self, Handle};
use card_share::vulkan::{CardDevice, CardPictures, REQUIRED_EXTENSIONS};
use card_share::{Event, Picture, PixelFormat, Reconnecting, ShareName};
use tracing::{info, warn};
use wgpu::hal::api::Vulkan;
use wgpu::hal::vulkan::CreateDeviceCallbackArgs;

/// The time between two attempts to find the engine.
const AGAIN: Duration = Duration::from_millis(500);
/// How long one wait for a picture is. The end of the window waits for it.
const TURN: Duration = Duration::from_millis(100);
/// How long the engine's card may still work on a picture it has announced.
const UNFINISHED: Duration = Duration::from_millis(50);
/// How long the copy of a picture may take.
const COPY: Duration = Duration::from_secs(1);
/// A picture that is older is not shown any more: whoever looks at it must not believe that it is live.
const OLD: Duration = Duration::from_secs(1);

/// An open graphics card.
#[derive(Clone)]
pub struct Card {
    /// What reaches pictures of other programs. `None` when the card cannot do that.
    sharing: Option<Sharing>,
    pub queue: wgpu::Queue,
    pub device: wgpu::Device,
}

#[derive(Clone)]
struct Sharing {
    card: CardDevice,
    /// The queue family of `Card::queue`.
    family: u32,
}

/// Follows a view of the engine on a thread of its own, for as long as it lives.
pub struct Feed {
    newest: Arc<Mutex<Option<Arc<Shot>>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// A picture of the view. It is this window's own copy.
pub struct Shot {
    pub texture: wgpu::Texture,
    /// When its slot of the program started, in nanoseconds since the Unix epoch.
    pub grid_ns: i64,
    came: Instant,
}

impl Card {
    pub async fn open(adapter: &wgpu::Adapter) -> anyhow::Result<Self> {
        let wanted = wgpu::DeviceDescriptor {
            required_limits: adapter.limits(),
            ..Default::default()
        };
        if !can_share(adapter) {
            let (device, queue) = adapter.request_device(&wanted).await?;
            return Ok(Self {
                sharing: None,
                queue,
                device,
            });
        }
        let more = |args: CreateDeviceCallbackArgs<'_, '_, '_>| {
            for extension in REQUIRED_EXTENSIONS {
                if !args.extensions.contains(&extension) {
                    args.extensions.push(extension);
                }
            }
        };
        // SAFETY: the card has the extensions, nothing else is changed, and the device is used only through
        // the adapter that it is from. It is asked for the same features and limits both times.
        let (device, queue) = unsafe {
            let raw = adapter.as_hal::<Vulkan>().context("not a Vulkan card")?;
            let opened = raw.open_with_callback(
                wanted.required_features,
                &wanted.required_limits,
                &wanted.memory_hints,
                Some(Box::new(more)),
            )?;
            adapter.create_device_from_hal(opened, &wanted)?
        };
        let sharing = Sharing::of(&device)?;
        Ok(Self {
            sharing: Some(sharing),
            queue,
            device,
        })
    }

    pub fn can_share(&self) -> bool {
        self.sharing.is_some()
    }

    /// A black picture that can be copied to and shown.
    fn texture(&self, width: u32, height: u32) -> wgpu::Texture {
        use wgpu::util::{DeviceExt, TextureDataOrder};
        let what = wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        // Without a content `wgpu` would clear it before it is shown for the first time, for it does not see
        // the copy.
        let black = vec![0; width as usize * height as usize * 4];
        let order = TextureDataOrder::LayerMajor;
        (self.device).create_texture_with_data(&self.queue, &what, order, &black)
    }
}

/// Whether the card has what pictures of other programs need.
fn can_share(adapter: &wgpu::Adapter) -> bool {
    // SAFETY: the adapter is only asked what it can do.
    let raw = unsafe { adapter.as_hal::<Vulkan>() };
    raw.is_some_and(|raw| {
        let can = raw.physical_device_capabilities();
        REQUIRED_EXTENSIONS
            .iter()
            .all(|e| can.supports_extension(e))
    })
}

impl Sharing {
    fn of(device: &wgpu::Device) -> anyhow::Result<Self> {
        // SAFETY: the handles are valid and come from the system's Vulkan. The device has the extensions, and
        // `wgpu` switches the counting semaphores on wherever there are any. Whoever keeps a `Sharing` keeps
        // the device too, and drops it later.
        unsafe {
            let raw = device.as_hal::<Vulkan>().context("not a Vulkan card")?;
            let instance = raw.shared_instance().raw_instance().handle().as_raw();
            let physical = raw.raw_physical_device().as_raw();
            Ok(Self {
                card: CardDevice::from_raw(instance, physical, raw.raw_device().handle().as_raw())?,
                family: raw.queue_family_index(),
            })
        }
    }
}

impl Feed {
    /// Shows the view with this name from now on. `news` is called for each new picture, and when there is
    /// none any more; when it says `false`, nobody is interested in the pictures.
    pub fn start(
        card: Card,
        name: ShareName,
        news: impl Fn() -> bool + Send + 'static,
    ) -> io::Result<Self> {
        let newest = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let following = Following {
            pictures: None,
            connection: Reconnecting::new(name.clone(), AGAIN),
            name: name.as_str().to_owned(),
            last: 0,
            came: Instant::now(),
            trouble: String::new(),
            shots: Vec::new(),
            newest: Arc::clone(&newest),
            card,
        };
        let thread = thread::Builder::new().name("feed".into()).spawn({
            let stop = Arc::clone(&stop);
            move || following.run(&stop, news)
        })?;
        Ok(Self {
            newest,
            stop,
            thread: Some(thread),
        })
    }

    /// The picture to show now. `None` while the engine is away or draws nothing.
    pub fn newest(&self) -> Option<Arc<Shot>> {
        // The thread takes an old picture away too, but it may hang in the driver.
        let newest = held(&self.newest).clone();
        newest.filter(|shot| shot.came.elapsed() <= OLD)
    }

    /// Whether the thread is gone, so that no picture comes any more.
    pub fn has_ended(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // A panic of the thread is already in the log.
            let _ = thread.join();
        }
    }
}

/// The thread of a feed.
struct Following {
    // The device must live longer than what was opened on it, so the card is the last one here.
    pictures: Option<CardPictures>,
    connection: Reconnecting,
    name: String,
    /// The number of the last picture of this connection.
    last: u64,
    /// When it came.
    came: Instant,
    /// Why there is no connection, as it was said last.
    trouble: String,
    /// Those that nobody looks at any more are used again.
    shots: Vec<Arc<Shot>>,
    newest: Arc<Mutex<Option<Arc<Shot>>>>,
    card: Card,
}

impl Following {
    fn run(mut self, stop: &AtomicBool, news: impl Fn() -> bool) {
        while !stop.load(Ordering::Relaxed) {
            let is_new = match self.next() {
                Ok(Some(shot)) => {
                    *held(&self.newest) = Some(shot);
                    true
                }
                Ok(None) => self.came.elapsed() > OLD && self.hide(),
                Err(why) => {
                    self.give_up(&why);
                    self.hide()
                }
            };
            if is_new && !news() {
                return;
            }
        }
    }

    /// Waits a moment for a new picture and copies it.
    fn next(&mut self) -> anyhow::Result<Option<Arc<Shot>>> {
        match self.connection.wait(TURN) {
            Event::Connected => self.open()?,
            Event::Fresh | Event::Quiet => {}
            Event::Down(why) => return Err(why.into()),
        }
        let (Some(share), Some(pictures)) = (self.connection.reader(), &self.pictures) else {
            return Ok(None);
        };
        let newest = pictures.newest_finished(share, UNFINISHED)?;
        let Some(picture) = newest.filter(|picture| picture.number > self.last) else {
            return Ok(None);
        };
        let (width, height) = (share.spec().width, share.spec().height);
        self.last = picture.number;

        let texture = self.free(width, height);
        if let Err(why) = self.copy(&picture, &texture) {
            // The card may still read there, so the memory must stay for ever.
            forget(self.pictures.take());
            return Err(why);
        }
        // The engine never waits: it may have drawn over the picture before the copy was done.
        let is_whole = (self.connection.reader()).is_some_and(|share| share.still_valid(&picture));
        if !is_whole {
            return Ok(None);
        }
        self.came = Instant::now();
        let shot = Arc::new(Shot {
            texture,
            grid_ns: picture.grid_ns,
            came: self.came,
        });
        self.shots.push(Arc::clone(&shot));
        Ok(Some(shot))
    }

    fn open(&mut self) -> anyhow::Result<()> {
        self.last = 0;
        self.pictures = None;
        let sharing = (self.card.sharing.as_ref()).context("the card cannot share pictures")?;
        let share = self.connection.reader_mut().context("not connected")?;
        ensure!(
            share.spec().format == PixelFormat::Rgba,
            "it is no picture for a screen"
        );
        self.pictures = Some(CardPictures::open(&sharing.card, share)?);
        self.trouble.clear();
        info!("{} is shown", self.name);
        Ok(())
    }

    fn give_up(&mut self, why: &anyhow::Error) {
        self.pictures = None;
        self.connection.connect_again();
        let why = format!("{why:#}");
        if self.trouble != why {
            warn!("{} is not shown: {why}", self.name);
            self.trouble = why;
        }
    }

    /// `true` when something was shown until now.
    fn hide(&mut self) -> bool {
        held(&self.newest).take().is_some()
    }

    /// A picture of this size that nobody looks at.
    fn free(&mut self, width: u32, height: u32) -> wgpu::Texture {
        let mut free = None;
        for shot in take(&mut self.shots) {
            // Only this thread gives them out, so one that nobody else has stays so.
            match Arc::try_unwrap(shot) {
                Ok(shot) if (shot.texture.width(), shot.texture.height()) == (width, height) => {
                    free = Some(shot.texture);
                }
                Ok(_) => {}
                Err(shot) => self.shots.push(shot),
            }
        }
        free.unwrap_or_else(|| self.card.texture(width, height))
    }

    /// Copies a picture of the engine and waits until that is done.
    fn copy(&self, picture: &Picture, to: &wgpu::Texture) -> anyhow::Result<()> {
        let sharing = (self.card.sharing.as_ref()).context("the card cannot share pictures")?;
        let pictures = self.pictures.as_ref().context("not connected")?;
        let from = pictures.planes(picture);
        let from = from.first().context("the picture is gone")?;
        let extent = vk::Extent3D {
            width: to.width(),
            height: to.height(),
            depth: 1,
        };
        let layers = vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        };
        let whole = vk::ImageCopy::default()
            .src_subresource(layers)
            .dst_subresource(layers)
            .extent(extent);

        // `wgpu` wants its own commands and foreign ones apart.
        let mut before = self.card.device.create_command_encoder(&Default::default());
        let mut work = self.card.device.create_command_encoder(&Default::default());
        before.transition_resources(
            empty(),
            once(wgpu::TextureTransition {
                texture: to,
                selector: None,
                state: wgpu::TextureUses::COPY_DST,
            }),
        );
        // SAFETY: the images and the commands are of this device and outside of a pass. The engine's image has
        // the size of its share, which `to` has too, and is `GENERAL`; `to` is ready to be copied to since the
        // transition above, which the card does first, and `wgpu` knows it. The pictures stay until the copy is done, `next` sees to that.
        unsafe {
            let to = to.as_hal::<Vulkan>().context("not a Vulkan picture")?;
            let device = (self.card.device.as_hal::<Vulkan>()).context("not a Vulkan card")?;
            work.as_hal_mut::<Vulkan, _, _>(|commands| {
                let commands = commands.context("not a Vulkan card")?.raw_handle();
                pictures.record_acquire(
                    commands,
                    picture,
                    sharing.family,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::AccessFlags::TRANSFER_READ,
                );
                device.raw_device().cmd_copy_image(
                    commands,
                    from.image,
                    vk::ImageLayout::GENERAL,
                    to.raw_handle(),
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &[whole],
                );
                anyhow::Ok(())
            })?;
        }
        let submission = self.card.queue.submit([before.finish(), work.finish()]);
        let done = self.card.device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission.context("the card is lost")?),
            timeout: Some(COPY),
        });
        done.context("the card did not copy the picture")?;
        Ok(())
    }
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}
