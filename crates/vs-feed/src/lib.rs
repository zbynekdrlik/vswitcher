//! Takes one of the pictures that vswitcher offers on the graphics card. The programs that show one use it:
//! each copies the picture in its own way, and everything around that is here. Also the names of the pictures of
//! the web pages, which another program offers to the engine.

mod ages;
mod page;
mod past;

use std::mem::forget;
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use card_share::vulkan::{CardDevice, CardPictures};
use card_share::{Event, Picture, PixelFormat, Reconnecting, ShareName};
use tracing::{info, warn};

pub use ages::Ages;
pub use page::{page, recorded, screen, take, view};
pub use past::CLEARED;
use past::Past;

/// The time between two attempts to connect.
const AGAIN: Duration = Duration::from_millis(100);
/// How long the card may still work on a picture before an older one is taken.
const UNFINISHED: Duration = Duration::from_millis(100);
/// A picture that nothing followed for this long is not shown any more.
pub const OLD: Duration = Duration::from_secs(1);

/// Follows the picture with one name.
pub struct Follower {
    /// How the pixels must be.
    format: PixelFormat,
    pictures: Option<CardPictures>,
    /// Those of connections that ended.
    past: Past<CardPictures>,
    connection: Reconnecting,
    name: String,
    /// The number of the last picture of this connection.
    last: u64,
    /// When it came, for as long as it is shown.
    shown: Option<Instant>,
    /// Why there is no connection, as it was said last.
    trouble: String,
}

/// What a wait brought.
#[derive(Debug, PartialEq, Eq)]
pub enum Turn<T> {
    New(T),
    /// Nothing changed.
    Same,
    /// What was shown until now is not true any more.
    Gone,
}

/// A picture to be copied.
pub struct Offered<'a> {
    pub pictures: &'a CardPictures,
    pub picture: &'a Picture,
    pub width: u32,
    pub height: u32,
}

impl Follower {
    /// Follows a picture with the colours of a screen.
    pub fn new(name: ShareName) -> Self {
        Self::with(name, PixelFormat::Rgba)
    }

    /// Follows a picture with the colours of the cameras.
    pub fn of_cameras(name: ShareName) -> Self {
        Self::with(name, PixelFormat::Yuv422)
    }

    fn with(name: ShareName, format: PixelFormat) -> Self {
        Self {
            format,
            pictures: None,
            past: Past::default(),
            name: name.as_str().to_owned(),
            connection: Reconnecting::new(name, AGAIN),
            last: 0,
            shown: None,
            trouble: String::new(),
        }
    }

    /// Waits for a new picture, at most for `patience`. `copy` copies it for the program and comes back when
    /// the card is done with that.
    pub fn turn<T>(
        &mut self,
        card: &CardDevice,
        patience: Duration,
        copy: impl FnOnce(&Offered<'_>) -> anyhow::Result<T>,
    ) -> Turn<T> {
        self.past.let_go(Instant::now());
        match self.next(card, patience, copy) {
            Ok(Some(new)) => {
                self.shown = Some(Instant::now());
                return Turn::New(new);
            }
            Ok(None) => {}
            // vswitcher offers it anew when its size changes. That is no reason to show nothing.
            Err(why) => self.give_up(&why),
        }
        match self.shown {
            Some(since) if since.elapsed() > OLD => {
                self.shown = None;
                Turn::Gone
            }
            _ => Turn::Same,
        }
    }

    fn next<T>(
        &mut self,
        card: &CardDevice,
        patience: Duration,
        copy: impl FnOnce(&Offered<'_>) -> anyhow::Result<T>,
    ) -> anyhow::Result<Option<T>> {
        match self.connection.wait(patience) {
            Event::Connected => self.open(card)?,
            Event::Fresh | Event::Quiet => {}
            Event::Down(why) => return Err(why.into()),
        }
        let (Some(share), Some(pictures)) = (self.connection.reader(), &self.pictures) else {
            return Ok(None);
        };
        let newest = pictures.newest_finished(share, UNFINISHED)?;
        let Some(picture) = newest.filter(|picture| picture.number > self.last) else {
            return Ok(None);
        };
        self.last = picture.number;
        let copied = copy(&Offered {
            pictures,
            picture: &picture,
            width: share.spec().width,
            height: share.spec().height,
        });
        let copied = match copied {
            Ok(copied) => copied,
            Err(why) => {
                // The card may still read there, so the memory must stay for ever.
                forget(self.pictures.take());
                return Err(why);
            }
        };
        // The engine never waits: it may have drawn over the picture before the copy was done.
        Ok(share.still_valid(&picture).then_some(copied))
    }

    fn open(&mut self, card: &CardDevice) -> anyhow::Result<()> {
        self.part();
        let share = self.connection.reader_mut().context("not connected")?;
        // What is there already was drawn for somebody before, nobody knows when.
        self.last = share.offered();
        ensure!(
            share.spec().format == self.format,
            "it has other pixels than it should"
        );
        self.pictures = Some(CardPictures::open(card, share)?);
        self.trouble.clear();
        info!("{} comes", self.name);
        Ok(())
    }

    /// Nothing comes from this connection any more.
    fn part(&mut self) {
        if let Some(pictures) = self.pictures.take() {
            self.past.keep(pictures, Instant::now());
        }
    }

    fn give_up(&mut self, why: &anyhow::Error) {
        self.part();
        self.connection.connect_again();
        let why = format!("{why:#}");
        if self.trouble != why {
            warn!("{} does not come: {why}", self.name);
            self.trouble = why;
        }
    }
}
