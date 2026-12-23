use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How loud the sound of the program is now.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Level {
    /// The left one and the right one.
    pub channels: [ChannelLevel; 2],
    /// The loudness of the last three seconds in LUFS, by EBU R 128. There is none when it is silent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lufs: Option<f64>,
}

impl Level {
    /// The same without numbers that no sound has. Everybody on the network can send one.
    pub fn in_limits(self) -> Self {
        const MOST: f64 = 99.0;
        let bar = |db: f64| db.clamp(ChannelLevel::BOTTOM_DB, MOST);
        Self {
            channels: self.channels.map(|channel| ChannelLevel {
                peak_db: bar(channel.peak_db),
                held_db: bar(channel.held_db),
            }),
            lufs: self.lufs.map(|lufs| lufs.clamp(-MOST, MOST)),
        }
    }
}

/// How high the bar of a channel is, in dB under the loudest value (dBTP).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChannelLevel {
    /// The peak. It rises at once and falls slowly.
    pub peak_db: f64,
    /// The highest peak of the last moments.
    pub held_db: f64,
}

impl ChannelLevel {
    /// The lowest value there is. Under it nobody hears anything.
    pub const BOTTOM_DB: f64 = -60.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_without_sense_is_brought_into_the_limits() {
        let level = |peak_db, held_db, lufs| Level {
            channels: [ChannelLevel { peak_db, held_db }; 2],
            lufs: Some(lufs),
        };
        let limited = level(-1e300, 1e300, -1e300).in_limits();
        assert_eq!(limited, level(-60.0, 99.0, -99.0));
        let limited = level(1e300, -61.0, 1e300).in_limits();
        assert_eq!(limited, level(99.0, -60.0, 99.0));
        // Too loud is a thing that happens.
        let loud = level(3.5, 6.0, 2.0);
        assert_eq!(loud.in_limits(), loud);
        assert_eq!(Level { lufs: None, ..loud }.in_limits().lufs, None);
    }
}
