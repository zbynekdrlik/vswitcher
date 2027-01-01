//! The card as vswitcher uses it: what it is opened for, its kinds of work, and what fits it. All the rest is
//! `card-compute` of zbynekdrlik/vstack.

use std::sync::Arc;
use std::time::Duration;

use ash::vk;
use card_compute::{Choice, Found, InUse, Job, Kit, Stamps, Wants, point};
use card_share::vulkan::{CardDevice, DMA_BUF_EXTENSIONS, REQUIRED_EXTENSIONS};

use crate::{Error, Size};

/// What a card is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// To mix pictures and to share them, if it can.
    Mixing,
    /// To pass on pictures of another program, also those that lie on the card already.
    Passing,
}

/// The kinds of work on the card, each in a lane of its own. None waits for another.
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

/// How much each kind of [`Work`] hurries, in the same order: the program and the cameras first, the views and
/// the takes when there is time.
const PRIORITIES: [f32; 5] = [1.0, 1.0, 0.5, 0.0, 0.0];

/// How long letting go of the card waits for its last work.
pub(crate) const LAST_WORK: Duration = Duration::from_secs(1);

/// An open card.
pub(crate) struct Card {
    /// For pictures that other programs see. `None` when the card cannot share them.
    pub(crate) sharing: Option<CardDevice>,
    /// Whether it opens pictures that another program has on the card (DMA-BUF).
    pub(crate) opens: bool,
    own: Arc<card_compute::Card>,
}

impl Purpose {
    /// The queue family to use on a card. `first` finds the first one that can do all of the one and nothing of
    /// the other. For mixing one that only computes is better: it does not share its time with drawing. Only one
    /// that draws can change the order of the colours while it copies.
    fn family(self, first: impl Fn(vk::QueueFlags, vk::QueueFlags) -> Option<u32>) -> Option<u32> {
        use vk::QueueFlags as Can;
        match self {
            Self::Mixing => {
                first(Can::COMPUTE, Can::GRAPHICS).or_else(|| first(Can::COMPUTE, Can::empty()))
            }
            Self::Passing => first(Can::GRAPHICS | Can::COMPUTE, Can::empty()),
        }
    }

    /// Whether the card can share its pictures, and whether it can open those of other programs, which only one
    /// for passing on needs. The driver can still refuse it.
    fn sharing(self, found: &Found) -> (bool, bool) {
        let shares = found.has(&REQUIRED_EXTENSIONS);
        let opens = shares && self == Self::Passing && found.has(&DMA_BUF_EXTENSIONS);
        (shares, opens)
    }
}

impl Card {
    pub(crate) fn open(choice: &Choice, purpose: Purpose) -> Result<Self, Error> {
        let (mut shares, mut opens) = (false, false);
        let wants = |found: &Found| {
            let family = purpose.family(|with, without| found.family(with, without))?;
            (shares, opens) = purpose.sharing(found);
            let mut wants = Wants::lanes(family, PRIORITIES);
            if shares {
                wants.extensions.extend(REQUIRED_EXTENSIONS);
            }
            if opens {
                wants.extensions.extend(DMA_BUF_EXTENSIONS);
            }
            Some(wants)
        };
        // SAFETY: the two lists of `card_share` are whole for Vulkan 1.3, the second one beside the first. They
        // need no feature but the timeline semaphores, which are always turned on.
        let own = unsafe { card_compute::Card::open(c"vswitcher", choice, wants)? };
        let sharing = shares.then(|| {
            // SAFETY: the device was made from this card and instance, for Vulkan 1.3, with the extensions
            // and the feature. All of them live as long as the `Card`, and an offer holds the `Card`.
            unsafe { CardDevice::new(own.instance(), own.physical(), own.device()) }
        });
        let sharing = sharing.transpose().unwrap_or_else(|e| {
            tracing::warn!("{} shares no pictures: {e}", own.name());
            None
        });
        tracing::info!(
            shares = sharing.is_some(),
            opens,
            "what the card does with the pictures of other programs"
        );
        Ok(Self {
            sharing,
            opens,
            own: Arc::new(own),
        })
    }

    pub(crate) fn device(&self) -> &ash::Device {
        self.own.device()
    }

