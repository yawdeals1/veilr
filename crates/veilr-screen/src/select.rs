//! Which monitor to capture (SCR-001). Pure logic, tested without displays.

use veilr_contract::MonitorSel;

/// A rectangle in physical desktop pixels (the same space as Tauri's `outer_position`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
}

impl PixelRect {
    /// Right edge (exclusive).
    pub fn right(&self) -> i64 {
        i64::from(self.x) + i64::from(self.width)
    }

    /// Bottom edge (exclusive).
    pub fn bottom(&self) -> i64 {
        i64::from(self.y) + i64::from(self.height)
    }

    /// The overlap of two rectangles, if any.
    pub fn intersect(&self, other: &PixelRect) -> Option<PixelRect> {
        let x0 = i64::from(self.x).max(i64::from(other.x));
        let y0 = i64::from(self.y).max(i64::from(other.y));
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        (x1 > x0 && y1 > y0).then(|| PixelRect {
            x: x0 as i32,
            y: y0 as i32,
            width: (x1 - x0) as u32,
            height: (y1 - y0) as u32,
        })
    }

    /// Area in pixels.
    pub fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    /// Squared distance from this rectangle's centre to `other`'s centre.
    fn centre_distance_sq(&self, other: &PixelRect) -> i64 {
        let cx = |r: &PixelRect| i64::from(r.x) + i64::from(r.width) / 2;
        let cy = |r: &PixelRect| i64::from(r.y) + i64::from(r.height) / 2;
        let (dx, dy) = (cx(self) - cx(other), cy(self) - cy(other));
        dx * dx + dy * dy
    }
}

/// One display, as the capture backend reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    /// OS device name, for example `\\.\DISPLAY1`.
    pub name: String,
    /// Position and size in physical desktop pixels.
    pub rect: PixelRect,
    /// The Windows primary display.
    pub is_primary: bool,
}

/// Picks the monitor for `sel`, given where the overlay is. Returns an index into
/// `monitors`, or `None` when there are none.
///
/// - `Overlay`: the monitor holding most of the overlay; if the overlay is off every
///   monitor, the nearest one; if its position is unknown, the primary.
/// - `Primary`: the primary monitor (or the first, if none is flagged).
/// - `Named`: that monitor; if it was unplugged, falls back to `Overlay`.
pub fn choose(
    monitors: &[MonitorInfo],
    sel: &MonitorSel,
    overlay: Option<PixelRect>,
) -> Option<usize> {
    if monitors.is_empty() {
        return None;
    }
    let primary = || monitors.iter().position(|m| m.is_primary).or(Some(0));
    match sel {
        MonitorSel::Primary => primary(),
        MonitorSel::Named { name } => monitors
            .iter()
            .position(|m| &m.name == name)
            .or_else(|| choose(monitors, &MonitorSel::Overlay, overlay)),
        MonitorSel::Overlay => {
            let Some(o) = overlay else {
                return primary();
            };
            let best = monitors
                .iter()
                .enumerate()
                .filter_map(|(i, m)| m.rect.intersect(&o).map(|r| (i, r.area())))
                .max_by_key(|&(_, area)| area)
                .map(|(i, _)| i);
            best.or_else(|| {
                monitors
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, m)| m.rect.centre_distance_sq(&o))
                    .map(|(i, _)| i)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(name: &str, x: i32, y: i32, w: u32, h: u32, primary: bool) -> MonitorInfo {
        MonitorInfo {
            name: name.into(),
            rect: PixelRect {
                x,
                y,
                width: w,
                height: h,
            },
            is_primary: primary,
        }
    }

    /// A 1440p monitor left of a 1080p primary (negative origin).
    fn two() -> Vec<MonitorInfo> {
        vec![
            mon(r"\\.\DISPLAY1", 0, 0, 1920, 1080, true),
            mon(r"\\.\DISPLAY2", -2560, -200, 2560, 1440, false),
        ]
    }

    fn panel(x: i32, y: i32) -> Option<PixelRect> {
        Some(PixelRect {
            x,
            y,
            width: 420,
            height: 560,
        })
    }

    #[test]
    fn overlay_monitor_is_the_one_holding_the_panel() {
        let m = two();
        assert_eq!(choose(&m, &MonitorSel::Overlay, panel(1400, 40)), Some(0));
        assert_eq!(choose(&m, &MonitorSel::Overlay, panel(-1000, 300)), Some(1));
    }

    #[test]
    fn panel_straddling_two_monitors_goes_to_the_bigger_share() {
        let m = two();
        // 300 px on DISPLAY2, 120 px on DISPLAY1.
        assert_eq!(choose(&m, &MonitorSel::Overlay, panel(-300, 100)), Some(1));
        assert_eq!(choose(&m, &MonitorSel::Overlay, panel(-100, 100)), Some(0));
    }

    #[test]
    fn panel_off_screen_uses_nearest_and_unknown_uses_primary() {
        let m = two();
        assert_eq!(choose(&m, &MonitorSel::Overlay, panel(5000, 100)), Some(0));
        assert_eq!(choose(&m, &MonitorSel::Overlay, panel(-6000, 100)), Some(1));
        let mut m = two();
        m.swap(0, 1);
        assert_eq!(choose(&m, &MonitorSel::Overlay, None), Some(1));
    }

    #[test]
    fn named_and_primary() {
        let m = two();
        let named = |n: &str| MonitorSel::Named { name: n.into() };
        assert_eq!(choose(&m, &named(r"\\.\DISPLAY2"), None), Some(1));
        // Unplugged: falls back to the overlay's monitor.
        assert_eq!(
            choose(&m, &named(r"\\.\DISPLAY9"), panel(-1000, 0)),
            Some(1)
        );
        assert_eq!(choose(&m, &MonitorSel::Primary, panel(-1000, 0)), Some(0));
        assert_eq!(choose(&[], &MonitorSel::Primary, None), None);
    }

    #[test]
    fn intersection() {
        let a = PixelRect {
            x: 0,
            y: 0,
            width: 100,
            height: 100,
        };
        let b = PixelRect {
            x: 50,
            y: -10,
            width: 100,
            height: 30,
        };
        assert_eq!(
            a.intersect(&b),
            Some(PixelRect {
                x: 50,
                y: 0,
                width: 50,
                height: 20
            })
        );
        let far = PixelRect { x: 100, ..b };
        assert_eq!(a.intersect(&far), None);
    }
}
