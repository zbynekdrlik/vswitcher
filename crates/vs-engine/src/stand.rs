use std::collections::BTreeMap;
use std::mem::take;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tracing::{info, warn};
use vs_gpu::{Colours, Inputs, Offer, ShareName, Size};

use crate::gallery::is_ahead;

/// The time after a failure before a picture is offered again.
const AGAIN: Duration = Duration::from_secs(5);

/// Where other programs on this computer find the pictures, and who may take them.
#[derive(Clone, Debug)]
pub struct Sharing {
    /// The directory in which they look for them.
    pub base: PathBuf,
    /// The number of a group whose users may take them too. Without it only the user of the engine may.
    pub group: Option<u32>,
}

impl Sharing {
    /// Only for the user of the engine.
    pub fn under(base: impl Into<PathBuf>) -> Self {
        Self {
            base: base.into(),
            group: None,
        }
    }
}

/// The pictures that other programs on this computer can take from the card. Each shows a `T`.
pub(crate) struct Stand<T> {
    sharing: Option<Sharing>,
    colours: Colours,
    /// By their names.
    offers: BTreeMap<String, (T, Stall)>,
}

/// A picture for other programs.
pub(crate) struct Goods<T> {
    /// Under which they find it.
    pub(crate) name: String,
    pub(crate) what: T,
    pub(crate) size: Size,
}

enum Stall {
    Open(Box<Offer>),
    /// It did not work for this reason, and is tried again at this time.
    Closed(String, Instant),
}

impl<T: Copy + PartialEq> Stand<T> {
    /// `None` offers them nothing.
    pub(crate) fn new(sharing: Option<Sharing>, colours: Colours) -> Self {
        Self {
            sharing,
            colours,
            offers: BTreeMap::new(),
        }
    }

    /// Offers nothing until the next [`set_up`](Self::set_up).
    pub(crate) fn clear(&mut self) {
        self.offers.clear();
    }

    /// Offers these pictures and no others.
    pub(crate) fn set_up(&mut self, inputs: &Inputs, goods: &[Goods<T>]) {
        let mut before = take(&mut self.offers);
        let Some(sharing) = &self.sharing else {
            return;
        };
        for Goods { name, what, size } in goods {
            let new = |trouble: &str| {
                let offer = ShareName::under(&sharing.base, name)
                    .map_err(|e| e.to_string())
                    .and_then(|name| {
                        let offer = inputs.offer(&name, *size, self.colours, sharing.group);
                        offer.map_err(|e| e.to_string())
                    });
                Stall::new(offer, name, trouble)
            };
            let stall = match before.remove(name) {
                Some((_, stall)) => stall.renew(inputs, *size, new),
                None => new(""),
            };
            self.offers.insert(name.clone(), (*what, stall));
        }
    }

    /// Whether another program takes it.
    pub(crate) fn is_taken(&self, what: T) -> bool {
        let mut offers = self.offers.values();
        offers.any(|(offered, stall)| *offered == what && stall.is_taken())
    }

    /// The offers that somebody takes.
    pub(crate) fn taken(&mut self) -> impl Iterator<Item = (T, &mut Offer)> {
        self.offers.values_mut().filter_map(|(what, stall)| {
            let is_taken = stall.is_taken();
            match stall {
                Stall::Open(offer) if is_taken => Some((*what, &mut **offer)),
                _ => None,
            }
        })
    }
}

impl Stall {
    /// `trouble` is why it did not work before.
    fn new(offer: Result<Offer, String>, name: &str, trouble: &str) -> Self {
        match offer {
            Ok(offer) => {
                info!("other programs can take {name}, {}", offer.size());
                Self::Open(Box::new(offer))
            }
            Err(why) => {
                if why != trouble {
                    warn!("other programs cannot take {name}: {why}");
                }
                Self::Closed(why, Instant::now() + AGAIN)
            }
        }
    }

    /// The same one, for as long as it can be used.
    fn renew(self, inputs: &Inputs, size: Size, new: impl FnOnce(&str) -> Self) -> Self {
        match self {
            Self::Open(offer) if offer.is_of(inputs) && offer.size() == size => Self::Open(offer),
            Self::Closed(why, until) if is_ahead(until) => Self::Closed(why, until),
            // It has to go before the new one, which gets its name.
            Self::Open(offer) => {
                drop(offer);
                new("")
            }
            Self::Closed(why, _) => new(&why),
        }
    }

    fn is_taken(&self) -> bool {
        matches!(self, Self::Open(offer) if offer.takers() > 0)
    }
}
