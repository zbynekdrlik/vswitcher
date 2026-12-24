//! How busy the graphics card is. Only a computer with one can try it: the look at a release on a strih does.

use nvml_wrapper::Nvml;
use tracing::info;

/// The first card of NVIDIA. No other maker's card says how busy it is without more programs.
#[derive(Default)]
pub(crate) struct Card {
    open: Option<Nvml>,
    /// Whether the log says already that there is none.
    is_told: bool,
}

impl Card {
    pub fn percent(&mut self) -> Option<u32> {
        if self.open.is_none() {
            match Nvml::init() {
                Ok(open) => self.open = Some(open),
                Err(why) if !self.is_told => {
                    info!("nobody says how busy the graphics card is: {why}");
                    self.is_told = true;
                }
                Err(_) => {}
            }
        }
        let card = self.open.as_ref()?.device_by_index(0).ok()?;
        Some(card.utilization_rates().ok()?.gpu)
    }
}
