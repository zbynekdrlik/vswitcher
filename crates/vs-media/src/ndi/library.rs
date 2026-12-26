//! NDI itself: the closed library, or nstack, our own. Each is a file on the strih, and CI has neither, so the tests
//! make two that only write down what they are asked for.

use std::fs;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::{self, sleep};

use av_capture::capture::FrameRate;
use av_ndi::library::NdiLibrary;
use av_ndi::library_choice::{CRASHES_WITHIN, NdiLibraryChoice};
use av_ndi::ndi::{NdiFinder, NdiSendHandle, NdiSender, SentSound};
use av_ndi::start_mark::{End, StartMark};
use tracing::{info, warn};
use v4l::FourCC;

use super::{Network, Packed, Sender, SoundSender};
use crate::{SAMPLES, Said, held};

/// The real NDI, through one library for all outputs. The closed one takes the place of nstack when that cannot be
/// used.
pub struct Ndi {
    choice: NdiLibraryChoice,
    trial: Trial,
    /// Why another library is used than the one that was wanted.
    told: Mutex<Said>,
}

impl Ndi {
    /// Call it before anything is recorded: nstack is opened here, and one that hangs ends the process after ten
    /// seconds. One that ended a process leaves the file `mark`, and the next one goes on without it. A start with
    /// the closed library removes that file.
    pub fn open(wanted: NdiLibrary, mark: PathBuf) -> Self {
        if let Some(folder) = mark.parent() {
            // On a new box nothing was kept yet. Without a mark nstack is refused, and the log says why.
            let _ = fs::create_dir_all(folder);
        }
        // There is one in a process, and it is needed until the end.
        let mark: &Arc<_> = Box::leak(Box::new(Arc::new(StartMark::new(End::Sender, mark))));
        let ndi = Self {
            choice: NdiLibraryChoice::under(Arc::clone(mark), wanted),
            trial: Trial(mark),
            told: Mutex::default(),
        };
        if wanted == NdiLibrary::Sdk {
            ndi.choice.want(wanted);
            return ndi;
        }
        let opened = ndi.choice.open(|library| match library {
            // It is opened with the first output, as ever.
            NdiLibrary::Sdk => Ok(library),
            ours => NdiFinder::with_library(ours).map(|_| library),
        });
        info!("NDI goes out through {}", opened.unwrap_or_default().name());
        ndi.tell();
        ndi
    }

    /// Says once why the library is not the one that was wanted.
    fn tell(&self) {
        let problem = self.choice.problem().unwrap_or_default();
        if held(&self.told).is_new(&problem) && !problem.is_empty() {
            warn!("{problem}");
        }
    }
}

impl Network for Ndi {
    fn sender(&self, name: &str, rate: NonZeroU32) -> anyhow::Result<Box<dyn Sender>> {
        let rate = FrameRate {
            numerator: rate.get(),
            denominator: 1,
        };
        let opened = self.choice.open(|library| {
            NdiSender::with_library(library, name, rate).map(|sender| (sender, library))
        });
        self.tell();
        let (sender, used) = opened?;
        let trial = (used != NdiLibrary::Sdk).then_some(self.trial);
        // Receivers that know the port come at once.
        trial.inspect(Trial::begin);
        let handle = sender.handle();
        Ok(Box::new(Source {
            sender,
            handle,
            trial,
        }))
    }
}

/// `NdiLibraryChoice` has the mark up while a sender is made. A library can also break at the first receiver or the
/// first picture, and then it would end the recordings again and again, a second after each start.
#[derive(Clone, Copy)]
struct Trial(&'static StartMark);

impl Trial {
    /// Whatever ends the process within the next seconds is put down to nstack. Not for longer: a power failure would
    /// be put down to it too.
    fn begin(&self) {
        let standing = self.0.put(NdiLibrary::Nstack.name(), false);
        let begun = standing.and_then(|standing| {
            let over = move || {
                sleep(CRASHES_WITHIN);
                drop(standing);
            };
            let thread = thread::Builder::new().name("ndi-trial".into());
            thread.spawn(over).map_err(|why| why.to_string())
        });
        if let Err(why) = begun {
            warn!("nstack would be used again if it ended this process now: {why}");
        }
    }
}

struct Source {
    sender: NdiSender,
    handle: NdiSendHandle,
    /// When nstack sends, until the first picture.
    trial: Option<Trial>,
}

impl Sender for Source {
    fn follow_network(&mut self) -> anyhow::Result<()> {
        self.sender.maybe_reannounce()?;
        Ok(())
    }

    fn receivers(&self) -> u32 {
        self.handle.receivers()
    }

    fn port(&self) -> Option<u16> {
        self.sender.port()
    }

    fn picture(&mut self, picture: &Packed) -> anyhow::Result<()> {
        self.trial.take().inspect(Trial::begin);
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
        self.trial.inspect(Trial::begin);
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
