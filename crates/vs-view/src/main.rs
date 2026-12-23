use std::io::IsTerminal;
use std::path::PathBuf;

use clap::Parser;
use tracing_subscriber::EnvFilter;
use vs_view::Setup;

/// The operator's screen of vswitcher: the multiview and the control bar.
#[derive(Parser)]
#[command(name = env!("CARGO_BIN_NAME"), version)]
struct Args {
    /// The host and port of vswitcher.
    #[arg(long, default_value = "127.0.0.1:8780")]
    server: String,
    /// A window of this size, for example `1280x800`. Without it the window takes the whole screen.
    #[arg(long, value_parser = size)]
    size: Option<(u32, u32)>,
    /// The name of the screen, as `xrandr` says it.
    #[arg(long, conflicts_with = "size")]
    screen: Option<String>,
    /// A part of the name of the graphics card. Without it, it is the strongest one.
    #[arg(long)]
    card: Option<String>,
    /// The directory in which vswitcher offers the multiview.
    #[arg(long, default_value = "/run/vstack/share")]
    share: PathBuf,
}

fn size(text: &str) -> Result<(u32, u32), String> {
    let side = |text: &str| text.parse().ok().filter(|side| *side > 0);
    let sides = text.split_once('x');
    sides
        .and_then(|(width, height)| Some((side(width)?, side(height)?)))
        .ok_or_else(|| "a size is like 1280x800".into())
}

fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,wgpu_core=warn,wgpu_hal=warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        .init();
    let args = Args::parse();
    vs_view::run(Setup {
        server: args.server,
        size: args.size,
        screen: args.screen,
        card: args.card,
        share: args.share,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_two_numbers() {
        assert_eq!(size("1280x800"), Ok((1280, 800)));
        for wrong in [
            "",
            "1280",
            "1280x",
            "x800",
            "0x800",
            "1280x0",
            "1280x800x2",
            "-1x5",
        ] {
            assert!(size(wrong).is_err(), "{wrong}");
        }
    }
}
