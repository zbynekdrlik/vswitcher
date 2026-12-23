//! Pictures of another program for one that sends video over the network: from the card to ordinary memory.

use std::mem::ManuallyDrop;
use std::sync::Arc;
use std::time::Duration;

use ash::vk;
use card_share::vulkan::CardPictures;

use crate::card::{Card, Mapped, Work, groups};
use crate::in_use::LAST_WORK;
use crate::job::{DOWNLOADING, DRAWING, DRAWN, Job, READING, UPLOADED};
use crate::kit::Kit;
use crate::offer::{Colours, whole};
use crate::pass::Pass;
use crate::{Easel, Error, Size};

const PACK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pack.spv"));

/// Packs pictures that another program offers: U, Y, V and Y again for two pixels side by side, in BT.709 and the
/// limited range. It belongs to one thread.
pub struct Packer {
    /// What the card may still use. It holds the card, too.
    kit: ManuallyDrop<Kit>,
    size: Size,
    colours: Colours,
    pass: Pass,
    commands: vk::CommandBuffer,
    /// The picture as it is offered, plane after plane.
    picture: vk::Buffer,
    packed: vk::Buffer,
    system: vk::Buffer,
    bytes: Mapped,
    patience: Duration,
    /// The last one handed to the card.
    submission: u64,
    /// Whether the last picture is finished.
    is_whole: bool,
}

impl Easel {
    /// Prepares the packing of pictures that are offered like this.
    pub fn packer(&self, size: Size, colours: Colours) -> Result<Packer, Error> {
        Packer::new(self.card(), size, colours, self.patience())
    }
}

impl Packer {
    fn new(
        card: &Arc<Card>,
        size: Size,
        colours: Colours,
        patience: Duration,
    ) -> Result<Self, Error> {
        use vk::BufferUsageFlags as Usage;
        // What fits in this form fits as pixels too: every card with Vulkan binds 128 MB, and the groups allow 16.
        card.check(size)?;
        let offered = match colours {
            Colours::Screen => size.bytes() * 2,
            Colours::Cameras => size.bytes(),
        };
        // On a card that hangs, each new one would leave its memory there.
        if !card.finished(Work::Takes, patience) {
            return Err(Error::Hanging);
        }
        let mut kit = Kit::new(card);
        let commands = kit.command_buffers(1)?[0];
        let picture = kit.card_buffer(offered, Usage::STORAGE_BUFFER | Usage::TRANSFER_DST)?;
        let packed = kit.card_buffer(size.bytes(), Usage::STORAGE_BUFFER | Usage::TRANSFER_SRC)?;
        let (system, bytes) = kit.system_buffer(size.bytes(), Usage::TRANSFER_DST)?;
        let settings = size_of::<u32>() as u32;
        let pass = Pass::new(&mut kit, PACK, settings, &[[picture, packed]])?;
        Ok(Self {
            kit: ManuallyDrop::new(kit),
            size,
            colours,
            pass,
            commands,
            picture,
            packed,
            system,
            bytes,
            patience,
            submission: 0,
            is_whole: false,
        })
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn colours(&self) -> Colours {
        self.colours
    }

    /// The picture that was packed last. `None` when that failed.
    pub fn packed(&self) -> Option<&[u8]> {
        // SAFETY: the card is done with the last picture, and it gets another one only through `&mut self`.
        self.is_whole.then(|| unsafe { self.bytes.bytes() })
    }

    /// Packs a picture and waits for the card. Only with [`Error::Late`] it may still read there.
    pub fn take(
        &mut self,
        pictures: &CardPictures,
        picture: &card_share::Picture,
    ) -> Result<(), Error> {
        let Size { width, height } = self.size;
        let half = Size {
            width: width / 2,
            height,
        };
        let parts = match self.colours {
            Colours::Screen => vec![(self.size, 0)],
            Colours::Cameras => vec![(self.size, 0), (half, self.size.bytes() as u64 / 2)],
        };
        let planes = pictures.planes(picture);
        let is_same = planes.iter().zip(&parts).all(|(plane, (size, _))| {
            (plane.extent.width, plane.extent.height) == (size.width, size.height)
        });
        if planes.len() != parts.len() || !is_same {
            return Err(Error::WrongPixels(self.size));
        }
        let stage = vk::PipelineStageFlags::TRANSFER;
        let access = vk::AccessFlags::TRANSFER_READ;
        // SAFETY: the images are of this device and in `GENERAL` after they were taken over. The buffer has room
        // for all of their pixels, one plane after the other.
        self.pack(|card, commands, to| unsafe {
            pictures.record_acquire(commands, picture, card.family, stage, access);
            for (plane, (size, start)) in planes.iter().zip(&parts) {
                card.device.cmd_copy_image_to_buffer(
                    commands,
                    plane.image,
                    vk::ImageLayout::GENERAL,
                    to,
                    &[whole(*size).buffer_offset(*start)],
                );
            }
        })
    }

    /// Packs what `fill` copies into the buffer in the transfer stage. The commands are free.
    fn pack(
        &mut self,
        fill: impl FnOnce(&Card, vk::CommandBuffer, vk::Buffer),
    ) -> Result<(), Error> {
        self.is_whole = false;
        let card = &self.kit.card;
        if !card.is_done(Work::Takes, self.submission)? {
            return Err(Error::Late);
        }
        let commands = self.commands;
        let job = Job {
            card,
            commands,
            stamps: None,
        };
        let colours = match self.colours {
            Colours::Screen => 0,
            Colours::Cameras => self.size.bytes() as u32 / 2,
        };
        let all = vk::BufferCopy::default().size(self.bytes.len as u64);
        // SAFETY: the card is done with the last picture, so the commands and the buffers are free. They are of
        // this card, and `new` made them as large as it is needed here.
        self.submission = unsafe {
            job.begin()?;
            fill(card, commands, self.picture);
            job.barrier(UPLOADED, DRAWING);
            let settings = colours.to_ne_bytes();
            let groups = [groups(self.size), 1];
            (self.pass).record(card, commands, 0, &settings, groups);
            job.barrier(DRAWN, DOWNLOADING);
            (card.device).cmd_copy_buffer(commands, self.packed, self.system, &[all]);
            job.barrier(UPLOADED, READING);
            card.device.end_command_buffer(commands)?;
            card.submit(Work::Takes, commands, &[], &[])?
        };
        card.wait_for(Work::Takes, self.submission, self.patience)?;
        self.is_whole = true;
        Ok(())
    }
}

impl Drop for Packer {
    fn drop(&mut self) {
        if self.kit.card.finished(Work::Takes, LAST_WORK) {
            // SAFETY: this is the only place that takes it out, and nobody sees it afterwards.
            unsafe { ManuallyDrop::drop(&mut self.kit) };
        } else {
            tracing::error!(
                card = self.kit.card.name,
                "the card hangs, its memory stays taken"
            );
        }
    }
}

/// Only a real card has pictures of another program. Here they come from ordinary memory, on the Vulkan of the
/// processor.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::Gate;
    use crate::kept::Home;
    use crate::{Choice, Setup};

