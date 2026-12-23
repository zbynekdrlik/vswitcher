use std::collections::BTreeMap;
use std::mem::take;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tracing::{info, warn};
use vs_gpu::{Colours, Inputs, Offer, Offering, ShareName, Size};

use crate::gallery::{Subject, is_ahead};

/// The time after a failure before a picture is offered again.
const AGAIN: Duration = Duration::from_secs(5);

/// The pictures that other programs on this computer can take from the card.
pub(crate) struct Stand {
    /// The directory in which the programs look for them.
    base: Option<PathBuf>,
    /// By their names.
    offers: BTreeMap<String, (Subject, Stall)>,
}

/// A picture for other programs.
pub(crate) struct Goods {
    /// Under which they find it.
    pub(crate) name: String,
    pub(crate) subject: Subject,
    pub(crate) size: Size,
}

enum Stall {
    Open(Box<Offer>),
    /// It did not work for this reason, and is tried again at this time.
    Closed(String, Instant),
}

impl Stand {
    pub(crate) fn new(base: Option<PathBuf>) -> Self {
        Self {
            base,
            offers: BTreeMap::new(),
        }
    }

    /// Offers nothing until the next [`set_up`](Self::set_up).
    pub(crate) fn clear(&mut self) {
        self.offers.clear();
    }

    /// Offers these pictures and no others.
    pub(crate) fn set_up(&mut self, inputs: &Inputs, goods: &[Goods]) {
        let mut before = take(&mut self.offers);
        let Some(base) = &self.base else {
            return;
        };
        for Goods {
            name,
            subject,
            size,
        } in goods
        {
            let stall = match before.remove(name) {
                Some((_, stall)) => stall.renew(inputs, base, name, *size),
                None => Stall::new(inputs, base, name, *size, ""),
            };
            self.offers.insert(name.clone(), (*subject, stall));
        }
    }

    /// Whether another program takes it.
    pub(crate) fn is_taken(&self, subject: Subject) -> bool {
        let mut offers = self.offers.values();
        offers.any(|(offered, stall)| *offered == subject && stall.is_taken())
    }

    /// The offers that somebody takes, of what is drawn now. `drawn` has it in the order of its numbers.
    pub(crate) fn offerings(
        &mut self,
        drawn: &[Option<Subject>],
        grid_ns: i64,
    ) -> Vec<Offering<'_>> {
        let offers = self.offers.values_mut().filter_map(|(subject, stall)| {
            let view = drawn.iter().position(|drawn| *drawn == Some(*subject))?;
            match stall {
                Stall::Open(offer) if offer.takers() > 0 => Some(Offering {
                    view,
                    offer,
                    grid_ns,
                }),
                _ => None,
            }
        });
        offers.collect()
    }
}

impl Stall {
    /// `trouble` is why it did not work before.
    fn new(inputs: &Inputs, base: &Path, name: &str, size: Size, trouble: &str) -> Self {
        let offer = ShareName::under(base, name)
            .map_err(|e| e.to_string())
            .and_then(|name| {
                inputs
                    .offer(&name, size, Colours::Screen, None)
                    .map_err(|e| e.to_string())
            });
        match offer {
            Ok(offer) => {
                info!("other programs can take {name}, {size}");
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
    fn renew(self, inputs: &Inputs, base: &Path, name: &str, size: Size) -> Self {
        let trouble = match self {
            Self::Open(offer) if offer.is_of(inputs) && offer.size() == size => {
                return Self::Open(offer);
            }
            Self::Closed(why, until) if is_ahead(until) => return Self::Closed(why, until),
            // It has to go before the new one, which gets its name.
            Self::Open(offer) => {
                drop(offer);
                String::new()
            }
            Self::Closed(why, _) => why,
        };
        Self::new(inputs, base, name, size, &trouble)
    }

    fn is_taken(&self) -> bool {
        matches!(self, Self::Open(offer) if offer.takers() > 0)
    }
}
