use std::fmt;
use std::str::FromStr;

use ash::vk;

/// The size of a picture on a screen, and how often it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    /// Pictures in a thousand seconds.
    pub rate: u32,
}

/// Rates that differ by this part of a thousand are taken for the same: 30 and 29.97.
const SAME: u32 = 2;

impl Mode {
    pub(crate) fn of(card: &vk::DisplayModeParametersKHR) -> Self {
        Self {
            width: card.visible_region.width,
            height: card.visible_region.height,
            rate: card.refresh_rate,
        }
    }

    /// Which of these modes fits. A `wanted` one has to be there with its size, and its rate or almost.
    /// Without it, it is the screen's own size at a rate near 60.
    pub(crate) fn pick(offered: &[Self], own: (u32, u32), wanted: Option<Self>) -> Option<usize> {
        let (width, height) = wanted.map_or(own, |mode| (mode.width, mode.height));
        let rate = wanted.map_or(60_000, |mode| mode.rate);
        let far = |mode: &Self| mode.rate.abs_diff(rate);
        let fits = |mode: &Self| {
            let is_near = wanted.is_none() || far(mode) * 1000 <= rate * SAME;
            (mode.width, mode.height) == (width, height) && is_near
        };
        let all = offered.iter().enumerate().filter(|(_, mode)| fits(mode));
        all.min_by_key(|(_, mode)| far(mode)).map(|(n, _)| n)
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rate = f64::from(self.rate) / 1000.0;
        write!(f, "{}x{}@{rate}", self.width, self.height)
    }
}

impl FromStr for Mode {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let read = || {
            let (size, rate) = text.split_once('@')?;
            let (width, height) = size.split_once('x')?;
            let rate: f64 = rate.parse().ok()?;
            Some(Self {
                width: width.parse().ok().filter(|width| *width > 0)?,
                height: height.parse().ok().filter(|height| *height > 0)?,
                rate: (1.0..=1000.0)
                    .contains(&rate)
                    .then_some((rate * 1000.0).round() as u32)?,
            })
        };
        read().ok_or("a mode is like 1920x1080@30")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modes(texts: &[&str]) -> Vec<Mode> {
        texts.iter().map(|text| text.parse().unwrap()).collect()
    }

    /// The mode that is taken, as text.
    fn picked(offered: &[&str], own: (u32, u32), wanted: Option<&str>) -> Option<String> {
        let offered = modes(offered);
        let wanted = wanted.map(|text| text.parse().unwrap());
        Mode::pick(&offered, own, wanted).map(|n| offered[n].to_string())
    }

    /// What the converter of the vestibule in Poprad offers.
    const CONVERTER: [&str; 9] = [
        "1920x1080@60",
        "1920x1080@59.94",
        "1920x1080@50",
        "1920x1080@29.97",
        "1920x1080@25",
        "1920x1080@23.98",
        "1280x720@60",
        "1280x720@59.94",
        "1280x720@50",
    ];
    const FULL_HD: (u32, u32) = (1920, 1080);

    #[test]
    fn the_wanted_mode_is_taken_or_none() {
        let pick = |wanted| picked(&CONVERTER, FULL_HD, Some(wanted));
        assert_eq!(pick("1920x1080@50").unwrap(), "1920x1080@50");
        assert_eq!(pick("1920x1080@30").unwrap(), "1920x1080@29.97");
        assert_eq!(pick("1920x1080@59.94").unwrap(), "1920x1080@59.94");
        assert_eq!(pick("1280x720@60").unwrap(), "1280x720@60");
        assert_eq!(pick("1280x720@30"), None);
        assert_eq!(pick("1920x1080@48"), None);
        assert_eq!(pick("3840x2160@60"), None);
        // The exact rate wins over the one that is almost the same.
        let both = ["1920x1080@29.97", "1920x1080@30"];
        assert_eq!(
            picked(&both, FULL_HD, Some("1920x1080@30")).unwrap(),
            "1920x1080@30"
        );
        // Two thousandths are the same, more is not.
        let near = |rate| picked(&[rate], (10, 10), Some("10x10@100")).is_some();
        assert!(near("10x10@100.2") && near("10x10@99.8"));
        assert!(!near("10x10@100.201") && !near("10x10@99.799"));
    }

    #[test]
    fn a_screen_has_its_own_size_near_60() {
        assert_eq!(picked(&CONVERTER, FULL_HD, None).unwrap(), "1920x1080@60");
        assert_eq!(
            picked(&CONVERTER, (1280, 720), None).unwrap(),
            "1280x720@60"
        );
        let fast = ["2560x1440@144", "2560x1440@59.95", "1920x1080@60"];
        assert_eq!(
            picked(&fast, (2560, 1440), None).unwrap(),
            "2560x1440@59.95"
        );
        // Whatever rate there is.
        assert_eq!(picked(&fast[..1], (2560, 1440), None).unwrap(), fast[0]);
        assert_eq!(picked(&fast, (3840, 2160), None), None);
    }

    #[test]
    fn a_mode_is_read_as_it_is_written() {
        for text in ["1920x1080@30", "1920x1080@29.97", "4096x2160@23.976"] {
            assert_eq!(text.parse::<Mode>().unwrap().to_string(), text);
        }
        for wrong in [
            "",
            "1920x1080",
            "1920@30",
            "x1080@30",
            "0x1080@30",
            "1920x0@30",
            "1920x1080@0",
            "1920x1080@-30",
            "1920x1080@1001",
            "1920x1080@nan",
            "1920x1080@30p",
        ] {
            assert!(wrong.parse::<Mode>().is_err(), "{wrong}");
        }
    }
}
