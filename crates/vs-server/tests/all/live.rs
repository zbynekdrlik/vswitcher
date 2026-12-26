//! The live picture of the multiview: from the program at the card to a page.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::StatusCode;
use tempfile::TempDir;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Bytes};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use vs_server::About;
use wstack_view::message::{Codec, Message, PictureHead, State};
use wstack_view::socket::Server;

async fn server(multiview: Option<PathBuf>) -> SocketAddr {
    let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
    let about = About {
        multiview,
        ..About::new("9.8.7", "test-box")
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = vs_server::router(about, simulator.unwrap().link);
    tokio::spawn(vs_server::serve(listener, router, std::future::pending()));
    address
}

fn path(address: SocketAddr) -> String {
    format!("{address}/api/v1/views/multiview/live")
}

/// Waits until a page gets a message that is wanted.
async fn until(address: SocketAddr, mut is_wanted: impl FnMut(&Message) -> bool) {
    let page = connect_async(format!("ws://{}", path(address))).await;
    let mut page = page.unwrap().0;
    let wanted = async {
        while let Some(message) = page.next().await {
            let bytes: Bytes = message.unwrap().into_data();
            if Message::decode(&bytes).is_ok_and(|message| is_wanted(&message)) {
                return;
            }
        }
        panic!("the server let the page go");
    };
    let came = timeout(Duration::from_secs(20), wanted).await;
    came.expect("it never came");
}

/// How the picture stands, as a page hears it first.
async fn first(page: &mut WebSocketStream<MaybeTlsStream<TcpStream>>) -> State {
    while let Some(message) = page.next().await {
        let bytes: Bytes = message.unwrap().into_data();
        if let Ok(Message::Status(state, _)) = Message::decode(&bytes)
            && state != State::Starting
        {
            return state;
        }
    }
    panic!("the server let the page go");
}

#[tokio::test]
async fn a_page_is_told_that_there_is_no_live_picture() {
    let address = server(None).await;
    until(address, |m| matches!(m, Message::Status(State::Off, _))).await;
    let folder = TempDir::new().unwrap();
    let address = server(Some(folder.path().join("nobody.sock"))).await;
    let is_told = |m: &Message| matches!(m, Message::Status(State::NoProgram, _));
    until(address, is_told).await;
}

#[tokio::test]
async fn a_page_gets_what_the_program_at_the_card_gives() {
    let folder = TempDir::new().unwrap();
    let socket = folder.path().join("multiview.sock");
    let card = Server::bind(&socket, None).unwrap();
    std::thread::spawn(move || {
        let server = card.accept().unwrap();
        let head = PictureHead {
            number: 7,
            codec: Codec::H264,
            key: true,
            width: 2560,
            height: 1440,
            grid_ns: 1,
            encoded_ns: 2,
        };
        while !server.gone() {
            server.send(&Message::Picture(head, b"picture"));
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let address = server(Some(socket)).await;
    let is_it = |m: &Message| matches!(m, Message::Picture(head, b"picture") if head.width == 2560);
    until(address, is_it).await;
}

/// Each takes a part of the network that the cameras need.
#[tokio::test]
async fn only_so_many_pages_get_it_and_the_next_one_when_one_of_them_goes() {
    let address = server(None).await;
    let url = format!("ws://{}", path(address));
    let mut pages = Vec::new();
    for _ in 0..16 {
        let mut page = connect_async(&url).await.unwrap().0;
        assert_eq!(first(&mut page).await, State::Off);
        pages.push(page);
    }
    let mut more = connect_async(&url).await.unwrap().0;
    assert_eq!(first(&mut more).await, State::Refused);
    drop(pages.pop());
    let came = async {
        loop {
            let mut page = connect_async(&url).await.unwrap().0;
            if first(&mut page).await == State::Off {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(20), came).await.unwrap();
}

/// People may not see it through a page from elsewhere either.
#[tokio::test]
async fn a_web_page_from_elsewhere_does_not_get_it() {
    let address = server(None).await;
    let url = format!("ws://{}", path(address));
    let mut request = url.into_client_request().unwrap();
    let origin = "https://example.com".parse().unwrap();
    request.headers_mut().insert("origin", origin);
    let Err(tungstenite::Error::Http(refused)) = connect_async(request).await else {
        panic!("it was let in");
    };
    assert_eq!(refused.status().as_u16(), StatusCode::FORBIDDEN.as_u16());
}

#[tokio::test]
async fn who_asks_without_a_websocket_is_told_so() {
    let address = server(None).await;
    let answer = reqwest::get(format!("http://{}", path(address))).await;
    assert_eq!(answer.unwrap().status(), StatusCode::BAD_REQUEST);
}
