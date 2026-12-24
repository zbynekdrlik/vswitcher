//! NDI itself. The library is a file on the strih, and CI has none (`tests/card` of `vs-engine`).

use std::num::NonZeroU32;
use std::sync::Mutex;

use av_capture::capture::FrameRate;
use av_ndi::ndi::{NdiSendHandle, NdiSender, SentSound};
use v4l::FourCC;

use super::{Network, Packed, Sender, SoundSender};
use crate::{SAMPLES, held};

/// The real NDI.
pub struct Ndi;

/// Held while a source comes into the network. NDI gives it the first port that is free, and after a change of the
/// network each source leaves and comes back: alone it finds its own port again, among others that of another one.
static TURN: Mutex<()> = Mutex::new(());

impl Network for Ndi {
    fn sender(&self, name: &str, rate: NonZeroU32) -> anyhow::Result<Box<dyn Sender>> {
        let rate = FrameRate {
            numerator: rate.get(),
            denominator: 1,
        };
        let turn = held(&TURN);
        let sender = NdiSender::new(name, rate)?;
        drop(turn);
        let handle = sender.handle();
        Ok(Box::new(Source { sender, handle }))
    }
}

struct Source {
    sender: NdiSender,
    handle: NdiSendHandle,
}

impl Sender for Source {
    fn receivers(&mut self) -> anyhow::Result<u32> {
        let turn = held(&TURN);
        self.sender.maybe_reannounce()?;
        drop(turn);
        Ok(self.handle.receivers())
    }

    fn port(&self) -> Option<u16> {
        self.sender.port()
    }

    fn picture(&mut self, picture: &Packed) -> anyhow::Result<()> {
        self.sender.send_frame_data_with_timecode(
            picture.pixels,
            picture.width,
            picture.height,
            FourCC::new(b"UYVY"),
            picture.width * 2,
            picture.grid_ns / 100,
        )
    }

    fn voice(&self) -> Box<dyn SoundSender> {
        Box::new(Voice(self.sender.handle()))
    }
}

struct Voice(NdiSendHandle);

impl SoundSender for Voice {
    fn sound(&mut self, grid_ns: i64, planes: &[f32]) -> anyhow::Result<()> {
        let sound = SentSound {
            sample_rate: SAMPLES,
            channels: 2,
            planes,
            timecode_100ns: grid_ns / 100,
        };
        // While it announces itself anew there is nobody to hear it.
        self.0.send_sound(&sound)?;
        Ok(())
    }
}
