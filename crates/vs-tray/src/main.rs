//! The icon of vswitcher in the bar of the strih: how it is, and a way to its page.

use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use anyhow::Context;
use clap::Parser;
use glib::ControlFlow;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use vs_tray::{SIZE, Seen, ask, browser, colour, icon, words};

/// How often the server is asked.
const EVERY: Duration = Duration::from_secs(2);
/// How often the window system hears what is new.
const TICK: Duration = Duration::from_millis(100);

/// The icon of vswitcher in the bar: how it is, and a way to its page
#[derive(Parser)]
#[command(name = env!("CARGO_BIN_NAME"), version)]
struct Args {
    /// The host and port of vswitcher.
    #[arg(long, default_value = "127.0.0.1:8780")]
    server: String,
    /// The address of the page that is opened and copied. Without it, the one of the server.
    #[arg(long)]
    url: Option<String>,
}

fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
    let Args { server, url } = Args::parse();
    let url = url.unwrap_or_else(|| format!("http://{server}/"));
    glib::set_prgname(Some("vswitcher-tray"));
    glib::set_application_name("vswitcher");
    gtk::init().context("there is no desktop")?;
    let tray = Tray::new(url)?;
    let (say, news) = channel();
    thread::spawn(move || {
        // Until the icon has ended.
        while say
            .send(ask(&server).inspect_err(|e| tracing::debug!("{e}")).ok())
            .is_ok()
        {
            thread::sleep(EVERY);
        }
    });
    tray.run(news);
    Ok(())
}

struct Tray {
    url: String,
    icon: TrayIcon,
    how: MenuItem,
    open: MenuItem,
    copy: MenuItem,
    exit: MenuItem,
}

impl Tray {
    fn new(url: String) -> anyhow::Result<Self> {
        let item = |text: &str| MenuItem::new(text, true, None);
        let how = MenuItem::new("vswitcher", false, None);
        let (open, copy) = (item("Otvoriť vswitcher"), item("Kopírovať adresu"));
        let exit = item("Skryť ikonu (vswitcher beží ďalej)");
        let line = PredefinedMenuItem::separator;
        let menu = Menu::with_items(&[&how, &line(), &open, &copy, &line(), &exit])?;
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon(picture(&None)?)
            // The usual one is shared by all icons of this library, and each would write over the others.
            .with_temp_dir_path(glib::user_runtime_dir().join("vswitcher-tray"))
            .build()
            .context("the icon cannot be shown")?;
        Ok(Self {
            url,
            icon,
            how,
            open,
            copy,
            exit,
        })
    }

    /// Until somebody hides the icon.
    fn run(self, news: Receiver<Seen>) {
        let mut last = None;
        glib::timeout_add_local(TICK, move || {
            for seen in news.try_iter() {
                if last.as_ref() == Some(&seen) {
                    continue;
                }
                // What could not be shown is tried again with the next answer.
                if self.show(&seen) {
                    last = Some(seen);
                }
            }
            while let Ok(MenuEvent { id }) = MenuEvent::receiver().try_recv() {
                if id == *self.open.id() {
                    open(&self.url);
                } else if id == *self.copy.id() {
                    gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).set_text(&self.url);
                    info!("copied {}", self.url);
                } else if id == *self.exit.id() {
                    info!("hidden");
                    gtk::main_quit();
                    return ControlFlow::Break;
                }
            }
            ControlFlow::Continue
        });
        gtk::main();
    }

    /// Whether it is shown now.
    fn show(&self, seen: &Seen) -> bool {
        let words = words(seen);
        info!("{words}");
        // One of them alone would underline the letter after it.
        self.how.set_text(words.replace('&', "&&"));
        let shown = picture(seen).and_then(|picture| Ok(self.icon.set_icon(Some(picture))?));
        shown
            .inspect_err(|e| warn!("the icon stays as it was: {e:#}"))
            .is_ok()
    }
}

fn picture(seen: &Seen) -> anyhow::Result<Icon> {
    Ok(Icon::from_rgba(icon(colour(seen)), SIZE, SIZE)?)
}

fn open(url: &str) {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let (program, before) = browser(&path, |program| program.is_file());
    info!("{} opens {url}", program.display());
    let mut command = if is_a_service() {
        // What a service starts ends with it, and the browser has to outlive the icon.
        let mut command = Command::new("systemd-run");
        command.args(["--user", "--scope", "--collect", "--quiet", "--"]);
        command.arg(&program);
        command
    } else {
        Command::new(&program)
    };
    match command.args(before).arg(url).spawn() {
        // Somebody has to hear that it ended.
        Ok(mut child) => drop(thread::spawn(move || child.wait())),
        Err(e) => warn!("{}: {e}", command.get_program().display()),
    }
}

/// Whether systemd has started this very process.
fn is_a_service() -> bool {
    std::env::var("SYSTEMD_EXEC_PID").is_ok_and(|id| id == std::process::id().to_string())
}
