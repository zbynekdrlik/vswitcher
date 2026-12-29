//! Takes a source of NDI as a screen does, and says how old it is, what is missing and what its sound is like.
//!
//! `cargo run --release -p vs-engine --example ndi -- "STRIH-SNV (2ME PGM)" --seconds 30`, and with `--nstack` it
//! does so through our own library (`NSTACK_DIR`).

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Context;
use av_ndi::ndi::{Held, NdiLibrary, NdiReceiver, RecvBandwidth, RecvColor, RecvOptions};
use clap::Parser;
use rig_core::slots::{Grid, Ticks};
use vs_engine::Times;

#[derive(Parser)]
struct Args {
    /// The name of the source or a part of it.
    source: String,
    #[arg(long, default_value_t = 30)]
    seconds: u64,
    #[arg(long)]
    nstack: bool,
    /// Writes the last picture here, with U, Y, V and Y for two pixels side by side.
    #[arg(long)]
    save: Option<PathBuf>,
}

/// What came of one kind.
#[derive(Default)]
struct Came {
    count: u64,
    /// Slots without anything, and slots that came again.
    missing: u64,
    again: u64,
    ages: Times,
    last: Option<u64>,
}

impl Came {
    fn add(&mut self, grid: &Grid, timecode: i64) {
        let stamp = u64::try_from(timecode).unwrap_or(0);
        let age = Ticks::now().saturating_sub(stamp);
        self.ages.push(Duration::from_nanos(age * 100));
        let slot = grid.slot_of_stamp(stamp).0;
        if let Some(last) = self.last.replace(slot) {
            self.missing += slot.saturating_sub(last + 1);
            self.again += u64::from(slot <= last);
        }
        self.count += 1;
    }

    fn tell(&self, what: &str) {
        let Self {
            count,
            missing,
            again,
            ages,
            ..
        } = self;
        println!(
            "{what}: {count}, {missing} slots missing, {again} again, {ages} ms after their slot"
        );
    }
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    // What our own library tells of the stream.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    let grid = Grid::new(30.try_into()?);
    let options = RecvOptions {
        color: RecvColor::UyvyBgra,
        bandwidth: RecvBandwidth::Highest,
        library: match args.nstack {
            true => NdiLibrary::Nstack,
            false => NdiLibrary::Sdk,
        },
    };
    let mut receiver = NdiReceiver::connect_with_options(5, &args.source, options, |all, _| {
        let mut names = all.iter().map(|it| &it.name);
        names.find(|name| name.contains(&args.source)).cloned()
    })?;
    println!("{}", receiver.source_name());
    let (mut pictures, mut sounds) = (Came::default(), Came::default());
    let mut peaks = Vec::new();
    let mut kind = String::new();
    let mut saved = Vec::new();
    let end = Instant::now() + Duration::from_secs(args.seconds);
    while Instant::now() < end {
        match receiver.capture_held(100)? {
            Some(Held::Video(video)) => {
                pictures.add(&grid, video.timecode_100ns());
                let fourcc = video.fourcc().to_le_bytes();
                let (width, height) = (video.width(), video.height());
                kind = format!("{width}x{height} {}", fourcc.escape_ascii());
                if args.save.is_some() {
                    saved = video.data().to_vec();
                }
            }
            Some(Held::Audio(sound)) => {
                sounds.add(&grid, sound.timecode_100ns);
                peaks.resize(sound.channels as usize, 0.0_f32);
                for frame in sound.interleaved_f32.chunks(peaks.len().max(1)) {
                    for (peak, sample) in peaks.iter_mut().zip(frame) {
                        *peak = peak.max(sample.abs());
                    }
                }
            }
            None => {}
        }
    }
    pictures.tell(&format!("pictures of {kind}"));
    sounds.tell("sounds");
    println!("the loudest samples: {peaks:?}");
    if let Some(path) = args.save {
        fs::write(&path, saved).with_context(|| path.display().to_string())?;
    }
    Ok(())
}
