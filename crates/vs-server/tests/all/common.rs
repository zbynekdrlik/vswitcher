//! A real server with a real vswitcher behind it, and clients that talk to it over the network.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use vs_server::{Identity, Link};
use vs_sim::{Control, Simulator};

pub struct Server {
    pub address: SocketAddr,
    pub link: Link,
    pub control: Control,
}

pub async fn listen(link: Link) -> SocketAddr {
    serve(link, TcpListener::bind("127.0.0.1:0").await.unwrap())
}

/// A server for which the network holds only a few messages, see [`Client::connect_narrow`].
pub fn listen_narrow(link: Link) -> SocketAddr {
    let socket = TcpSocket::new_v4().unwrap();
    socket.set_send_buffer_size(4096).unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    serve(link, socket.listen(8).unwrap())
}

fn serve(link: Link, listener: TcpListener) -> SocketAddr {
    let identity = Identity {
        version: "9.8.7".into(),
        box_name: "test-box".into(),
    };
    let address = listener.local_addr().unwrap();
    let router = vs_server::router(identity, link);
    tokio::spawn(vs_server::serve(listener, router, std::future::pending()));
    address
}

pub async fn server() -> Server {
    server_with(None).await
}

/// A server that keeps its settings in `store`.
pub async fn server_with(store: Option<PathBuf>) -> Server {
    let simulator: Simulator = vs_sim::start(vs_sim::strih("test-box"), store)
        .await
        .unwrap();
    Server {
        address: listen(simulator.link.clone()).await,
        control: Control::from(&simulator),
        link: simulator.link,
    }
}

impl Server {
    pub async fn get(&self, path: &str) -> (u16, Value) {
        self.send("GET", path, None).await
    }

    pub async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.send("POST", path, Some(body)).await
    }

    pub async fn send(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        ask(self.address, method, path, body).await
    }

    pub async fn connect(&self) -> Client {
        Client::connect(self.address).await
    }
}

/// `path` is under `/api/v1`.
pub async fn ask(
    address: SocketAddr,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let url = format!("http://{address}/api/v1{path}");
    let mut request = reqwest::Client::new().request(method.parse().unwrap(), url);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let answer = request.send().await.unwrap();
    (answer.status().as_u16(), answer.json().await.unwrap())
}

pub struct Client(pub WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Client {
    pub async fn connect(address: SocketAddr) -> Self {
        let url = format!("ws://{address}/api/v1/ws");
        Self(tokio_tungstenite::connect_async(url).await.unwrap().0)
    }

    /// A client for which the network holds only a few messages.
    pub async fn connect_narrow(address: SocketAddr) -> Self {
        let socket = TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(4096).unwrap();
        let stream = MaybeTlsStream::Plain(socket.connect(address).await.unwrap());
        let url = format!("ws://{address}/api/v1/ws");
        let connected = tokio_tungstenite::client_async(url, stream).await;
        Self(connected.unwrap().0)
    }

    pub async fn say(&mut self, message: Value) {
        self.say_text(&message.to_string()).await;
    }

    pub async fn say_text(&mut self, text: &str) {
        self.0.send(Message::text(text)).await.unwrap();
    }

    /// The next message, or none when the server has closed the connection.
    pub async fn try_next(&mut self) -> Option<Value> {
        loop {
            let message = timeout(Duration::from_secs(5), self.0.next())
                .await
                .expect("nothing came for 5 seconds");
            match message {
                Some(Ok(Message::Text(text))) => return Some(serde_json::from_str(&text).unwrap()),
                Some(Ok(Message::Close(_)) | Err(_)) | None => return None,
                Some(Ok(_)) => {}
            }
        }
    }

    /// The next message that is not a sign of life.
    pub async fn next(&mut self) -> Value {
        let other = async {
            loop {
                let message = self.try_next().await.expect("the server hung up");
                if message["type"] != "alive" {
                    return message;
                }
            }
        };
        timeout(Duration::from_secs(5), other)
            .await
            .expect("only signs of life for 5 seconds")
    }

    pub async fn command(&mut self, id: &str, name: &str, args: Value) {
        self.say(json!({"type": "command", "id": id, "name": name, "args": args}))
            .await;
    }
}
