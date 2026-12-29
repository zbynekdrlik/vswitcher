//! The real Chromium, drawing on the processor what a pretended vswitcher wants. What it does with pages that
//! misbehave is tested where it is made, in `web-chromium` of vstack.
//!
//! `cargo test -p vs-pages --features chromium --test chromium`

use std::collections::HashMap;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use axum::Router;
use axum::response::Html;
use axum::routing::get;
use serde_json::json;
use vs_pages::follow;
use vs_sim::Strih;
use web_chromium::{Setup, Wishes};
use web_source::{Shot, Size, Wall};

const LONG: Duration = Duration::from_secs(60);
const SIZE: Size = Size {
    width: 640,
    height: 360,
};
/// As Chromium gives them: blue, green, red, and how much it covers.
const CLEAR: Pixel = [0; 4];
const RED: Pixel = [0, 0, 255, 255];
const BLUE: Pixel = [255, 0, 0, 255];

type Pixel = [u8; 4];

/// Keeps what every page shows.
#[derive(Clone, Default)]
struct Kept(Arc<Mutex<HashMap<String, Page>>>);

struct Page {
    address: String,
    size: Size,
    bgra: Vec<u8>,
}

impl Page {
    fn at(&self, x: u32, y: u32) -> Pixel {
        let start = ((y * self.size.width + x) * 4) as usize;
        self.bgra[start..][..4].try_into().unwrap()
    }
}

impl Wall for Kept {
    fn show(&mut self, name: &str, address: &str, picture: &Shot, _: i64) -> anyhow::Result<()> {
        let Shot::Memory { size, bgra } = picture else {
            anyhow::bail!("it comes from a card");
        };
        let page = Page {
            address: address.into(),
            size: *size,
            bgra: bgra.to_vec(),
        };
        self.0.lock().unwrap().insert(name.into(), page);
        Ok(())
    }

    fn keep_only(&mut self, is_wanted: &dyn Fn(&str) -> bool) {
        self.0.lock().unwrap().retain(|name, _| is_wanted(name));
    }
}

/// A web server with one page: a box of 100 times 50, red the first time and blue from then on.
fn serve() -> String {
    let times = Arc::new(AtomicU32::new(0));
    let page = move || async move {
        let colour = match times.fetch_add(1, Ordering::Relaxed) {
            0 => "red",
            _ => "blue",
        };
        let style = format!("width:100px;height:50px;background:{colour}");
        Html(format!("<body style='margin:0'><div style='{style}'>"))
    };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            let router = Router::new().route("/box", get(page));
            axum::serve(listener, router).await.unwrap();
        });
    });
    format!("http://{address}/box")
}

fn wait(what: &str, is: impl Fn() -> bool) {
    let start = Instant::now();
    while !is() {
        assert!(start.elapsed() < LONG, "waited in vain: {what}");
        sleep(Duration::from_millis(5));
    }
    println!("{what} after {:?}", start.elapsed());
}

fn pages_are_drawn_as_vswitcher_wants(strih: &Strih, wall: &Kept) {
    let address = serve();
    let shows = |colour: Pixel, width: u32, height: u32| {
        let pages = wall.0.lock().unwrap();
        pages.get("bible").is_some_and(|page| {
            page.address == address
                && [page.at(0, 0), page.at(width - 1, height - 1)] == [colour; 2]
                && [page.at(width + 1, 0), page.at(0, height + 1)] == [CLEAR; 2]
        })
    };
    strih.set_address("bible", &address, None);
    wait("the page", || shows(RED, 100, 50));
    let reload = json!({"name": "reload", "args": {"source": "bible"}});
    strih.command(serde_json::from_value(reload).unwrap());
    wait("the page, loaded again", || shows(BLUE, 100, 50));
    strih.set_address("bible", &address, Some(360));
    wait("the page, drawn larger", || shows(BLUE, 360, 180));
    strih.set_address("bible", "", None);
    wait("no page", || wall.0.lock().unwrap().is_empty());
}

fn main() -> ExitCode {
    if let Some(code) = web_chromium::helper() {
        return code;
    }
    tracing_subscriber::fmt().with_ansi(false).init();
    let store = tempfile::tempdir().unwrap();
    let strih = Strih::start("127.0.0.1:0");
    // They are where the program is, and the tests are somewhere deeper.
    let own = std::env::current_exe().unwrap();
    let files = (own.ancestors()).find(|place| place.join("icudtl.dat").exists());
    let setup = Setup {
        store: store.path().into(),
        files: Some(files.expect("the files of Chromium").into()),
        on_processor: true,
        size: SIZE,
    };
    let wishes = Wishes::default();
    let all = wishes.clone();
    let _remote = follow(strih.address.clone(), move |pages| all.set(pages)).unwrap();
    let wall = Kept::default();
    let kept = wall.clone();
    // Chromium has the first thread, and it starts only once in a process.
    thread::spawn(move || {
        let test = || pages_are_drawn_as_vswitcher_wants(&strih, &kept);
        let test = std::panic::catch_unwind(std::panic::AssertUnwindSafe(test));
        drop(store);
        let said = match test {
            Ok(()) => "All of it works.",
            Err(_) => "It failed.",
        };
        println!("{said}");
        std::process::exit(i32::from(test.is_err()));
    });
    let Err(why) = web_chromium::run(&setup, &wishes, wall, None);
    println!("{why:#}");
    std::process::exit(1)
}
