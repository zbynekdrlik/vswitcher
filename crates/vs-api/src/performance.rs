use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::SourceId;

/// Whether vswitcher keeps up. It is asked for apart from the state, because it changes every second.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Performance {
    /// How long a picture of the program may take, in ms.
    pub slot_ms: f64,
    /// The last minute second by second, the newest one at the end. Shorter right after the start.
    pub seconds: Vec<Second>,
    /// The pictures of the program since the start of vswitcher that were not made in their time. The one before
    /// stayed for them.
    pub missed: u64,
    /// When the last of them was (RFC 3339 with the offset of the box).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub missed_at: Option<String>,
    /// Those of them in the first ten seconds of vswitcher, when all of it is only being set up. Left out when
    /// they are not counted apart.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub missed_at_start: Option<u64>,
    /// When these seconds were over. Left out until then.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ready_at: Option<String>,
    pub cameras: Vec<CameraReserve>,
    /// The program on its way out of the strih.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub stream: Option<Stream>,
    pub computer: Computer,
}

/// The pictures of the program that were made in one second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Second {
    /// The time that the longest of them took, in ms.
    pub longest_ms: f64,
    /// So many were not made in their time.
    pub missed: u64,
}

/// How well a camera comes in time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CameraReserve {
    pub camera: SourceId,
    /// How long before they are mixed its pictures are ready, in ms: the shortest of the last ten seconds, and
    /// under 0 when one was late. Left out when none came.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reserve_ms: Option<i64>,
    /// The pictures of the last hour that never came, came with a part missing or were never shown.
    pub lost_in_hour: u64,
    /// The last time that some were lost, but for those that the camera did not send. Left out when that was not in
    /// the last hour.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub last_loss: Option<Loss>,
    /// Those of the lost ones that the camera did not send, so that nothing happened to them on the way. Not here
    /// when it does not say that.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub left_out_in_hour: Option<u64>,
    /// The last time that it did so. Not here when that was not in the last hour.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub last_left_out: Option<LeftOut>,
    /// The last time that its box got no picture from it and sent black, for example while its battery was changed.
    /// Not here when that was over an hour ago.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub no_signal: Option<NoSignal>,
    /// Left out when it does not come over JPEG XS, and when no picture comes.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub quality: Option<Quality>,
}

/// Pictures of a camera that were not seen as they were captured, each less than ten seconds after the one before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Loss {
    /// When the last of them was (RFC 3339 with the offset of the box).
    pub at: String,
    pub seconds_ago: u64,
    pub pictures: u64,
    /// The worst of what happened to them.
    pub kind: LossKind,
}

/// Pictures that a camera did not send, each less than ten seconds after the one before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LeftOut {
    /// When the last of them was (RFC 3339 with the offset of the box).
    pub at: String,
    pub seconds_ago: u64,
    pub pictures: u64,
}

/// The time in which the box of a camera got no picture from it (RFC 3339 with the offset of the box).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoSignal {
    pub since: String,
    /// Not here while it lasts.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub until: Option<String>,
    /// How long it lasts, or lasted.
    pub seconds: u64,
}

/// What happened to a picture, the worst at the end.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LossKind {
    /// It came, and its time was over.
    Late,
    /// It came with a part missing.
    Damaged,
    /// It never came. The camera may have left it out itself, when it does not say what it sent or was away for two
    /// seconds or more.
    Lost,
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    Unknown,
}

/// The program as it is sent over JPEG XS.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Stream {
    /// Where it goes, as `host:port`.
    pub address: String,
    /// Left out while nobody takes it.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub quality: Option<Quality>,
}

/// The quality of a stream over JPEG XS. Its sender goes down as soon as a picture is lost or late or the computer
/// does not keep up, and up again by one after ten good seconds or more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Quality {
    /// From 4 to 8.
    pub bits_per_pixel: u32,
    /// The lowest of the last hour. A sender begins at 4, and its way up from there in the first minute does not
    /// count.
    pub lowest_in_hour: u32,
}

impl Quality {
    /// The bits a pixel between which the sender chooses.
    pub const LOWEST: u32 = 4;
    pub const HIGHEST: u32 = 8;

    /// Whether it cannot have the highest one now.
    pub fn is_lower(self) -> bool {
        self.bits_per_pixel < Self::HIGHEST
    }
}

/// The computer that vswitcher runs on. What cannot be read is left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Computer {
    /// Whether its clock goes with the one that all cameras go by.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub clock_locked: Option<bool>,
    /// How busy the graphics card is.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub card_percent: Option<u32>,
    /// How hot it is.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub card_celsius: Option<u32>,
    /// How busy all cores of the processor are together.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub processor_percent: Option<u32>,
    /// How hot it is.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub processor_celsius: Option<u32>,
    /// How much of its memory is taken, by all programs together.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub memory_percent: Option<u32>,
    /// Whether the memory of the engine stays where it is, whatever others take.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub memory_locked: Option<bool>,
}

impl Computer {
    /// Whether so little of its memory is left that programs begin to wait for the disk.
    pub fn lacks_memory(self) -> bool {
        self.memory_percent.is_some_and(|percent| percent >= 95)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_twentieth_of_the_memory_is_too_little() {
        let lacks = |memory_percent| {
            let computer = Computer {
                memory_percent,
                ..Computer::default()
            };
            computer.lacks_memory()
        };
        let all = [None, Some(94), Some(95), Some(100)];
        assert_eq!(all.map(lacks), [false, false, true, true]);
    }

    #[test]
    fn only_the_highest_quality_is_not_a_lower_one() {
        let is_lower = |bits_per_pixel| {
            let lowest_in_hour = Quality::LOWEST;
            let quality = Quality {
                bits_per_pixel,
                lowest_in_hour,
            };
            quality.is_lower()
        };
        assert_eq!([4, 7, 8].map(is_lower), [true, true, false]);
    }
}
