use std::io::IsTerminal;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use anyhow::Context;
use av_ndi::library::NdiLibrary;
use av_ndi::start_mark;
use clap::Parser;
use ndi_output::Ndi;
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::iterator::Signals;
use signal_hook::low_level;
use tracing::error;
use tracing_subscriber::EnvFilter;
use vs_api::Disk;
use vs_media::{
    Air, CardFeeds, Deaf, Ears, GraphicsCard, Media, Setup, SoundSetup, Tape, give, listen,
};

/// Records the program and single cameras of vswitcher and sends pictures over NDI. What it is to do, it learns from
/// vswitcher.
#[derive(Parser)]
#[command(name = env!("CARGO_BIN_NAME"), version)]
struct Args {
    /// The folder for the files.
    folder: PathBuf,
    /// The address of vswitcher, a host with a port.
    #[arg(long, default_value = "127.0.0.1:8780")]
    vswitcher: String,
    /// The directory in which the engine offers its pictures.
    #[arg(long, default_value = "/run/vstack/share")]
    share: PathBuf,
    /// The file in which it is kept what is recorded. When the whole strih starts again within 15 minutes, that goes
    /// on in new files.
    #[arg(long, env = "VSWITCHER_MEMORY")]
    memory: Option<PathBuf>,
    /// What NDI goes out through: `sdk`, the closed library, or `nstack`, our own. When that one cannot be used, the
    /// closed one takes its place. A file beside the memory says that it ended the last start, and then it is left
    /// alone until a start with `sdk`.
    #[arg(
        long,
        env = "VSWITCHER_NDI",
        default_value = "sdk",
        value_parser = library,
        requires_if("nstack", "memory")
    )]
    ndi: NdiLibrary,
    /// A part of the graphics card's name, the same as for the engine. Without it the fastest that encodes.
    #[arg(long)]
    card: Option<String>,
    /// The cameras end while there is still room for so many hours of the program.
    #[arg(long, env = "VSWITCHER_PROGRAM_HOURS", default_value_t = Disk::PROGRAM_HOURS)]
    program_hours: u32,
    /// When fewer GB are free, the oldest recordings are deleted until there are so many again. With 0 nothing ever is.
    #[arg(long, env = "VSWITCHER_KEEP_FREE_GB", default_value_t = 0)]
    keep_free_gb: u32,
    /// Pictures a second, as the engine makes them.
    #[arg(long, default_value = "30")]
    rate: NonZeroU32,
    /// The socket at which the server of vswitcher takes the sound of the program for the pages, its `--sound`.
    #[arg(long, env = "VSWITCHER_SOUND")]
    sound: Option<PathBuf>,
    /// The name of the Dante device that receives the sound of the program. Without it there is no sound.
    #[arg(long, requires_all = ["dante_interface", "dante_state"])]
    dante: Option<String>,
    /// The network interface that faces Dante.
    #[arg(long)]
    dante_interface: Option<String>,
    /// The file in which the Dante device keeps what is set over the network.
    #[arg(long)]
    dante_state: Option<PathBuf>,
    /// The labels of its two channels.
    #[arg(long, default_value = "L")]
    dante_left: String,
    #[arg(long, default_value = "R")]
    dante_right: String,
    /// The rate of the Dante network in Hz.
    #[arg(long, default_value_t = 96_000)]
    dante_rate: u32,
    /// Which of the Dante devices on this computer it is, counted from 0.
    #[arg(long, default_value_t = 0)]
    dante_slot: u16,
}

/// Nothing at all is the closed one, as for the engine.
fn library(text: &str) -> Result<NdiLibrary, String> {
    match text {
        "" | "sdk" => Ok(NdiLibrary::Sdk),
        "nstack" => Ok(NdiLibrary::Nstack),
        _ => Err("not sdk or nstack".into()),
    }
}

/// Tells when somebody stops the process. Call it before nstack is opened, which would else see to that itself.
fn when_stopped(runs: Arc<AtomicBool>) -> std::io::Result<Receiver<()>> {
    let mut signals = Signals::new([SIGINT, SIGTERM])?;
    let (stop, stopped) = channel();
    let wait = move || {
        signals.forever().next();
        // What is on trial is not to blame.
        start_mark::take_back();
        if !runs.load(Ordering::SeqCst) {
            // Nothing is recorded yet that has to end in order, and what it waits for may never come.
            low_level::exit(0);
        }
        let _ = stop.send(());
    };
    thread::Builder::new().name("stop".into()).spawn(wait)?;
    Ok(stopped)
}

fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        .init();
    let args = Args::parse();
    rig_memory::keep();
    let runs = Arc::new(AtomicBool::new(false));
    let stopped = when_stopped(Arc::clone(&runs))?;
    let memory = args.memory.clone().unwrap_or_default();
    let ndi = Ndi::open(args.ndi, memory.with_file_name("ndi-output-library"));
    // When this fails, `ndi` goes with it, and that is not the fault of a library that is on trial.
    let media = start(args, ndi)?;
    runs.store(true, Ordering::SeqCst);
    // An error is a stop too: nobody could tell of one any more.
    let _ = stopped.recv();
    media.stop();
    Ok(())
}

fn start(args: Args, ndi: Ndi) -> anyhow::Result<Media> {
    let tape = Arc::new(Tape::default());
    let ears: Box<dyn Ears> = match args.dante {
        None => Box::new(Deaf),
        Some(name) => {
            let setup = SoundSetup {
                name,
                labels: [args.dante_left, args.dante_right],
                interface: args.dante_interface.unwrap_or_default(),
                network_rate: args.dante_rate,
                slot: args.dante_slot,
                state: args.dante_state.unwrap_or_default(),
            };
            Box::new(listen(setup, Arc::clone(&tape)).context("the Dante device")?)
        }
    };
    if let Some(socket) = args.sound
        && let Err(why) = give(&socket, Arc::clone(&tape))
    {
        // Nothing that is recorded needs it.
        error!("no sound for the pages at {}: {why}", socket.display());
    }
    let setup = Setup {
        vswitcher: args.vswitcher,
        folder: args.folder,
        memory: args.memory,
        program_hours: args.program_hours,
        keep_free_gb: args.keep_free_gb,
        rate: args.rate,
    };
    let air = Air {
        feeds: Arc::new(CardFeeds::new(args.card.clone(), args.share.clone())),
        network: Arc::new(ndi),
    };
    let card = Arc::new(GraphicsCard::new(args.card, args.share));
    Ok(Media::start(setup, card, air, tape, ears)?)
}