    const SIZE: Size = Size {
        width: 34,
        height: 18,
    };
    const PATIENCE: Duration = Duration::from_secs(20);

    fn home() -> Arc<Home> {
        let (inputs, _renderer) = crate::open(&Setup {
            choice: Choice::Software,
            size: SIZE,
            pictures: 1,
            layers: 0,
            slots: 1,
        })
        .expect("Vulkan on the processor");
        Arc::clone(inputs.home().unwrap())
    }

    /// Bytes without a pattern.
    fn noise(count: usize) -> Vec<u8> {
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        };
        (0..count).map(|_| next()).collect()
    }

    /// Packs a picture that is in ordinary memory.
    fn packed(packer: &mut Packer, bytes: &[u8]) -> Result<Vec<u8>, Error> {
        let mut kit = Kit::new(&packer.kit.card);
        let usage = vk::BufferUsageFlags::TRANSFER_SRC;
        let (from, mut mapped) = kit.system_buffer(bytes.len(), usage).unwrap();
        // SAFETY: the card has nothing to do with it yet.
        unsafe { mapped.bytes_mut() }.copy_from_slice(bytes);
        let all = vk::BufferCopy::default().size(bytes.len() as u64);
        // SAFETY: both buffers have room for the whole picture.
        packer.pack(|card, commands, to| unsafe {
            card.device.cmd_copy_buffer(commands, from, to, &[all]);
        })?;
        Ok(packer.packed().unwrap().to_vec())
    }

    #[test]
    fn a_picture_of_the_cameras_keeps_its_bytes() {
        let home = home();
        for size in [SIZE, Size::FULL_HD] {
            let mut packer = Packer::new(&home.card, size, Colours::Cameras, PATIENCE).unwrap();
            assert_eq!((packer.size(), packer.colours()), (size, Colours::Cameras));
            let bytes = noise(size.bytes());
            let (y, colours) = bytes.split_at(size.bytes() / 2);
            let pairs = y.chunks(2).zip(colours.chunks(2));
            let expected: Vec<u8> = pairs
                .flat_map(|(y, uv)| [uv[0], y[0], uv[1], y[1]])
                .collect();
            assert!(packed(&mut packer, &bytes).unwrap() == expected, "{size}");
        }
    }

    #[test]
    fn a_picture_of_a_screen_gets_the_colours_of_video() {
        let home = home();
        let mut packer = Packer::new(&home.card, SIZE, Colours::Screen, PATIENCE).unwrap();
        let mut pixels = noise(SIZE.bytes() * 2);
        // The ends of what there is: black, white and each colour alone.
        let ends = [
            [0, 0, 0],
            [255, 255, 255],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
        ];
        for (n, colour) in ends.iter().enumerate() {
            for pixel in 0..2 {
                pixels[(n * 2 + pixel) * 4..][..3].copy_from_slice(colour);
            }
        }
        let packed = packed(&mut packer, &pixels).unwrap();
        // As the standard writes it, with 219 and 224 steps.
        let video = |rgb: [f64; 3]| {
            let [r, g, b] = rgb.map(|c| c / 255.0);
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let (u, v) = ((b - y) / 1.8556, (r - y) / 1.5748);
            [16.0 + 219.0 * y, 128.0 + 224.0 * u, 128.0 + 224.0 * v]
        };
        let rgb = |pixel: &[u8]| [0, 1, 2].map(|n| f64::from(pixel[n]));
        for (n, pair) in pixels.chunks(8).enumerate() {
            let (a, b) = (rgb(pair), rgb(&pair[4..]));
            let [_, u, v] = video([0, 1, 2].map(|n| f64::midpoint(a[n], b[n])));
            let expected = [u, video(a)[0], v, video(b)[0]];
            for (got, wanted) in packed[n * 4..][..4].iter().zip(expected) {
                let off = (f64::from(*got) - wanted).abs();
                assert!(off < 0.51, "pair {n}: {got} is not {wanted}");
            }
        }
        assert_eq!(packed[..8], [128, 16, 128, 16, 128, 235, 128, 235]);
    }

    #[test]
    fn a_late_card_is_told_and_gets_nothing_more() {
        let home = home();
        let short = Duration::from_millis(30);
        let mut packer = Packer::new(&home.card, SIZE, Colours::Cameras, short).unwrap();
        let bytes = noise(SIZE.bytes());
        assert!(packer.packed().is_none(), "nothing came yet");
        let gate = Gate::close(&home, Work::Takes);
        assert!(matches!(packed_late(&mut packer), Err(Error::Late)));
        assert!(matches!(packed_late(&mut packer), Err(Error::Late)));
        assert!(packer.packed().is_none(), "the card still writes there");
        let another = Packer::new(&home.card, SIZE, Colours::Cameras, short).map(|_| ());
        assert!(matches!(another, Err(Error::Hanging)));
        drop(gate);
        assert!(home.card.finished(Work::Takes, LAST_WORK));
        assert!(packed(&mut packer, &bytes).is_ok());
    }

    #[test]
    fn it_goes_only_when_the_card_is_done() {
        let home = home();
        let short = Duration::from_millis(30);
        let mut packer = Packer::new(&home.card, SIZE, Colours::Cameras, short).unwrap();
        let gate = Gate::close(&home, Work::Takes);
        assert!(matches!(packed_late(&mut packer), Err(Error::Late)));
        let going = std::thread::spawn(move || drop(packer));
        std::thread::sleep(Duration::from_millis(200));
        assert!(!going.is_finished(), "the card still writes there");
        drop(gate);
        going.join().unwrap();
        assert!(home.card.finished(Work::Takes, Duration::ZERO));
    }

    /// Without a buffer that would have to outlive the late card.
    fn packed_late(packer: &mut Packer) -> Result<(), Error> {
        packer.pack(|_, _, _| {})
    }

    #[test]
    fn a_size_that_cannot_be_is_refused() {
        let home = home();
        let odd = Size {
            width: 33,
            height: 18,
        };
        let refused = Packer::new(&home.card, odd, Colours::Cameras, PATIENCE).map(|_| ());
        assert!(matches!(refused, Err(Error::UnusableSize(size)) if size == odd));
    }
}
