//! The connection to vswitcher. It comes back by itself; how, is in `wstack-state`.

use vs_api::{Outcome, Vswitcher};
use wstack_state::page::{self, Notice, Page};

pub type Remote = page::Remote<Vswitcher>;

pub fn start() -> Remote {
    Remote::start(Page {
        client: concat!("page ", env!("CARGO_PKG_VERSION")).into(),
        version: env!("CARGO_PKG_VERSION"),
        status: "/api/status",
        words,
    })
}

fn words(notice: Notice<'_, Vswitcher>) -> String {
    let words = match notice {
        Notice::Refused(error) => vs_words::refused(error.code),
        Notice::Warned(warning) => vs_words::warned(*warning),
    };
    words.to_owned()
}

/// Whether vswitcher did what it was asked for.
pub fn is_done(answer: &Outcome) -> bool {
    matches!(answer, Outcome::Done(_))
}
