//! Whether the stream is live, as the one who asks for it says.

use vs_api::{Live, OnStream, SourceId, StreamArgs, StreamSetting};

use crate::CommandError;

/// After so many seconds without an answer nobody knows whether the stream is live.
pub const STREAM_PATIENCE: u64 = 5;

#[derive(Clone)]
pub(crate) struct Stream {
    /// [`STREAM_PATIENCE`] in frames.
    patience: u64,
    setting: Option<StreamSetting>,
    /// What was said last, and its frame.
    told: Option<(bool, u64)>,
}

impl Stream {
    pub fn new(rate: u32) -> Self {
        Self {
            patience: STREAM_PATIENCE * u64::from(rate),
            setting: None,
            told: None,
        }
    }

    pub fn setting(&self) -> Option<&StreamSetting> {
        self.setting.as_ref()
    }

    /// What was said holds only for the address that was asked.
    pub fn set(&mut self, setting: Option<StreamSetting>) {
        let is_same = |old: &StreamSetting| {
            let new = setting.as_ref();
            new.is_some_and(|new| new.status == old.status)
        };
        if !self.setting.as_ref().is_some_and(is_same) {
            self.told = None;
        }
        self.setting = setting;
    }

    /// The source is deleted.
    pub fn forget(&mut self, source: &SourceId) {
        self.setting.take_if(|setting| setting.source == *source);
    }

    pub fn tell(&mut self, said: &StreamArgs, frame: u64) -> Result<(), CommandError> {
        let asked = self.setting.as_ref();
        if asked.is_none_or(|asked| asked.status != said.status) {
            return Err(CommandError::NotFound("stream"));
        }
        self.told = Some((said.live, frame));
        Ok(())
    }

    /// Whether the time alone changes something on the way from one frame to another.
    pub fn changes(&self, from: u64, to: u64) -> bool {
        let end = self.told.map(|(_, at)| at + self.patience);
        end.is_some_and(|end| from < end && end <= to)
    }

    pub fn state(&self, frame: u64) -> Option<OnStream> {
        let setting = self.setting.as_ref()?;
        let told = self.told.filter(|(_, at)| frame < at + self.patience);
        let live = match told {
            Some((true, _)) => Live::Yes,
            Some((false, _)) => Live::No,
            None => Live::Unknown,
        };
        Some(OnStream {
            source: setting.source.clone(),
            live,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_alone_changes_something_only_when_the_patience_ends() {
        let mut stream = Stream::new(30);
        assert!(!stream.changes(0, 1000), "nothing was said");
        let status = "http://stream.example/".to_string();
        stream.set(Some(StreamSetting {
            source: "cam1".into(),
            status: status.clone(),
        }));
        let live = true;
        stream.tell(&StreamArgs { status, live }, 100).unwrap();
        for (from, to, changes) in [
            (100, 249, false),
            (100, 250, true),
            (249, 250, true),
            (249, 900, true),
            (250, 251, false),
        ] {
            assert_eq!(stream.changes(from, to), changes, "from {from} to {to}");
        }
    }
}
