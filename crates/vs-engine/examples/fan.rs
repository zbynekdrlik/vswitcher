//! Gives the stream of one camera to several receivers, to load the engine as all cameras do when only
//! some of them send. The first receiver answers the camera, the answers of the others go nowhere.
//!
//! `fan --listen 0.0.0.0:7002 --to 127.0.0.1:17002 --to 127.0.0.1:17001 --seconds 30`

use std::io::ErrorKind;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::Parser;

#[derive(Parser)]
struct Args {
    #[arg(long)]
    listen: SocketAddr,
    #[arg(long = "to", required = true)]
    to: Vec<SocketAddr>,
    #[arg(long, default_value_t = 30)]
    seconds: u64,
}

/// The next datagram, or None when nothing comes for a while.
fn next(socket: &UdpSocket, buffer: &mut [u8]) -> anyhow::Result<Option<(usize, SocketAddr)>> {
    match socket.recv_from(buffer) {
        Ok(got) => Ok(Some(got)),
        // A receiver that has not started yet is no reason to end.
        Err(e) if [ErrorKind::WouldBlock, ErrorKind::ConnectionRefused].contains(&e.kind()) => {
            Ok(None)
        }
        Err(e) => Err(e.into()),
    }
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let end = Instant::now() + Duration::from_secs(args.seconds);
    let camera = UdpSocket::bind(args.listen).with_context(|| args.listen.to_string())?;
    let receivers = UdpSocket::bind("127.0.0.1:0")?;
    for socket in [&camera, &receivers] {
        socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    }
    let mut buffer = [0; 65536];
    let mut from = None;
    while from.is_none() && Instant::now() < end {
        from = next(&camera, &mut buffer)?.map(|(_, from)| from);
    }
    let from = from.context("the camera sends nothing")?;
    let answers = std::thread::spawn({
        let (camera, receivers) = (camera.try_clone()?, receivers.try_clone()?);
        let first = args.to[0];
        move || -> anyhow::Result<()> {
            let mut buffer = [0; 65536];
            while Instant::now() < end {
                if let Some((length, who)) = next(&receivers, &mut buffer)?
                    && who == first
                {
                    camera.send_to(&buffer[..length], from)?;
                }
            }
            Ok(())
        }
    });
    let mut datagrams = 0_u64;
    while Instant::now() < end {
        if let Some((length, _)) = next(&camera, &mut buffer)? {
            datagrams += 1;
            for to in &args.to {
                receivers.send_to(&buffer[..length], to)?;
            }
        }
    }
    println!("{datagrams} datagrams, each to {} receivers", args.to.len());
    answers.join().expect("a panic is in the log")
}
