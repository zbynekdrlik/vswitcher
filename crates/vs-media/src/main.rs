use std::io::IsTerminal;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::iterator::Signals;
use tracing_subscriber::EnvFilter;
use vs_media::{
    Air, CardFeeds, Dante, Deaf, Ears, GraphicsCard, Media, Ndi, Setup, SoundSetup, Tape,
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
    /// A part of the graphics card's name, the same as for the engine. Without it the fastest that encodes.
    #[arg(long)]
    card: Option<String>,
    /// Pictures a second, as the engine makes them.
    #[arg(long, default_value = "30")]
    rate: NonZeroU32,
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

fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        .init();
    let args = Args::parse();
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
            Box::new(Dante::start(setup, Arc::clone(&tape))?)
        }
    };
    let setup = Setup {
        vswitcher: args.vswitcher,
        folder: args.folder,
        memory: args.memory,
        rate: args.rate,
    };
    let air = Air {
        feeds: Arc::new(CardFeeds::new(args.card.clone(), args.share.clone())),
        network: Arc::new(Ndi),
    };
    let card = Arc::new(GraphicsCard::new(args.card, args.share));
    let mut signals = Signals::new([SIGINT, SIGTERM])?;
    let media = Media::start(setup, card, air, tape, ears)?;
    signals.forever().next();
    media.stop();
    Ok(())
}
