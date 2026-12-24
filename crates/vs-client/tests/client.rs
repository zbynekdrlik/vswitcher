//! The connection to vswitcher: to the real server, and to one that misbehaves.

use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{WebSocketStream, accept_async};
use vs_api::{ChannelLevel, Command, ErrorCode, Level, Signal, State, Warning};
use vs_client::{News, Remote};
use vs_sim::Strih;

const LONG: Duration = Duration::from_secs(20);

struct Client {
    remote: Remote,
    news: Receiver<News>,
}

impl Client {
    fn of(address: &str) -> Self {
        let (sender, news) = channel();
        let tell = move |news| sender.send(news).is_ok();
        let remote = Remote::start("test", address.into(), tell).unwrap();
        Self { remote, news }
    }

    fn next(&self) -> News {
        self.news.recv_timeout(LONG).expect("no news")
    }

    fn state(&self) -> std::sync::Arc<State> {
        match self.next() {
            News::State(state) => state,
            other => panic!("{other:?}"),
        }
    }

    fn send(&self, command: Value) {
        let command: Command = serde_json::from_value(command).unwrap();
        self.remote.send(command);
    }
}

#[test]
fn it_follows_the_state_and_sends_commands() {
    let strih = Strih::start("127.0.0.1:0");
    let client = Client::of(&strih.address);
    let first = client.state();
    assert_eq!(first.program.as_str(), "cam1");

    client.send(json!({"name": "preview", "args": {"source": "cam5"}}));
    let second = client.state();
    assert_eq!(second.preview.as_str(), "cam5");
    assert_eq!(second.rev, first.rev + 1);
    // What did not change is still there.
    assert_eq!(second.views, first.views);

    client.send(json!({"name": "preview", "args": {"source": "cam99"}}));
    assert_eq!(client.next(), News::Refused(ErrorCode::UnknownSource));

    strih.set_signal("cam5", Signal::Lost);
    let lost = client.state();
    assert_eq!(lost.sources[4].signal, Signal::Lost);
    client.send(json!({"name": "take", "args": {"kind": "cut"}}));
    assert_eq!(client.state().program.as_str(), "cam5");
    assert_eq!(client.next(), News::Warned(Warning::NoSignal));
}

#[test]
fn it_comes_back_by_itself() {
    let strih = Strih::start("127.0.0.1:0");
    let address = strih.address.clone();
    let client = Client::of(&address);
    client.state();
    drop(strih);
    assert_eq!(client.next(), News::Away);
    // Nobody expects this one any more when vswitcher is there again.
    client.send(json!({"name": "take", "args": {"kind": "cut"}}));
    assert_eq!(client.next(), News::Away);

    let _strih = Strih::start(&address);
    let end = Instant::now() + LONG;
    let state = loop {
        match client.next() {
            News::State(state) => break state,
            other => assert!(other == News::Away && Instant::now() < end),
        }
    };
    assert_eq!(state.program.as_str(), "cam1");
    client.send(json!({"name": "preview", "args": {"source": "cam7"}}));
    let state = client.state();
    assert_eq!(
        (state.program.as_str(), state.preview.as_str()),
        ("cam1", "cam7")
    );
}

#[test]
fn it_ends_with_its_window() {
    let strih = Strih::start("127.0.0.1:0");
    let Client { remote, news } = Client::of(&strih.address);
    let end = Instant::now() + LONG;
    assert!(matches!(news.recv_timeout(LONG), Ok(News::State(_))));
    // Both ends of it are gone: nobody sends commands, nobody wants the news.
    drop((remote, news));
    let clients = || {
        std::fs::read_dir("/proc/self/task")
            .unwrap()
            .filter_map(|task| std::fs::read_to_string(task.ok()?.path().join("comm")).ok())
            .filter(|name| name.trim() == "remote")
            .count()
    };
    while clients() > 0 {
        assert!(Instant::now() < end, "its thread goes on");
        thread::sleep(Duration::from_millis(20));
    }
}

type Server = WebSocketStream<TcpStream>;

/// A server that does what it is told to.
fn pretend<F: Future<Output = ()> + Send>(
    talk: impl Fn(Server) -> F + Send + Sync + 'static,
) -> String {
    let runtime = Runtime::new().unwrap();
    let listener = runtime.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let address = listener.local_addr().unwrap().to_string();
    thread::spawn(move || {
        runtime.block_on(async {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                talk(accept_async(stream).await.unwrap()).await;
            }
        })
    });
    address
}

async fn say(server: &mut Server, message: Value) {
    let _ = server.send(Message::text(message.to_string())).await;
}

