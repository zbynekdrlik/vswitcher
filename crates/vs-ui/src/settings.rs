//! The settings screen: what people write, and what is sent for it.

use std::ops::RangeInclusive;
use std::str::FromStr;

use vs_api::*;

/// The settings as they are written on the screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form {
    /// In seconds, and so is the next one.
    pub fade: String,
    pub cg_fade: String,
    pub program_mbps: String,
    pub camera_mbps: String,
    /// The cameras that are recorded together with the program.
    pub recorded: Vec<SourceId>,
    pub sound_delay_ms: String,
    pub ndi: Vec<NdiSetting>,
    /// The source that is the stream.
    pub stream: Option<SourceId>,
    /// The address that says whether it is live.
    pub stream_status: String,
}

impl Form {
    pub fn of(settings: &Settings) -> Self {
        fn text<T: ToString>(value: Option<T>) -> String {
            value.map(|value| value.to_string()).unwrap_or_default()
        }
        let stream = settings.stream.clone().flatten();
        let stream = stream.map(|it| (it.source, it.status)).unzip();
        Self {
            fade: seconds(settings.fade_ms),
            cg_fade: seconds(settings.cg_fade_ms),
            program_mbps: text(settings.program_mbps),
            camera_mbps: text(settings.camera_mbps),
            recorded: settings.record_with_program.clone().unwrap_or_default(),
            sound_delay_ms: text(settings.sound_delay_ms),
            ndi: settings.ndi.clone().unwrap_or_default(),
            stream: stream.0,
            stream_status: text(stream.1),
        }
    }

    /// The settings to send: only what is different from `before`, so that nobody's change made meanwhile is
    /// written over. An error is for the operator.
    pub fn changes(&self, before: &Self, state: &State) -> Result<Settings, &'static str> {
        const FADE: &str = "Prelínačka trvá 0 až 10 sekúnd";
        const MBPS: &str = "Nahrávka má 1 až 120 Mb/s";
        const DELAY: &str = "Oneskorenie zvuku je -500 až 1000 ms";
        fn read<T: FromStr + PartialOrd>(text: &str, among: &RangeInclusive<T>) -> Option<T> {
            let number = text.trim().parse().ok();
            number.filter(|number| among.contains(number))
        }
        fn number<T: FromStr + PartialOrd>(
            before: &str,
            now: &str,
            among: &RangeInclusive<T>,
            wrong: &'static str,
        ) -> Result<Option<T>, &'static str> {
            if now == before {
                return Ok(None);
            }
            read(now, among).map(Some).ok_or(wrong)
        }
        let fade = |before: &str, now: &str, ms: u32| {
            if now == before {
                return Ok(ms);
            }
            milliseconds(now).ok_or(FADE)
        };
        Ok(Settings {
            fade_ms: fade(&before.fade, &self.fade, state.fades.sources_ms)?,
            cg_fade_ms: fade(&before.cg_fade, &self.cg_fade, state.fades.cg_ms)?,
            // These are changed with the scenes.
            names: Vec::new(),
            addresses: Vec::new(),
            cameras: Vec::new(),
            moderatori_over: None,
            program_mbps: number(
                &before.program_mbps,
                &self.program_mbps,
                &RECORDING_MBPS,
                MBPS,
            )?,
            camera_mbps: number(
                &before.camera_mbps,
                &self.camera_mbps,
                &RECORDING_MBPS,
                MBPS,
            )?,
            record_with_program: self.cameras(before, state),
            sound_delay_ms: number(
                &before.sound_delay_ms,
                &self.sound_delay_ms,
                &SOUND_DELAY_MS,
                DELAY,
            )?,
            ndi: self.outputs(before, state)?,
            stream: self.on_stream(before, state)?,
            buttons: None,
        })
    }

    /// The cameras that are recorded with the program, when they were changed here. They are sent all together, so
    /// they are those that vswitcher has now, with the changes made here.
    fn cameras(&self, before: &Self, state: &State) -> Option<Vec<SourceId>> {
        if self.recorded == before.recorded {
            return None;
        }
        let is_taken_out =
            |id: &SourceId| before.recorded.contains(id) && !self.recorded.contains(id);
        let mut all = state.recorder.with_program.clone();
        all.retain(|id| !is_taken_out(id));
        for id in &self.recorded {
            if !before.recorded.contains(id) && !all.contains(id) {
                all.push(id.clone());
            }
        }
        Some(all)
    }

    /// The stream, when it was changed here. Without a source there is none. When only the address was changed here,
    /// the source is the one that vswitcher has now. What the address is now the state does not say.
    fn on_stream(
        &self,
        before: &Self,
        state: &State,
    ) -> Result<Option<Option<StreamSetting>>, &'static str> {
        const SOURCE: &str = "K adrese streamu treba vybrať aj zdroj";
        const ADDRESS: &str = "Adresa stavu streamu začína http://";
        const GONE: &str = "Stream medzitým niekto zrušil. Zahoďte zmeny a nastavte ho znova.";
        let is_other = self.stream != before.stream;
        if !is_other && self.stream_status == before.stream_status {
            return Ok(None);
        }
        let status = self.stream_status.trim();
        let Some(own) = &self.stream else {
            return match status {
                _ if is_other => Ok(Some(None)),
                "" => Ok(None),
                _ => Err(SOURCE),
            };
        };
        if !status.starts_with("http://") {
            return Err(ADDRESS);
        }
        let there = state.stream.as_ref().map(|stream| &stream.source);
        let source = if is_other { Some(own) } else { there };
        Ok(Some(Some(StreamSetting {
            source: source.ok_or(GONE)?.clone(),
            status: status.into(),
        })))
    }

    /// The outputs over NDI, when they were changed here. They are sent all together, so they are those that
    /// vswitcher has now, with the changes made here: an output that somebody else has added meanwhile stays.
    fn outputs(
        &self,
        before: &Self,
        state: &State,
    ) -> Result<Option<Vec<NdiSetting>>, &'static str> {
        const NAME: &str = "Výstup cez NDI má meno z 1 až 64 znakov";
        const TWICE: &str = "Dva výstupy cez NDI majú rovnaké meno";
        if self.ndi == before.ndi {
            return Ok(None);
        }
        let is_in = |all: &[NdiSetting], id: &str| all.iter().any(|it| it.id == id);
        let is_deleted = |id: &str| is_in(&before.ndi, id) && !is_in(&self.ndi, id);
        let there = state.ndi.iter().filter(|(id, _)| !is_deleted(id));
        let mut all: Vec<_> = there
            .map(|(id, it)| NdiSetting {
                id: id.clone(),
                name: it.name.clone(),
                show: it.show.clone(),
                on: it.on,
            })
            .collect();
        for new in self.ndi.iter().filter(|it| !before.ndi.contains(it)) {
            let name = as_name(&new.name).ok_or(NAME)?;
            let show = new.show.clone();
            let old = before.ndi.iter().find(|it| it.id == new.id);
            let own = all.iter_mut().find(|it| it.id == new.id);
            if let Some((old, own)) = old.zip(own) {
                if new.name != old.name {
                    own.name = name;
                }
                if show != old.show {
                    own.show = show;
                }
                continue;
            }
            // Somebody else may have added some too.
            let is_taken = |id: &str| state.ndi.contains_key(id) || is_in(&all, id);
            all.push(NdiSetting {
                id: free_id(&new.id, is_taken),
                name,
                show,
                on: false,
            });
        }
        let is_twice = |(n, it): (usize, &NdiSetting)| all[..n].iter().any(|o| o.name == it.name);
        if all.iter().enumerate().any(is_twice) {
            return Err(TWICE);
        }
        Ok(Some(all))
    }
}

