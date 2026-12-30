//! The live pictures of the multiview and of the cameras: from the program at the card to a page.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use reqwest::StatusCode;
use serde_json::json;
use tempfile::TempDir;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Bytes};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use vs_api::Change;
use vs_link::{Link, Request, Watch};
use vs_server::About;
use wstack_view::message::{Ask, Codec, Message, PictureHead, State};
use wstack_view::socket::Server;

async fn server(multiview: Option<PathBuf>) -> SocketAddr {
    let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
    let about = About {
        multiview,
        ..About::new("9.8.7", "test-box")
    };
    listen(about, simulator.unwrap().link).await
}

async fn listen(about: About, link: Link) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = vs_server::router(about, link);
    tokio::spawn(vs_server::serve(listener, router, std::future::pending()));
    address
}

fn path(address: SocketAddr) -> String {
    format!("{address}/api/v1/views/multiview/live")
}

fn camera(address: SocketAddr, id: &str) -> String {
    format!("{address}/api/v1/cameras/{id}/live")
}

/// Waits until a page gets a message that is wanted.
async fn until(path: String, mut is_wanted: impl FnMut(&Message) -> bool) {
    let page = connect_async(format!("ws://{path}")).await;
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
pub async fn first(page: &mut WebSocketStream<MaybeTlsStream<TcpStream>>) -> State {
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
    for path in [path(address), camera(address, "cam4")] {
        until(path, |m| matches!(m, Message::Status(State::Off, _))).await;
    }
    let folder = TempDir::new().unwrap();
    let address = server(Some(folder.path().join("nobody.sock"))).await;
    for path in [path(address), camera(address, "cam4")] {
        let is_told = |m: &Message| matches!(m, Message::Status(State::NoProgram, _));
        until(path, is_told).await;
    }
}

/// Gives pictures of this width at a socket, as `vswitcher-live` does.
fn give(socket: &Path, width: u16) {
    let card = Server::bind(socket, None).unwrap();
    std::thread::spawn(move || {
        let server = card.accept().unwrap();
        let head = PictureHead {
            number: 7,
            codec: Codec::H264,
            key: true,
            width,
            height: 1440,
            grid_ns: 1,
            encoded_ns: 2,
        };
        while !server.gone() {
            server.send(&Message::Picture(head, b"picture"));
            std::thread::sleep(Duration::from_millis(5));
        }
    });
}

#[tokio::test]
async fn a_page_gets_what_the_program_at_the_card_gives() {
    let folder = TempDir::new().unwrap();
    let socket = folder.path().join("multiview.sock");
    // The multiview, and two cameras beside it.
    let pictures = [
        ("multiview", 2560),
        ("camera-cam1", 1280),
        ("camera-cam4", 1920),
    ];
    for (name, width) in pictures {
        give(&folder.path().join(format!("{name}.sock")), width);
    }
    let address = server(Some(socket)).await;
    let is = |width: u16| move |m: &Message| matches!(m, Message::Picture(head, b"picture") if head.width == width);
    until(path(address), is(2560)).await;
    until(camera(address, "cam4"), is(1920)).await;
    until(camera(address, "cam1"), is(1280)).await;
}

#[tokio::test]
async fn only_a_camera_has_a_live_picture_of_its_own() {
    let address = server(None).await;
    for id in ["bible", "moderatori", "cam99", "program"] {
        let path = camera(address, id);
        let Err(tungstenite::Error::Http(refused)) = connect_async(format!("ws://{path}")).await
        else {
            panic!("{id} was let in");
        };
        assert_eq!(
            refused.status().as_u16(),
            StatusCode::NOT_FOUND.as_u16(),
            "{id}"
        );
    }
}

/// Each takes a part of the network that the cameras need.
#[tokio::test]
async fn only_so_many_pages_get_it_and_the_next_one_when_one_of_them_goes() {
    let address = server(None).await;
    let url = format!("ws://{}", path(address));
    let mut pages = Vec::new();
    // Those who look at a camera take the places too.
    let of_camera = format!("ws://{}", camera(address, "cam4"));
    for url in [&url, &of_camera].into_iter().cycle().take(16) {
        let mut page = connect_async(url).await.unwrap().0;
        assert_eq!(first(&mut page).await, State::Off);
        pages.push(page);
    }
    for url in [&url, &of_camera] {
        let mut more = connect_async(url).await.unwrap().0;
        assert_eq!(first(&mut more).await, State::Refused);
    }
    let mut more = connect_async(&url).await.unwrap().0;
    assert_eq!(first(&mut more).await, State::Refused);
    // A page whose questions nobody answers takes the server for gone, and says that instead of the reason.
    for asked in [5, 6] {
        let question = Ask::Clock(asked).encode();
        more.send(tungstenite::Message::binary(question))
            .await
            .unwrap();
        let answer = timeout(Duration::from_secs(20), more.next()).await.unwrap();
        let answer = answer.unwrap().unwrap().into_data();
        let answer = Message::decode(&answer).unwrap();
        assert!(
            matches!(answer, Message::Clock { asked: it, .. } if it == asked),
            "{answer:?}"
        );
    }
    // It comes again by itself, and now there is a place.
    drop(pages.pop());
    let ended = async { while more.next().await.is_some_and(|word| word.is_ok()) {} };
    timeout(Duration::from_secs(20), ended).await.unwrap();
    let mut page = connect_async(&url).await.unwrap().0;
    assert_eq!(first(&mut page).await, State::Off);
}

/// The card encodes only so many pictures at once, and the recordings need some of them.
#[tokio::test]
async fn only_so_many_different_cameras_are_seen_and_the_next_one_when_one_of_them_goes() {
    let address = server(None).await;
    let look = async |path: String| {
        let mut page = connect_async(format!("ws://{path}")).await.unwrap().0;
        let state = first(&mut page).await;
        (page, state)
    };
    let mut pages = Vec::new();
    for id in ["cam1", "cam4", "cam5", "cam4"] {
        let (page, state) = look(camera(address, id)).await;
        assert_eq!(state, State::Off, "{id}");
        pages.push(page);
    }
    let (_, state) = look(path(address)).await;
    assert_eq!(state, State::Off, "the multiview is always there");
    let (mut more, state) = look(camera(address, "cam6")).await;
    assert_eq!(state, State::Refused);
    // Somebody else still looks at camera 4.
    drop(pages.pop());
    let (page, state) = look(camera(address, "cam4")).await;
    assert_eq!(state, State::Off);
    drop(page);
    let (_, state) = look(camera(address, "cam7")).await;
    assert_eq!(state, State::Refused);
    // Nobody looks at camera 5 any more. The page that waits comes again by itself.
    drop(pages.pop());
    let ended = async { while more.next().await.is_some_and(|word| word.is_ok()) {} };
    timeout(Duration::from_secs(20), ended).await.unwrap();
    let (_, state) = look(camera(address, "cam6")).await;
    assert_eq!(state, State::Off);
}

/// The card encodes only so many pictures at once.
#[tokio::test]
async fn a_recording_that_the_card_refuses_goes_before_the_pages() {
    let folder = TempDir::new().unwrap();
    let simulator = vs_sim::start(vs_sim::strih("test-box"), None).await;
    let state = simulator.unwrap().link.watch().await.unwrap().state;
    let (link, mut requests) = Link::new();
    let (changes, _) = tokio::sync::broadcast::channel(8);
    let tell = changes.clone();
    tokio::spawn(async move {
        while let Some(request) = requests.recv().await {
            let Request::Watch { reply } = request else {
                panic!("the live picture needs no {request:?}");
            };
            let changes = changes.subscribe();
            let state = state.clone();
            drop(reply.send(Watch { state, changes }));
        }
    });
    let about = About {
        multiview: Some(folder.path().join("nobody.sock")),
        ..About::new("9.8.7", "test-box")
    };
    let address = listen(about, link).await;
    let mut pages = Vec::new();
    for path in [path(address), camera(address, "cam4")] {
        pages.push(connect_async(format!("ws://{path}")).await.unwrap().0);
    }
    let mut until = async |wanted: State| {
        for page in &mut pages {
            let come = async { while first(page).await != wanted {} };
            timeout(Duration::from_secs(20), come).await.unwrap();
        }
    };
    until(State::NoProgram).await;
    let alert = |reason: &str| {
        let alert = json!([{ "code": "not_recording", "text": "x", "reason": reason }]);
        let set = serde_json::Map::from_iter([("alerts".to_owned(), alert)]);
        let change = Change {
            rev: 1,
            at_ms: None,
            set,
        };
        tell.send(change).unwrap();
    };
    alert("cannot_encode");
    until(State::Off).await;
    // It would not help a disk.
    alert("disk_full");
    until(State::NoProgram).await;
}

/// People may not see it through a page from elsewhere either.
#[tokio::test]
async fn a_web_page_from_elsewhere_does_not_get_it() {
    let address = server(None).await;
    for path in [path(address), camera(address, "cam4")] {
        let mut request = format!("ws://{path}").into_client_request().unwrap();
        let origin = "https://example.com".parse().unwrap();
        request.headers_mut().insert("origin", origin);
        let Err(tungstenite::Error::Http(refused)) = connect_async(request).await else {
            panic!("it was let in");
        };
        assert_eq!(refused.status().as_u16(), StatusCode::FORBIDDEN.as_u16());
    }
}

#[tokio::test]
async fn who_asks_without_a_websocket_is_told_so() {
    let address = server(None).await;
    for path in [path(address), camera(address, "cam4")] {
        let answer = reqwest::get(format!("http://{path}")).await;
        assert_eq!(answer.unwrap().status(), StatusCode::BAD_REQUEST);
    }
}
