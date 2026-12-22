//! Gives the stream of one camera to several receivers, to load the engine as all cameras do when only
//! some of them send. The first receiver answers the camera, the answers of the others go nowhere.
//!
//! `fan --listen 0.0.0.0:7002 --to 127.0.0.1:17002 --to 127.0.0.1:17001 --seconds 30`

use std::io::{self, IoSliceMut};
use std::net::SocketAddr;
use std::time::Duration;

use anyhow::Context;
use clap::Parser;
use quinn_udp::{RecvMeta, Transmit, UdpSocketState};
use tokio::io::Interest;
use tokio::net::UdpSocket;
use tokio::time::{Instant, timeout_at};

#[derive(Parser)]
struct Args {
    #[arg(long)]
    listen: SocketAddr,
    #[arg(long = "to", required = true)]
    to: Vec<SocketAddr>,
    #[arg(long, default_value_t = 30)]
    seconds: u64,
}

/// A socket that takes and sends many datagrams of a frame at once, as a network card does.
struct Socket {
    socket: UdpSocket,
    state: UdpSocketState,
    buffer: Vec<u8>,
}

/// What came with one call: its datagrams have `stride` bytes each, only the last may be shorter.
struct Train {
    from: SocketAddr,
    length: usize,
    stride: usize,
}

impl Socket {
    async fn bind(at: SocketAddr) -> anyhow::Result<Self> {
        let socket = UdpSocket::bind(at).await.with_context(|| at.to_string())?;
        let state = UdpSocketState::new((&socket).into())?;
        // A whole frame of a camera and more.
        state.set_recv_buffer_size((&socket).into(), 32 << 20)?;
        state.set_send_buffer_size((&socket).into(), 8 << 20)?;
        Ok(Self {
            socket,
            state,
            buffer: vec![0; 65536],
        })
    }

    async fn next(&mut self) -> io::Result<Train> {
        loop {
            self.socket.readable().await?;
            let mut meta = [RecvMeta::default()];
            let mut buffers = [IoSliceMut::new(&mut self.buffer)];
            let got = self.socket.try_io(Interest::READABLE, || {
                self.state
                    .recv((&self.socket).into(), &mut buffers, &mut meta)
            });
            let [meta] = meta;
            match got {
                Ok(_) => {
                    return Ok(Train {
                        from: meta.addr,
                        length: meta.len,
                        stride: meta.stride,
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
        }
    }

    async fn send(&self, bytes: &[u8], stride: usize, to: SocketAddr) -> io::Result<()> {
        let transmit = Transmit {
            destination: to,
            ecn: None,
            contents: bytes,
            segment_size: (stride < bytes.len()).then_some(stride),
            src_ip: None,
        };
        self.socket
            .async_io(Interest::WRITABLE, || {
                self.state.try_send((&self.socket).into(), &transmit)
            })
            .await
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let end = Instant::now() + Duration::from_secs(args.seconds);
    let mut camera = Socket::bind(args.listen).await?;
    let mut receivers = Socket::bind("127.0.0.1:0".parse()?).await?;
    let mut sender = None;
    let (mut trains, mut bytes) = (0_u64, 0_usize);
    let work = async {
        loop {
            tokio::select! {
                train = camera.next() => {
                    let Train { from, length, stride } = train?;
                    sender = Some(from);
                    trains += 1;
                    bytes += length;
                    for to in &args.to {
                        receivers.send(&camera.buffer[..length], stride, *to).await?;
                    }
                }
                train = receivers.next() => {
                    let Train { from, length, stride } = train?;
                    if let Some(sender) = sender && from == args.to[0] {
                        camera.send(&receivers.buffer[..length], stride, sender).await?;
                    }
                }
            }
        }
    };
    let ended: Result<io::Result<()>, _> = timeout_at(end, work).await;
    if let Ok(ended) = ended {
        ended?;
    }
    println!(
        "{trains} trains, {bytes} bytes, each to {} receivers",
        args.to.len()
    );
    Ok(())
}
