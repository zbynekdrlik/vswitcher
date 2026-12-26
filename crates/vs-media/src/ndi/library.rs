//! NDI itself: the closed library, or nstack, our own. Each is a file on the strih, and CI has neither, so the tests
//! make two that only write down what they are asked for.

use std::fs;
use std::mem::replace;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::{self, sleep};
use std::time::Instant;

use anyhow::Context;
use av_capture::capture::FrameRate;
use av_ndi::library::NdiLibrary;
use av_ndi::library_choice::{CRASHES_WITHIN, NdiLibraryChoice};
use av_ndi::ndi::{NdiFinder, NdiSendHandle, NdiSender, SentSound};
use av_ndi::start_mark::{End, Standing, StartMark};
use tracing::{info, warn};
use v4l::FourCC;

use super::{Network, Packed, Sender, SoundSender};
use crate::{SAMPLES, held};

/// The real NDI, through one library for all outputs: each library gives out the ports by itself.
pub struct Ndi {
    used: Mutex<Used>,
    mark: &'static StartMark,
}

struct Used {
    library: NdiLibrary,
    /// An output is in the network through it, or was. Until then the closed one can still take its place.
    is_settled: bool,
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
        let choice = NdiLibraryChoice::under(Arc::clone(mark), wanted);
        let mut trial = None;
        let library = if wanted == NdiLibrary::Sdk {
            choice.want(wanted);
            wanted
        } else {
            let opened = choice.open(|library| match library {
                // It is opened with the first output, as ever.
                NdiLibrary::Sdk => Ok(library),
                ours => {
                    // Before the one of `choice` is over: nothing may be between the two.
                    trial = Ours(mark).on_trial();
                    NdiFinder::with_library(ours).map(|_| library)
                }
            });
            let library = opened.unwrap_or_default();
            info!("NDI goes out through {}", library.name());
            if let Some(why) = choice.problem() {
                warn!("{why}");
            }
            library
        };
        let is_settled = library == NdiLibrary::Sdk;
        if !is_settled {
            // It has threads of its own from now on, and there may be no output that is on.
            thread::spawn(move || {
                sleep(CRASHES_WITHIN);
                drop(trial);
            });
        }
        Self {
            used: Mutex::new(Used {
                library,
                is_settled,
            }),
            mark,
        }
    }
}

impl Network for Ndi {
    fn sender(&self, name: &str, rate: NonZeroU32) -> anyhow::Result<Box<dyn Sender>> {
        let rate = FrameRate {
            numerator: rate.get(),
            denominator: 1,
        };
        // The outputs come one after another anyway.
        let mut used = held(&self.used);
        let mut ours = (used.library == NdiLibrary::Nstack).then_some(Ours(self.mark));
        // Receivers that know the port come at once.
        let mut trial = ours.and_then(Ours::on_trial);
        let sender = match NdiSender::with_library(used.library, name, rate) {
            Err(why) if !used.is_settled => {
                let sender = NdiSender::with_library(NdiLibrary::Sdk, name, rate)
                    .with_context(|| format!("nor does nstack make an output: {why:#}"))?;
                warn!("nstack makes no output, and the closed library takes its place: {why:#}");
                used.library = NdiLibrary::Sdk;
                (ours, trial) = (None, None);
                sender
            }
            made => made?,
        };
        used.is_settled = true;
        let handle = sender.handle();
        Ok(Box::new(Source {
            sender,
            handle,
            ours,
            trial,
            has_shown: false,
            has_spoken: false,
        }))
    }
}

/// What ends the process while nstack does something for the first time is put down to it, and the next start leaves it
/// alone. Else it would end the recordings again and again, a second after each start.
#[derive(Clone, Copy)]
struct Ours(&'static StartMark);

struct Trial {
    /// It stays on the disk when what is tried does not come back. Then the log says so after 20 seconds.
    _mark: Standing<'static>,
    since: Instant,
}

impl Ours {
    /// From now on. Not longer than it has to be: a power failure would be put down to nstack too.
    fn on_trial(self) -> Option<Trial> {
        let mark = self.0.put(NdiLibrary::Nstack.name(), false);
        let mark =
            mark.inspect_err(|why| warn!("nstack would be used again if it ended this now: {why}"));
        Some(Trial {
            _mark: mark.ok()?,
            since: Instant::now(),
        })
    }
}

impl Trial {
    fn is_over(&mut self) -> bool {
        self.since.elapsed() >= CRASHES_WITHIN
    }
}

struct Source {
    sender: NdiSender,
    handle: NdiSendHandle,
    /// When it is nstack that sends.
    ours: Option<Ours>,
    /// Of its start or of its first picture.
    trial: Option<Trial>,
    has_shown: bool,
    has_spoken: bool,
}

impl Sender for Source {
    fn follow_network(&mut self) -> anyhow::Result<()> {
        self.trial.take_if(Trial::is_over);
        if self.sender.maybe_reannounce()? {
            // It is another one now, and its receivers come back.
            self.trial = self.ours.and_then(Ours::on_trial);
            (self.has_shown, self.has_spoken) = (false, false);
        }
        Ok(())
    }

    fn receivers(&self) -> u32 {
        self.handle.receivers()
    }

    fn port(&self) -> Option<u16> {
        self.sender.port()
    }

    fn picture(&mut self, picture: &Packed) -> anyhow::Result<()> {
        if !replace(&mut self.has_shown, true) {
            self.trial = self.ours.and_then(Ours::on_trial);
        }
        self.sender.send_frame_data_with_timecode(
            picture.pixels,
            picture.width,
            picture.height,
            FourCC::new(b"UYVY"),
            picture.width * 2,
            picture.grid_ns / 100,
        )
    }

    fn voice(&mut self) -> Box<dyn SoundSender> {
        let is_first = !replace(&mut self.has_spoken, true);
        let ours = self.ours.filter(|_| is_first);
        Box::new(Voice {
            handle: self.sender.handle(),
            trial: ours.and_then(Ours::on_trial),
        })
    }
}

struct Voice {
    handle: NdiSendHandle,
    trial: Option<Trial>,
}

impl SoundSender for Voice {
    fn sound(&mut self, grid_ns: i64, planes: &[f32]) -> anyhow::Result<()> {
        let sound = SentSound {
            sample_rate: SAMPLES,
            channels: 2,
            planes,
            timecode_100ns: grid_ns / 100,
        };
        // While it announces itself anew there is nobody to hear it.
        self.handle.send_sound(&sound)?;
        self.trial.take_if(Trial::is_over);
        Ok(())
    }
}