async fn hear(server: &mut Server) -> Value {
    loop {
        if let Message::Text(text) = server.next().await.unwrap().unwrap() {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

fn state(rev: u64, program: &str) -> Value {
    let setup = vs_desk::strih("test", "0.0.0");
    let mut state = vs_core::Switcher::new(setup).unwrap().state();
    state.rev = rev;
    state.program = program.into();
    json!({"type": "state", "state": state})
}

#[test]
fn it_asks_for_the_state_when_it_missed_a_change() {
    let address = pretend(async |mut server| {
        let hello = hear(&mut server).await;
        assert_eq!(hello["type"], "hello");
        let client = hello["client"].as_str().unwrap();
        assert!(client.starts_with("test "), "{client}");
        // A change before the state, something from a newer vswitcher, and then a change too far.
        let change = |rev: u64, program: &str| json!({"type": "change", "rev": rev, "set": {"program": program, "new": 1}});
        say(&mut server, change(5, "cam2")).await;
        assert_eq!(hear(&mut server).await, json!({"type": "state"}));
        say(&mut server, state(7, "cam3")).await;
        say(&mut server, json!({"type": "weather", "rain": true})).await;
        say(&mut server, change(8, "cam4")).await;
        say(&mut server, change(10, "cam5")).await;
        assert_eq!(hear(&mut server).await, json!({"type": "state"}));
        say(&mut server, state(10, "cam6")).await;
        std::future::pending::<()>().await;
    });
    let client = Client::of(&address);
    for (rev, program) in [(7, "cam3"), (8, "cam4"), (10, "cam6")] {
        let state = client.state();
        assert_eq!((state.rev, state.program.as_str()), (rev, program));
    }
}

#[test]
fn the_level_of_the_sound_goes_as_a_message_of_its_own() {
    let (heard, hears) = channel();
    let address = pretend(move |mut server| {
        let heard = heard.clone();
        async move {
            hear(&mut server).await;
            say(&mut server, state(1, "cam1")).await;
            heard.send(hear(&mut server).await).unwrap();
        }
    });
    let client = Client::of(&address);
    client.state();
    let channel = ChannelLevel {
        peak_db: -20.5,
        held_db: -9.0,
    };
    client.remote.clone().send_level(Level {
        channels: [channel; 2],
        lufs: Some(-16.0),
    });
    let channel = json!({"peakDb": -20.5, "heldDb": -9.0});
    let level = json!({"type": "level", "channels": [channel, channel], "lufs": -16.0});
    assert_eq!(hears.recv_timeout(LONG).unwrap(), level);
}

/// While a strih gets a new version, the recorder can be newer than the server.
#[test]
fn a_server_that_does_not_know_the_level_gets_no_more_of_them() {
    let (heard, hears) = channel();
    let address = pretend(move |mut server| {
        let heard = heard.clone();
        async move {
            hear(&mut server).await;
            say(&mut server, state(1, "cam1")).await;
            // Two are on their way before the first answer.
            for _ in 0..2 {
                heard.send(hear(&mut server).await).unwrap();
            }
            for _ in 0..2 {
                let error = json!({"code": "bad_request", "message": "?"});
                say(&mut server, json!({"type": "error", "error": error})).await;
            }
            say(&mut server, state(2, "cam2")).await;
            heard.send(hear(&mut server).await).unwrap();
        }
    });
    let client = Client::of(&address);
    client.state();
    let channel = ChannelLevel {
        peak_db: -20.5,
        held_db: -9.0,
    };
    let level = Level {
        channels: [channel; 2],
        lufs: None,
    };
    client.remote.send_level(level);
    client.remote.send_level(level);
    assert_eq!(client.state().program.as_str(), "cam2", "it is still there");
    client.remote.send_level(level);
    client.send(json!({"name": "take", "args": {"kind": "cut"}}));
    let kinds = [(); 3].map(|()| hears.recv_timeout(LONG).unwrap()["type"].clone());
    assert_eq!(kinds, ["level", "level", "command"]);
}

/// The operator tries it harder and harder when nothing happens.
#[test]
fn commands_do_not_hide_that_nothing_comes() {
    let address = pretend(async |mut server| {
        say(&mut server, state(1, "cam1")).await;
        while let Some(Ok(_)) = server.next().await {}
    });
    let client = Client::of(&address);
    client.state();
    let started = Instant::now();
    let news = loop {
        client.send(json!({"name": "take", "args": {"kind": "cut"}}));
        if let Ok(news) = client.news.recv_timeout(Duration::from_millis(500)) {
            break news;
        }
        assert!(started.elapsed() < LONG, "it does not see it");
    };
    assert_eq!(news, News::Away);
    assert!(started.elapsed() > Duration::from_millis(2500));
}

#[test]
fn a_server_that_is_silent_or_wrong_is_left() {
    let address = pretend(async |mut server| {
        say(&mut server, state(1, "cam1")).await;
        // It says that it lives, and then no more.
        for _ in 0..2 {
            tokio::time::sleep(Duration::from_secs(2)).await;
            say(&mut server, json!({"type": "alive", "rev": 1})).await;
        }
        while let Some(Ok(_)) = server.next().await {}
    });
    let client = Client::of(&address);
    client.state();
    let started = Instant::now();
    assert_eq!(client.next(), News::Away);
    let silence = started.elapsed();
    assert!(silence > Duration::from_millis(6500), "{silence:?}");

    for wrong in [
        "{",
        r#"{"type":"error","error":{"code":"bad_request","message":"?"}}"#,
    ] {
        let address = pretend(move |mut server| async move {
            say(&mut server, state(1, "cam1")).await;
            let _ = server.send(Message::text(wrong)).await;
            while let Some(Ok(_)) = server.next().await {}
        });
        let client = Client::of(&address);
        client.state();
        let started = Instant::now();
        assert_eq!(client.next(), News::Away, "{wrong}");
        let left = started.elapsed();
        assert!(left < Duration::from_millis(2500), "not at once: {left:?}");
        client.state();
    }
}
