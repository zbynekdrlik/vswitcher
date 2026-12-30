//! The sound of the program: from the one who has it to the pages that listen.

use std::f32::consts::TAU;
use std::path::PathBuf;
use std::time::Duration;

use futures_util::StreamExt;
use opus::{Channels, Decoder};
use reqwest::StatusCode;
use tempfile::TempDir;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream, UnixListener, UnixStream};
use tokio::time::{Instant, sleep, timeout};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use vs_server::{About, Sound};

const LIMIT: Duration = Duration::from_secs(20);
/// Samples of 10 ms.
const PART: usize = 480;
const NOBODY: &str = "zvuk nejde, časť vswitchera, ktorá ho prijíma, nebeží";
const NOTHING: &str = "zvuk z pultu neprichádza";

/// The address of a server that takes the sound there.
async fn server(sound: Option<PathBuf>) -> String {
    let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
    let about = About {
        sound: sound.map(Sound::At),
        ..About::new("9.8.7", "test-box")
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = vs_server::router(about, simulator.unwrap().link);
    tokio::spawn(vs_server::serve(listener, router, std::future::pending()));
    format!("{address}/api/v1/listen/program")
}

pub struct Page {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    /// How many came.
    texts: usize,
}

impl Page {
    pub async fn open(path: &str) -> Self {
        let (socket, _) = connect_async(format!("ws://{path}")).await.unwrap();
        Self { socket, texts: 0 }
    }

    async fn next(&mut self) -> Message {
        let next = timeout(LIMIT, self.socket.next()).await;
        let next = next.expect("nothing comes").unwrap().unwrap();
        self.texts += usize::from(next.is_text());
        next
    }

    /// Until this text comes, and no sound before it.
    async fn is_told(&mut self, wanted: &str) {
        loop {
            match self.next().await {
                Message::Text(text) if text.as_str() == wanted => return,
                Message::Binary(_) => panic!("there is sound, and not: {wanted}"),
                _ => {}
            }
        }
    }

    /// How loud left and right are in the next so many packets, without the first ones: a decoder begins softly.
    pub async fn hears(&mut self, packets: usize) -> [f32; 2] {
        let mut decoder = Decoder::new(48_000, Channels::Stereo).unwrap();
        let (mut peaks, mut came) = ([0.0f32; 2], 0);
        while came < packets {
            let packet = match self.next().await {
                Message::Binary(packet) => packet,
                Message::Text(text) if came > 5 => {
                    assert_eq!(text.as_str(), "", "there is sound");
                    continue;
                }
                _ => continue,
            };
            let mut sound = [[0.0; 2]; 2 * PART];
            let samples = decoder.decode_float(&packet, sound.as_flattened_mut(), false);
            assert_eq!(samples.unwrap(), 2 * PART);
            came += 1;
            if came > 5 {
                for (n, x) in sound.as_flattened().iter().enumerate() {
                    peaks[n % 2] = peaks[n % 2].max(x.abs());
                }
            }
        }
        peaks
    }
}

/// A tone, half as loud on the right, until the other side is gone.
pub async fn play(listener: &mut UnixStream) -> std::io::Result<()> {
    loop {
        let wave = |n: usize| 0.5 * (TAU * (n % 48) as f32 / 48.0).sin();
        let sound = (0..PART).flat_map(|n| [wave(n), wave(n) / 2.0]);
        let bytes: Vec<_> = sound.flat_map(f32::to_le_bytes).collect();
        // Where one message ends says nothing.
        for piece in bytes.chunks(1001) {
            listener.write_all(piece).await?;
        }
        sleep(Duration::from_millis(10)).await;
    }
}

fn near(is: f32, wanted: f32) -> bool {
    (is - wanted).abs() < 0.05
}

#[tokio::test]
async fn all_pages_hear_the_program_and_it_is_taken_once_while_somebody_listens() {
    let folder = TempDir::new().unwrap();
    let socket = folder.path().join("sound.sock");
    let media = UnixListener::bind(&socket).unwrap();
    let path = server(Some(socket)).await;
    let nobody = timeout(Duration::from_millis(300), media.accept()).await;
    assert!(nobody.is_err(), "nobody listens yet");

    for _ in 0..2 {
        let mut pages = [Page::open(&path).await, Page::open(&path).await];
        let (mut listener, _) = timeout(LIMIT, media.accept()).await.unwrap().unwrap();
        let hears = async {
            for page in &mut pages {
                let [left, right] = page.hears(20).await;
                assert!(near(left, 0.5) && near(right, 0.25), "{left} {right}");
            }
        };
        let other = async {
            tokio::select! {
                _ = media.accept() => panic!("it is taken twice"),
                ended = play(&mut listener) => panic!("{ended:?}"),
            }
        };
        tokio::select! {
            () = hears => {}
            () = other => {}
        }
        drop(pages);
        // Nobody listens any more.
        let ended = timeout(LIMIT, play(&mut listener)).await;
        assert!(ended.expect("it is still taken").is_err());
    }
}

/// Pages say that they are there by answering pings, and one that does not gets nothing after a while.
#[tokio::test]
async fn a_page_that_answers_hears_the_program_for_as_long_as_it_wants() {
    let folder = TempDir::new().unwrap();
    let socket = folder.path().join("sound.sock");
    let media = UnixListener::bind(&socket).unwrap();
    let mut page = Page::open(&server(Some(socket)).await).await;
    let (mut listener, _) = timeout(LIMIT, media.accept()).await.unwrap().unwrap();
    let start = Instant::now();
    let hears = async {
        while start.elapsed() < Duration::from_secs(8) {
            page.hears(20).await;
        }
        // One a second, and those of the beginning.
        let most = start.elapsed().as_secs() as usize + 4;
        assert!(page.texts <= most, "{} texts beside the sound", page.texts);
    };
    tokio::select! {
        ended = play(&mut listener) => panic!("{ended:?}"),
        () = hears => {}
    }
}

#[tokio::test]
async fn a_page_is_told_why_there_is_no_sound_until_it_comes() {
    let folder = TempDir::new().unwrap();
    let socket = folder.path().join("sound.sock");
    let path = server(Some(socket.clone())).await;
    let mut page = Page::open(&path).await;
    page.is_told(NOBODY).await;

    let media = UnixListener::bind(&socket).unwrap();
    let (mut listener, _) = timeout(LIMIT, media.accept()).await.unwrap().unwrap();
    page.is_told(NOTHING).await;
    // Again and again, because a page takes a silence for a dead connection.
    page.is_told(NOTHING).await;
    tokio::select! {
        ended = play(&mut listener) => panic!("{ended:?}"),
        [left, _] = page.hears(20) => assert!(near(left, 0.5), "{left}"),
    }

    drop(listener);
    drop(media);
    while page.next().await != Message::text(NOBODY) {}
}

/// A server that nobody told where the sound is.
#[tokio::test]
async fn without_a_place_for_the_sound_a_page_is_told_that_there_is_none() {
    let mut page = Page::open(&server(None).await).await;
    page.is_told(NOBODY).await;
}

#[tokio::test]
async fn a_web_page_from_elsewhere_hears_nothing() {
    let path = server(None).await;
    let mut request = format!("ws://{path}").into_client_request().unwrap();
    let origin = "https://example.com".parse().unwrap();
    request.headers_mut().insert("origin", origin);
    let Err(tungstenite::Error::Http(refused)) = connect_async(request).await else {
        panic!("it was let in");
    };
    assert_eq!(refused.status().as_u16(), StatusCode::FORBIDDEN.as_u16());

    let answer = reqwest::get(format!("http://{path}")).await;
    assert_eq!(answer.unwrap().status(), StatusCode::BAD_REQUEST);
}
