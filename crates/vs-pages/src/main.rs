use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;
use clap::Parser;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;
use vs_gpu::{Choice, Size};
use vs_pages::{CardWall, patiently};
use web_chromium::Setup;

/// Draws the web pages that vswitcher shows. Which ones, it learns from vswitcher.
#[derive(Parser)]
#[command(name = env!("CARGO_BIN_NAME"), version)]
struct Args {
    /// The address of vswitcher, a host with a port.
    #[arg(long, default_value = "127.0.0.1:8780")]
    vswitcher: String,
    /// The directory in which the engine finds the pictures.
    #[arg(long, default_value = "/run/vstack/share")]
    share: PathBuf,
    /// A part of the graphics card's name, the same as for the engine. Without it the best card.
    #[arg(long)]
    card: Option<String>,
    /// The directory for what the pages store. Without it, it is `vswitcher-pages` in the user's cache.
    #[arg(long)]
    store: Option<PathBuf>,
    /// Chromium draws on the processor, as it does by itself after a start in which the card failed. The pictures
    /// are offered on the card all the same.
    #[arg(long)]
    on_processor: bool,
}

fn main() -> ExitCode {
    // Chromium starts this program again for its other processes.
    if let Some(code) = web_chromium::helper() {
        return code;
    }
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        .init();
    let Err(why) = draw(Args::parse());
    error!("{why:#}");
    // Without a word to the libraries: what they still do ends with the process.
    std::process::exit(1)
}

fn draw(args: Args) -> anyhow::Result<std::convert::Infallible> {
    let size = Size::FULL_HD;
    // Whoever names a card gets that one.
    let is_named = args.card.is_some();
    let choice = args.card.map_or(Choice::Best, Choice::Named);
    let (wall, on_processor) = patiently(
        || CardWall::open(&choice, args.share.clone(), size),
        CardWall::seen,
        || !is_named && is_nvidia_here(),
        args.on_processor,
        std::thread::sleep,
    )?;
    let setup = Setup {
        store: match args.store {
            Some(store) => store,
            None => own_store()?,
        },
        files: None,
        on_processor,
        size: web_source::Size {
            width: size.width,
            height: size.height,
        },
    };
    info!(
        "vswitcher-pages {} draws for {}",
        env!("CARGO_PKG_VERSION"),
        args.vswitcher
    );
    vs_pages::draw(args.vswitcher, &setup, wall)
}

/// Whether this computer has a card that NVIDIA's driver works with, also when it gives it to nobody yet.
fn is_nvidia_here() -> bool {
    std::fs::read_dir("/proc/driver/nvidia/gpus").is_ok_and(|mut gpus| gpus.next().is_some())
}

fn own_store() -> anyhow::Result<PathBuf> {
    let set = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
    let usual = || std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache"));
    let cache = set.or_else(usual).context("there is no HOME")?;
    Ok(cache.join("vswitcher-pages"))
}
