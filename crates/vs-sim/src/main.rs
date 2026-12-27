use std::io::IsTerminal;
use std::net::SocketAddr;
use std::path::PathBuf;

use clap::Parser;
use tracing_subscriber::EnvFilter;
use vs_server::About;

/// vswitcher without pictures: its real API and mixing logic, for making clients.
#[derive(Parser)]
#[command(name = env!("CARGO_BIN_NAME"), version)]
struct Args {
    /// The address to listen at.
    #[arg(long, default_value = "0.0.0.0:8780")]
    listen: SocketAddr,
    /// The name of the box it pretends to be.
    #[arg(long = "box", default_value = "strih-sim")]
    box_name: String,
    /// The file for settings and layouts. Without it they are gone after a stop.
    #[arg(long)]
    store: Option<PathBuf>,
    /// The socket at which something gives a live picture for the multiview of the page.
    #[arg(long)]
    multiview: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stdout().is_terminal())
        .init();
    let args = Args::parse();

    let setup = vs_sim::strih(&args.box_name);
    let about = About {
        multiview: args.multiview,
        ..About::new(&setup.version, &setup.box_name)
    };
    let simulator = vs_sim::start(setup, args.store).await?;
    let control = vs_sim::control_router(vs_sim::Control::from(&simulator));
    vs_server::follow_stream(simulator.link.clone())?;
    let router = vs_server::router(about, simulator.link).merge(control);
    vs_server::run(args.listen, router).await?;
    Ok(())
}
