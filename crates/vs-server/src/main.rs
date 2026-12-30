use std::io::IsTerminal;
use std::net::SocketAddr;
use std::path::PathBuf;

use clap::Parser;
use tokio::runtime::Runtime;
use tracing::error;
use tracing_subscriber::EnvFilter;
use vs_link::Link;
use vs_server::{About, Identity, Machine, Parts, Sound};

/// The API of vswitcher and its page for a browser. The engine makes the pictures in a process of its own, so a new
/// start of either does not stop the other.
#[derive(Parser)]
#[command(name = env!("CARGO_BIN_NAME"), version)]
struct Args {
    /// The address to listen at.
    #[arg(long, default_value = "0.0.0.0:8780")]
    listen: SocketAddr,
    /// The socket of the engine.
    #[arg(long)]
    link: PathBuf,
    /// The file that says which machine of the rig this is.
    #[arg(long, default_value = "/etc/mediabox/machine.json")]
    machine: PathBuf,
    /// The target of systemd with the other parts of vswitcher, for example `vswitcher.target`. Without it they
    /// cannot be switched off from here.
    #[arg(long)]
    parts: Option<String>,
    /// The socket at which `vswitcher-live` gives the multiview, and beside it the cameras. Without it the page shows only
    /// what is in the fields.
    #[arg(long)]
    multiview: Option<PathBuf>,
    /// The socket at which `vswitcher-media` gives the sound of the program. Without it no page can hear it.
    #[arg(long, env = "VSWITCHER_SOUND")]
    sound: Option<PathBuf>,
}

fn main() -> anyhow::Result<()> {
    let runtime = Runtime::new()?;
    let ended = runtime.block_on(serve());
    // The name of the stream computer may just be looked up, for as long as the network needs to say that it does not
    // know it. The next start is not to wait for that.
    runtime.shutdown_background();
    ended
}

async fn serve() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        .init();
    let args = Args::parse();
    // It is told in the status too, and it can come later. The cameras are cut without it.
    if let Err(e) = Machine::read(&args.machine) {
        error!("{e:#}");
    }
    let about = About {
        machine: Identity::In(args.machine),
        parts: args.parts.map(Parts::new),
        multiview: args.multiview,
        sound: args.sound.map(Sound::At),
        ..About::new(env!("CARGO_PKG_VERSION"), "")
    };
    let link = Link::to(args.link);
    vs_server::follow_stream(link.clone())?;
    let router = vs_server::router(about, link);
    vs_server::run(args.listen, router).await?;
    Ok(())
}