/// As it is written, when it can be a name.
fn as_name(text: &str) -> Option<String> {
    let name = text.trim();
    let is_name = (1..=LONGEST_NAME).contains(&name.chars().count());
    is_name.then(|| name.into())
}

impl Form {
    /// Records the camera together with the program, or not.
    pub fn record(&mut self, camera: &SourceId, is_on: bool) {
        self.recorded.retain(|id| id != camera);
        if is_on {
            self.recorded.push(camera.clone());
        }
    }
}

/// The sources of which one can be the stream, with their names.
pub fn sources(state: &State) -> Vec<(SourceId, String)> {
    let all = state.sources.iter();
    all.map(|it| (it.id.clone(), it.name.clone())).collect()
}

/// Settings that change only the buttons of the control screen.
pub fn of_buttons(state: &State, buttons: Vec<SourceId>) -> Settings {
    Settings {
        fade_ms: state.fades.sources_ms,
        cg_fade_ms: state.fades.cg_ms,
        names: Vec::new(),
        addresses: Vec::new(),
        cameras: Vec::new(),
        moderatori_over: None,
        program_mbps: None,
        camera_mbps: None,
        record_with_program: None,
        sound_delay_ms: None,
        ndi: None,
        stream: None,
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

/// A new output over NDI, off, with a name that no other on the screen has. Its id never changes, so it says
/// nothing about what the output shows, and it is not the one of an output that was deleted on the screen.
pub fn new_output(now: &Form, before: &Form) -> NdiSetting {
    let is_taken = |id: &str| {
        let mut all = now.ndi.iter().chain(&before.ndi);
        all.any(|other| other.id == id)
    };
    let name = |n: usize| format!("Výstup {n}");
    let is_free = |name: &String| now.ndi.iter().all(|other| other.name != *name);
    NdiSetting {
        id: free_id("output-1", is_taken),
        name: (1..).map(name).find(is_free).unwrap_or_default(),
        show: SourceId::new(SourceId::PROGRAM),
        on: false,
    }
}

/// This id, or the first one that is free.
fn free_id(wanted: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let others = (1..).map(|n: usize| format!("output-{n}"));
    let mut all = std::iter::once(wanted.to_owned()).chain(others);
    all.find(|id| !is_taken(id)).unwrap_or_default()
}