    pub(crate) fn name(&self) -> &str {
        self.own.name()
    }

    /// The number of its maker, which PCI gives.
    pub(crate) fn maker(&self) -> u32 {
        // SAFETY: the card belongs to this instance, which lives as long as `own`.
        let properties =
            unsafe { (self.own.instance()).get_physical_device_properties(self.own.physical()) };
        properties.vendor_id
    }

    /// To make things on it.
    pub(crate) fn kit(&self) -> Kit {
        Kit::new(&self.own)
    }

    /// Whether the shaders can work on pictures of this size.
    pub(crate) fn check(&self, size: Size) -> Result<(), Error> {
        if usable(size, self.own.limits()) {
            Ok(())
        } else {
            Err(Error::UnusableSize(size))
        }
    }

    /// The most bytes a shader can work with at once.
    pub(crate) fn can_bind(&self) -> usize {
        self.own.limits().max_storage_buffer_range as usize
    }

    /// Whether the shaders can make a view of this size, in groups of `group` x `group` pixels.
    pub(crate) fn check_view(&self, size: Size, group: u32) -> Result<(), Error> {
        if view_usable(size, group, self.own.limits()) {
            Ok(())
        } else {
            Err(Error::UnusableSize(size))
        }
    }

    /// Begins to record.
    ///
    /// # Safety
    ///
    /// As for [`Job::begin`].
    pub(crate) unsafe fn begin(
        &self,
        commands: vk::CommandBuffer,
        stamps: Option<Stamps>,
    ) -> Result<Job<'_>, Error> {
        // SAFETY: the caller answers for it.
        Ok(unsafe { Job::begin(&self.own, commands, stamps)? })
    }

    /// The times between time stamps.
    ///
    /// # Safety
    ///
    /// As for [`Stamps::read`].
    pub(crate) unsafe fn times<const N: usize>(
        &self,
        stamps: Stamps,
    ) -> Result<[Duration; N], Error> {
        // SAFETY: the caller answers for it.
        Ok(unsafe { stamps.read(&self.own)? })
    }

    /// Hands recorded work to the card and gives the number of the submission. It starts after `waits`, and when
    /// it is done, the card also does `signals`. It sees the pictures of the cameras as the card left them.
    ///
    /// # Safety
    ///
    /// The job is of this card, and [`Job::submit`] says the rest.
    pub(crate) unsafe fn submit(
        &self,
        work: Work,
        job: Job,
        waits: &[vk::SemaphoreSubmitInfo<'static>],
        signals: &[vk::SemaphoreSubmitInfo],
    ) -> Result<u64, Error> {
        let before = self.with_cameras(waits)?;
        // SAFETY: the caller answers for it. The semaphore of the cameras lives as long as the card.
        Ok(unsafe { job.submit(work as usize, &before, signals)? })
    }

    /// The waits, and one for what the card has done for the cameras. That one is over at once: a camera gives a
    /// picture out only when the card is done with it. But only one who waited on the card sees what it wrote
    /// before.
    fn with_cameras(
        &self,
        waits: &[vk::SemaphoreSubmitInfo<'static>],
    ) -> Result<Vec<vk::SemaphoreSubmitInfo<'static>>, Error> {
        let cameras = self.own.timeline(Work::Cameras as usize);
        // SAFETY: the semaphore lives as long as the card.
        let done = unsafe { self.device().get_semaphore_counter_value(cameras) };
        let done = point(cameras, done.map_err(card_compute::Error::from)?);
        Ok([waits, &[done]].concat())
    }

    /// A wait on the card for a submission.
    pub(crate) fn after(&self, work: Work, submission: u64) -> vk::SemaphoreSubmitInfo<'static> {
        point(self.own.timeline(work as usize), submission)
    }

    pub(crate) fn is_done(&self, work: Work, submission: u64) -> Result<bool, Error> {
        Ok(self.own.is_done(work as usize, submission)?)
    }

    /// Waits until a submission is done. False when the time ran out first.
    pub(crate) fn wait(
        &self,
        work: Work,
        submission: u64,
        timeout: Duration,
    ) -> Result<bool, Error> {
        Ok(self.own.wait(work as usize, submission, timeout)?)
    }

    /// The same for one who goes on only when the card is done. With every trouble but a lost card, which does
    /// nothing any more, it may still work, and that is [`Error::Late`].
    pub(crate) fn wait_for(
        &self,
        work: Work,
        submission: u64,
        timeout: Duration,
    ) -> Result<(), Error> {
        Ok(self.own.wait_for(work as usize, submission, timeout)?)
    }

    /// Whether the card finishes all work of this kind within `patience`. What a lost card was doing
    /// counts as done.
    pub(crate) fn finished(&self, work: Work, patience: Duration) -> bool {
        self.own.finished(work as usize, patience)
    }

    /// What the card may still use for this work. It is given back only when the card is done with it, a tuple
    /// from the left to the right.
    pub(crate) fn in_use<T: Send + 'static>(&self, work: Work, things: T) -> InUse<T> {
        InUse::new(&self.own, work as usize, things)
    }

    /// The number of the last submission.
    #[cfg(test)]
    pub(crate) fn submitted(&self, work: Work) -> u64 {
        self.own.submitted(work as usize)
    }
}

