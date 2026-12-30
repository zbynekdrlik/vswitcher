use std::io::IsTerminal;
use std::path::PathBuf;

use anyhow::Context;
use card_share::ShareName;
use clap::Parser;
use tracing_subscriber::EnvFilter;
use vs_out::{Mode, Setup};

/// Shows a picture of vswitcher on a connector of the graphics card, outside of the desktop.
#[derive(Parser)]
#[command(name = env!("CARGO_BIN_NAME"), version)]
struct Args {
    /// The name of the connector, as `xrandr` says it, for example `HDMI-1`.
    connector: String,
    /// The mode of the screen, for example `1920x1080@30`. Without it, it is the screen's own.
    #[arg(long)]
    mode: Option<Mode>,
    /// The picture, for example `vswitcher/program`. Without it, it is what vswitcher offers for this
    /// connector.
    #[arg(long)]
    picture: Option<String>,
    /// The directory in which vswitcher offers its pictures.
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
    rig_memory::keep();
    let own = || vs_feed::screen(&args.connector);
    let picture = args.picture.clone().unwrap_or_else(own);
    vs_out::run(&Setup {
        picture: ShareName::under(&args.share, &picture).context("the name of the picture")?,
        connector: args.connector,
        mode: args.mode,
    });
    Ok(())
}
