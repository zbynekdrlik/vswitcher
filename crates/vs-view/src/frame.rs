use vs_api::{Layout, SourceId};
use vs_look::{Rect, spots};

/// Where the parts of the window are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub(crate) view: Rect,
    pub(crate) bar: Rect,
}

impl Frame {
    /// The bar is at the bottom, and the view is as big as it can be above it. On the screen of the strih,
    /// 2560 x 1600, a view of 2560 x 1440 is shown pixel by pixel.
    pub(crate) fn new((width, height): (u32, u32), view: (u32, u32)) -> Self {
        let bar = (width / 16).min(height);
        let free = height - bar;
        let share = f64::min(
            f64::from(width) / f64::from(view.0),
            f64::from(free) / f64::from(view.1),
        );
        let [across, down] = [view.0, view.1].map(|side| (f64::from(side) * share).round() as u32);
        Self {
            view: Rect {
                x: (width - across) / 2,
                y: (free - down) / 2,
                width: across,
                height: down,
            },
            bar: Rect {
                x: 0,
                y: free,
                width,
                height: bar,
            },
        }
    }

    /// Whether there is room for both parts.
    pub(crate) fn is_seen(&self) -> bool {
        [self.view, self.bar]
            .iter()
            .all(|part| part.width > 0 && part.height > 0)
    }

    /// The number of the field at a place in the window, and what it shows.
    pub(crate) fn field_at(&self, layout: &Layout, x: f64, y: f64) -> Option<(usize, SourceId)> {
        let part = |at: f64, start: u32, length: u32, whole: u32| {
            (at - f64::from(start)) / f64::from(length) * f64::from(whole)
        };
        let x = part(x, self.view.x, self.view.width, layout.width);
        let y = part(y, self.view.y, self.view.height, layout.height);
        let is_in = |at: f64, start: u32, length: u32| {
            (f64::from(start)..f64::from(start + length)).contains(&at)
        };
        let mut all = spots(layout).into_iter().enumerate();
        let (number, spot) =
            all.find(|(_, s)| is_in(x, s.x, s.width) && is_in(y, s.y, s.height))?;
        Some((number, spot.source?))
    }
}

#[cfg(test)]
mod tests {
    use vs_api::{Area, Field};

    use super::*;

    fn rect(x: u32, y: u32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn the_view_is_as_big_as_it_can_be() {
        let frame = |window, view| {
            let Frame { view, bar } = Frame::new(window, view);
            (view, bar)
        };
        let view = (2560, 1440);
        // The strih, pixel by pixel.
        let whole = (rect(0, 0, 2560, 1440), rect(0, 1440, 2560, 160));
        assert_eq!(frame((2560, 1600), view), whole);
        // A wide window leaves space at the sides, a high one above and below.
        let wide = (rect(106, 0, 1707, 960), rect(0, 960, 1920, 120));
        assert_eq!(frame((1920, 1080), view), wide);
        let high = (rect(0, 145, 1000, 563), rect(0, 852, 1000, 62));
        assert_eq!(frame((1000, 914), view).1, high.1);
        assert_eq!(frame((1000, 914), view).0.width, 1000);
        assert!(frame((1000, 914), view).0.y.abs_diff(high.0.y) <= 1);
        // Nothing but the bar fits, and nothing breaks.
        assert_eq!(
            frame((160, 5), view),
            (rect(80, 0, 0, 0), rect(0, 0, 160, 5))
        );
    }

    #[test]
    fn a_tiny_window_has_no_room() {
        let is_seen = |window| Frame::new(window, (2560, 1440)).is_seen();
        assert!(is_seen((32, 20)));
        assert!(is_seen((1280, 82)));
        // The bar takes all of it.
        assert!(!is_seen((1280, 80)));
        assert!(!is_seen((1280, 40)));
        // There is no bar.
        assert!(!is_seen((15, 100)));
        let flat = |width, height| Frame {
            view: rect(0, 0, width, height),
            bar: rect(0, 0, 9, 9),
        };
        assert!(!flat(0, 9).is_seen());
        assert!(!flat(9, 0).is_seen());
    }

    #[test]
    fn a_place_in_the_window_is_a_field() {
        let layout = Layout {
            width: 2560,
            height: 1440,
            areas: vec![Area {
                x: 1280,
                y: 720,
                width: 1280,
                height: 720,
                cols: 2,
                rows: 1,
                fields: vec![Field::of("cam1"), Field::default()],
            }],
        };
        let at = |x, y| {
            let frame = Frame::new((1920, 1080), (2560, 1440));
            frame.field_at(&layout, x, y).map(|(n, id)| (n, id.0))
        };
        // The view starts at 106 and is 1707 x 960, so the first field starts at 959.5, 480.
        let first = Some((0, "cam1".to_string()));
        assert_eq!(at(960.0, 480.5), first);
        assert_eq!(at(959.0, 480.5), None);
        assert_eq!(at(960.0, 479.5), None);
        assert_eq!(at(1386.0, 959.0), first);
        assert_eq!(at(1387.0, 959.0), None, "a free field");
        assert_eq!(at(50.0, 500.0), None);
        assert_eq!(at(1900.0, 500.0), None);
    }
}
