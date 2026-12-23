//! The way from the server to the owner of vswitcher.
//!
//! In one process a [`Link`] is a channel. Between two, one side listens at a unix socket ([`bind`], [`serve`])
//! and the other has a link that leads there ([`Link::to`]).

mod link;
mod socket;

pub use link::{Link, Reply, Request, Watch};
pub use socket::{bind, serve};
