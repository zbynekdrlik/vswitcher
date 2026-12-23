//! The settings screen: what people write, and what is sent for it.

use vs_api::*;

/// The settings as they are written on the screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form {
    pub names: Vec<(SourceId, String)>,
    pub addresses: Vec<Address>,
    pub over: Option<SourceId>,
    /// In seconds, and so is the next one.
    pub fade: String,
    pub cg_fade: String,
    pub program_mbps: String,
    pub camera_mbps: String,
    pub sound_delay_ms: String,
    pub ndi: Vec<NdiSetting>,
}

/// Where a page or an NDI source comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub id: SourceId,
    pub address: String,
    /// Only a page has it.
    pub zoom: Option<String>,
}

impl Form {
    pub fn of(settings: &Settings) -> Self {
        fn text<T: ToString>(value: Option<T>) -> String {
            value.map(|value| value.to_string()).unwrap_or_default()
        }
        let address = |it: &SourceAddress| Address {
            id: it.id.clone(),
            address: it.address.clone(),
            zoom: it.zoom.map(|zoom| zoom.to_string()),
        };
        let names = settings.names.iter();
        Self {
            names: names.map(|it| (it.id.clone(), it.name.clone())).collect(),
            addresses: settings.addresses.iter().map(address).collect(),
            over: settings.moderatori_over.clone(),
            fade: seconds(settings.fade_ms),
            cg_fade: seconds(settings.cg_fade_ms),
            program_mbps: text(settings.program_mbps),
            camera_mbps: text(settings.camera_mbps),
            sound_delay_ms: text(settings.sound_delay_ms),
            ndi: settings.ndi.clone().unwrap_or_default(),
        }
    }

    /// The settings to send: only what is different from `before`, so that nobody's change made meanwhile is
    /// written over. The outputs over NDI are always sent together, and whether one is on is taken from `state`.
    /// An error is for the operator.
    pub fn changes(&self, before: &Self, state: &State) -> Result<Settings, &'static str> {
        const FADE: &str = "Prelínačka trvá 0 až 10 sekúnd";
        const MBPS: &str = "Nahrávka má 1 až 120 Mb/s";
        const DELAY: &str = "Oneskorenie zvuku je -500 až 1000 ms";
        const ZOOM: &str = "Veľkosť stránky je celé číslo v percentách";
        fn number<T>(
            before: &str,
            now: &str,
            wrong: &'static str,
        ) -> Result<Option<T>, &'static str>
        where
            T: std::str::FromStr,
        {
            if now == before {
                return Ok(None);
            }
            now.trim().parse().map(Some).map_err(|_| wrong)
        }
        let fade = |before: &str, now: &str, ms: u32| {
            if now == before {
                return Ok(ms);
            }
            milliseconds(now).ok_or(FADE)
        };
        let names = self
            .names
            .iter()
            .filter(|name| !before.names.contains(name));
        let names = names.map(|(id, name)| SourceName {
            id: id.clone(),
            name: name.trim().into(),
        });
        let addresses = self.addresses.iter();
        let addresses = addresses.filter(|address| !before.addresses.contains(address));
        let address = |it: &Address| -> Result<_, &'static str> {
            let zoom = it.zoom.as_deref().map(|zoom| zoom.trim().parse());
            Ok(SourceAddress {
                id: it.id.clone(),
                address: it.address.trim().into(),
                zoom: zoom.transpose().map_err(|_| ZOOM)?,
            })
        };
        let output = |it: &NdiSetting| NdiSetting {
            name: it.name.trim().into(),
            on: state.ndi.get(&it.id).is_some_and(|output| output.on),
            ..it.clone()
        };
        let has_new_ndi = self.ndi != before.ndi;
        Ok(Settings {
            fade_ms: fade(&before.fade, &self.fade, state.fades.sources_ms)?,
            cg_fade_ms: fade(&before.cg_fade, &self.cg_fade, state.fades.cg_ms)?,
            names: names.collect(),
            addresses: addresses.map(address).collect::<Result<_, _>>()?,
            moderatori_over: self.over.clone().filter(|_| self.over != before.over),
            program_mbps: number(&before.program_mbps, &self.program_mbps, MBPS)?,
            camera_mbps: number(&before.camera_mbps, &self.camera_mbps, MBPS)?,
            sound_delay_ms: number(&before.sound_delay_ms, &self.sound_delay_ms, DELAY)?,
            ndi: has_new_ndi.then(|| self.ndi.iter().map(output).collect()),
            buttons: None,
        })
    }
}

/// Settings that change only the buttons of the control screen.
pub fn of_buttons(state: &State, buttons: Vec<SourceId>) -> Settings {
    Settings {
        fade_ms: state.fades.sources_ms,
        cg_fade_ms: state.fades.cg_ms,
        names: Vec::new(),
        addresses: Vec::new(),
        moderatori_over: None,
        program_mbps: None,
        camera_mbps: None,
        sound_delay_ms: None,
        ndi: None,
        buttons: Some(buttons),
    }
}

/// Reads seconds as people write them, `0,5` or `0.5`.
fn milliseconds(text: &str) -> Option<u32> {
    let seconds: f64 = text.trim().replace(',', ".").parse().ok()?;
    let ms = (seconds * 1000.0).round();
    let is_right = (0.0..=f64::from(MAX_FADE_MS)).contains(&ms);
    is_right.then_some(ms as u32)
}

/// As people write them.
fn seconds(ms: u32) -> String {
    let text = (f64::from(ms) / 1000.0).to_string();
    text.replace('.', ",")
}

/// A new output over NDI, off, with a name that no other has. Its id never changes, so it says nothing about
/// what the output shows.
pub fn new_output(all: &[NdiSetting]) -> NdiSetting {
    let is_free = |n: &usize| {
        let (id, name) = (id(*n), name(*n));
        all.iter().all(|other| other.id != id && other.name != name)
    };
    fn id(n: usize) -> String {
        format!("output-{n}")
    }
    fn name(n: usize) -> String {
        format!("Výstup {n}")
    }
    // Among so many numbers one is free.
    let free = (1..=2 * all.len() + 1).find(is_free).unwrap_or_default();
    NdiSetting {
        id: id(free),
        name: name(free),
        show: SourceId::new(SourceId::PROGRAM),
        on: false,
    }
}