/// Work items of one group, as written in the shaders.
const GROUP: u32 = 64;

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
        // One with transparency has twice the bytes, and a shader has it as a whole.
        && bytes <= u64::from(limits.max_storage_buffer_range / 2)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Setup;
    use crate::gate::Gate;

    #[test]
    fn a_card_says_who_made_it() {
        let card = Card::open(&Choice::Software, Purpose::Passing).unwrap();
        // Mesa has no number of PCI, so Khronos gave it one.
        assert_eq!(card.maker(), vk::VendorId::MESA.as_raw() as u32);
    }

    /// Neither a picture nor the validation layer shows it when this wait is missing.
    #[test]
    fn all_work_waits_for_what_the_card_did_for_the_cameras() {
        let (inputs, _renderer) = crate::open(&Setup {
            choice: Choice::Software,
            size: Size {
                width: 64,
                height: 36,
            },
            pictures: 1,
            layers: 0,
            slots: 1,
        })
        .expect("Vulkan on the processor");
        let home = inputs.home().unwrap();
        let card = &home.card;
        let waits = |of: &[_]| {
            let all = card.with_cameras(of).unwrap();
            let all = all.iter().map(|it| (it.semaphore, it.value, it.stage_mask));
            all.collect::<Vec<_>>()
        };
        let [cameras, layers] =
            [Work::Cameras, Work::Layers].map(|work| card.own.timeline(work as usize));
        let whole = vk::PipelineStageFlags2::ALL_COMMANDS;
        assert_eq!(waits(&[]), [(cameras, 0, whole)]);
        // Nobody has what the card is not done with, so nobody waits for it.
        let gate = Gate::close(home, Work::Cameras);
        assert_eq!(waits(&[]), [(cameras, 0, whole)]);
        drop(gate);
        let of = [card.after(Work::Layers, 7)];
        assert_eq!(waits(&of), [(layers, 7, whole), (cameras, 1, whole)]);
    }

    #[test]
    fn a_family_that_only_computes_comes_first_for_mixing() {
        let (graphics, compute) = (vk::QueueFlags::GRAPHICS, vk::QueueFlags::COMPUTE);
        let all = [graphics | compute, vk::QueueFlags::TRANSFER, compute];
        let first = |purpose: Purpose, families: &[vk::QueueFlags]| {
            purpose.family(|with, without| {
                let fits = |can: &vk::QueueFlags| can.contains(with) && !can.intersects(without);
                families.iter().position(fits).map(|n| n as u32)
            })
        };
        let mixing = |families: &[_]| first(Purpose::Mixing, families);
        assert_eq!(mixing(&all), Some(2));
        assert_eq!(mixing(&all[..2]), Some(0));
        assert_eq!(mixing(&all[1..2]), None);

        let passing = |families: &[_]| first(Purpose::Passing, families);
        assert_eq!(passing(&all[1..]), None);
        assert_eq!(passing(&all), Some(0));
        assert_eq!(passing(&[compute, graphics | compute]), Some(1));
        // The lanes compute on it.
        assert_eq!(passing(&[graphics]), None);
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
            max_storage_buffer_range: 400,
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
