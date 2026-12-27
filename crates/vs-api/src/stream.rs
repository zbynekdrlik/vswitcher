use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

use crate::SourceId;

/// The picture that the stream computer sends to the people, and who says whether it is sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StreamSetting {
    /// The source with that picture. The field that shows it says whether the stream is live.
    pub source: SourceId,
    /// Where vswitcher asks for it every second, `http://...` without a password, for example
    /// `http://stream-snv.lan:8910/api/status`. The answer is JSON with `event_live` and `obs_streaming`.
    pub status: String,
}

/// The same with what is known now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OnStream {
    pub source: SourceId,
    pub live: Live,
}

/// Whether the people at the stream see it now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Live {
    /// An event is on, and the stream computer sends its picture.
    Yes,
    No,
    /// Nobody has said it for five seconds.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StreamArgs {
    /// The address that was asked. An answer from one that is not in the settings any more is refused.
    pub status: String,
    pub live: bool,
}

/// Reads a `null` as something that was said, so that it is not the same as a part that was left out.
pub(crate) fn said<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    T::deserialize(deserializer).map(Some)
}
