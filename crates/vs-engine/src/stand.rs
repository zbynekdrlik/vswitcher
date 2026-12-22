use std::collections::BTreeMap;
use std::mem::take;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tracing::{info, warn};
use vs_api::{Layout, ViewId};
use vs_gpu::{Inputs, Offer, Offering, ShareName};

use crate::gallery::{is_ahead, size};

/// The time after a failure before a view is offered again.
const AGAIN: Duration = Duration::from_secs(5);

/// The views that other programs on this computer can take from the card.
pub(crate) struct Stand {
    /// The directory in which the programs look for them.
    base: Option<PathBuf>,
    offers: BTreeMap<ViewId, Stall>,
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

    /// Offers the views of the state as they are now.
    pub(crate) fn set_up(&mut self, inputs: &Inputs, views: &BTreeMap<ViewId, Layout>) {
        let mut before = take(&mut self.offers);
        let Some(base) = self.base.as_ref().filter(|_| inputs.can_share()) else {
            return;
        };
        for (view, layout) in views {
            let Some(name) = name(*view) else { continue };
            let size = size(layout);
            let trouble = match before.remove(view) {
                Some(Stall::Open(offer)) if offer.is_of(inputs) && offer.size() == size => {
                    self.offers.insert(*view, Stall::Open(offer));
                    continue;
                }
                Some(Stall::Closed(why, until)) if is_ahead(until) => {
                    self.offers.insert(*view, Stall::Closed(why, until));
                    continue;
                }
                // The old offer ends here, so its name is free for the new one.
                Some(Stall::Open(_)) | None => String::new(),
                Some(Stall::Closed(why, _)) => why,
            };
            let offer = ShareName::under(base, name)
                .map_err(|e| e.to_string())
                .and_then(|name| inputs.offer(&name, size).map_err(|e| e.to_string()));
            let stall = match offer {
                Ok(offer) => {
                    info!("other programs can take {name}, {size}");
                    Stall::Open(Box::new(offer))
                }
                Err(why) => {
                    if why != trouble {
                        warn!("other programs cannot take {name}: {why}");
                    }
                    Stall::Closed(why, Instant::now() + AGAIN)
                }
            };
            self.offers.insert(*view, stall);
        }
    }

    /// Whether another program takes the view.
    pub(crate) fn is_taken(&self, view: ViewId) -> bool {
        matches!(self.offers.get(&view), Some(Stall::Open(offer)) if offer.takers() > 0)
    }

    /// The offers of the views that are drawn now, which have the numbers in this order. `None` is a view
    /// that is not for other programs.
    pub(crate) fn offerings(
        &mut self,
        drawn: impl Iterator<Item = Option<ViewId>>,
        grid_ns: i64,
    ) -> Vec<Offering<'_>> {
        let drawn: Vec<_> = drawn.collect();
        let offers = self.offers.iter_mut().filter_map(|(id, stall)| {
            let view = drawn.iter().position(|drawn| *drawn == Some(*id))?;
            match stall {
                Stall::Open(offer) => Some(Offering {
                    view,
                    offer,
                    grid_ns,
                }),
                Stall::Closed(..) => None,
            }
        });
        offers.collect()
    }
}

/// The name under which other programs find a view.
fn name(view: ViewId) -> Option<&'static str> {
    match view {
        ViewId::Multiview => Some("vswitcher/multiview"),
        ViewId::Crew => Some("vswitcher/crew"),
        ViewId::Shading => Some("vswitcher/shading"),
        ViewId::Unknown => None,
    }
}
