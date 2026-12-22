use std::io::IsTerminal;
use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::Context;
use clap::Parser;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tracing::info;
use tracing_subscriber::EnvFilter;
use vs_server::Identity;

/// The vision mixer without pictures: its real API and mixing logic, for making clients.
#[derive(Parser)]
#[command(version)]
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
    let identity = Identity {
        version: setup.version.clone(),
        box_name: setup.box_name.clone(),
    };
    let simulator = vs_sim::start(setup, args.store).await?;
    let control = vs_sim::control_router(vs_sim::Control::from(&simulator));
    let router = vs_server::router(identity, simulator.link).merge(control);

    let listener = TcpListener::bind(args.listen)
        .await
        .with_context(|| format!("cannot listen at {}", args.listen))?;
    info!("listening at http://{}", listener.local_addr()?);
    let mut stop = signal(SignalKind::terminate())?;
    let stopped = async move {
        tokio::select! {
            _ = stop.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
        info!("stopping");
    };
    vs_server::serve(listener, router, stopped).await?;
    Ok(())
}
