//! The icon of vswitcher in the bar of the strih: how it is, and a way to its page. Ours is only its picture, the
//! rest is `wstack-tray`.

use std::process::ExitCode;

use clap::Parser;
use tracing_subscriber::EnvFilter;
use wstack_tray::Application;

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

/// What gives a pixel its colour, and none where the picture is clear.
type Pixel = fn(u32, u32) -> Option<[u8; 3]>;

fn icon(args: &Args) -> Application<'_, Pixel> {
    Application {
        name: "vswitcher",
        program: env!("CARGO_BIN_NAME"),
        server: &args.server,
        page: args.url.as_deref(),
        picture: pixel,
    }
}

/// Preview and program over the buttons, as in the icon of the page.
fn pixel(x: u32, y: u32) -> Option<[u8; 3]> {
    const PREVIEW: [u8; 3] = [0x36, 0xd6, 0x7a];
    const PROGRAM: [u8; 3] = [0xff, 0x3b, 0x30];
    const BUTTONS: [u8; 3] = [0x4e, 0xcd, 0xc4];
    match (x, y) {
        (2..15, 5..16) => Some(PREVIEW),
        (17..30, 5..16) => Some(PROGRAM),
        (2..30, 19..27) => Some(BUTTONS),
        _ => None,
    }
}

fn main() -> ExitCode {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
    if let Err(error) = icon(&Args::parse()).run() {
        // Also when there is an icon already. systemd tries it again, so the bar has one also when the other, started
        // by hand, has ended.
        eprintln!("Error: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_opens_the_address_that_others_can_open_too() {
        let args = |more: &[&str]| Args::parse_from([&["vswitcher-tray"], more].concat());
        let given = args(&["--server", "strih:1", "--url", "https://vswitcher.example/"]);
        let icon = icon(&given);
        assert_eq!([icon.name, icon.program], ["vswitcher", "vswitcher-tray"]);
        assert_eq!(icon.server, "strih:1");
        assert_eq!(icon.page, Some("https://vswitcher.example/"));

        let alone = args(&[]);
        let icon = super::icon(&alone);
        assert_eq!((icon.server, icon.page), ("127.0.0.1:8780", None));
    }

    #[test]
    fn the_picture_is_preview_and_program_over_the_buttons() {
        let size = Application::<Pixel>::SIZE;
        let rows = (0..size).map(|y| {
            let letter = |x| match pixel(x, y) {
                None => '.',
                Some([red, green, _]) if red > green => 'r',
                // The buttons have as much of blue as of green.
                Some([_, green, blue]) if green > blue + 50 => 'g',
                Some(_) => 'b',
            };
            (0..size).map(letter).collect::<String>()
        });
        let clear = "................................";
        let views = "..ggggggggggggg..rrrrrrrrrrrrr..";
        let buttons = "..bbbbbbbbbbbbbbbbbbbbbbbbbbbb..";
        let parts = [
            (clear, 5),
            (views, 11),
            (clear, 3),
            (buttons, 8),
            (clear, 5),
        ];
        let expected = parts.map(|(row, times)| vec![row; times]).concat();
        assert_eq!(rows.collect::<Vec<_>>(), expected);
    }
}
