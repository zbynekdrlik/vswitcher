//! A picture of vswitcher for the pages in browsers, live: taken from the graphics card, encoded there and given to the
//! server, which sends it on. It is a program of its own, because the driver of the card can end it.

use std::io::IsTerminal;
use std::path::PathBuf;

use clap::Parser;
use tracing_subscriber::EnvFilter;
use wstack_view::card::card_share::ShareName;
use wstack_view::card::{Source, run};

/// Gives a picture of vswitcher to its server, for the pages in browsers. The card has work with it only while
/// somebody looks.
#[derive(Parser)]
#[command(name = env!("CARGO_BIN_NAME"), version)]
struct Args {
    /// The picture as the engine offers it, for example `vswitcher/multiview`.
    picture: String,
    /// Where the server takes it, its `--multiview`. The same in fewer bits is beside it.
    socket: PathBuf,
    /// Where programs offer their pictures on the card.
    #[arg(long, default_value = "/run/vstack/share")]
    share: PathBuf,
}

fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        .init();
    let args = Args::parse();
    let share = ShareName::under(args.share, &args.picture)?;
    let Err(error) = run(&Source::new(share, args.socket));
    Err(error.into())
}
