//! Per-monitor overlay placement (OVL-008, F-OV-06): what to save and where to restore.
//!
//! Placements live in `Settings.overlay.placements`, most recently used first, keyed by
//! monitor name and resolution (`\\.\DISPLAY1@2560x1440`). On launch the first saved
//! placement whose monitor is attached wins; if none is, the panel goes to the top right of
//! the primary monitor. Pure logic; [`super::overlay`] does the window calls.

use veilr_contract::{MonitorPlacement, OverlaySettings};

use super::movement::Rect;
use super::overlay::OPACITY_RANGE;

/// Most monitors remembered; older entries are dropped.
pub const MAX_PLACEMENTS: usize = 8;
/// Font size range (USA-003).
pub const FONT_SIZE_RANGE: (u8, u8) = (12, 20);

/// A monitor, as needed to match and clamp placements.
#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    /// OS name, for example `\\.\DISPLAY1`.
    pub name: String,
    /// Full monitor rectangle, physical px.
    pub rect: Rect,
    /// Work area (without the taskbar), physical px.
    pub work_area: Rect,
    /// DPI scale.
    pub scale: f64,
}

/// The settings key for a monitor: name plus resolution, so the same port with a different
/// screen attached doesn't reuse a stale position.
pub fn monitor_key(name: &str, width: u32, height: u32) -> String {
    format!("{name}@{width}x{height}")
}

impl Display {
    /// This monitor's key.
    pub fn key(&self) -> String {
        monitor_key(&self.name, self.rect.width, self.rect.height)
    }
}

/// The saved placement to restore and the monitor it is on, or `None` to use the default
/// (top right of the primary monitor).
pub fn restore<'a>(
    placements: &'a [MonitorPlacement],
    displays: &'a [Display],
) -> Option<(&'a MonitorPlacement, &'a Display)> {
    placements.iter().find_map(|p| {
        displays
            .iter()
            .find(|d| d.key() == p.monitor_key)
            .map(|d| (p, d))
    })
}

/// Where the window goes: `(x, y)` physical, kept inside `work_area`. A saved position
/// partly off screen (the taskbar moved, the resolution's work area shrank) is pulled in.
pub fn clamp_position(x: i32, y: i32, size: (u32, u32), work_area: Rect) -> (i32, i32) {
    let axis = |pos: i32, len: u32, start: i32, area: u32| {
        let max = (i64::from(start) + i64::from(area) - i64::from(len)).max(i64::from(start));
        i64::from(pos).clamp(i64::from(start), max) as i32
    };
    (
        axis(x, size.0, work_area.x, work_area.width),
        axis(y, size.1, work_area.y, work_area.height),
    )
}

/// Saves `p` as the most recent placement, replacing its monitor's old entry.
pub fn upsert(placements: &[MonitorPlacement], p: MonitorPlacement) -> Vec<MonitorPlacement> {
    let mut out = Vec::with_capacity(placements.len() + 1);
    let key = p.monitor_key.clone();
    out.push(p);
    out.extend(placements.iter().filter(|q| q.monitor_key != key).cloned());
    out.truncate(MAX_PLACEMENTS);
    out
}

/// Opacity as stored per monitor (whole percent, 40..=100).
pub fn opacity_pct(opacity: f32) -> u8 {
    (opacity.clamp(OPACITY_RANGE.0, OPACITY_RANGE.1) * 100.0).round() as u8
}

/// Opacity from a per-monitor percentage, clamped (OVL-009).
pub fn opacity_from_pct(pct: u8) -> f32 {
    (f32::from(pct) / 100.0).clamp(OPACITY_RANGE.0, OPACITY_RANGE.1)
}

/// Clamps a font size into 12..=20 px (USA-003).
pub fn font_size(px: u8) -> u8 {
    px.clamp(FONT_SIZE_RANGE.0, FONT_SIZE_RANGE.1)
}

/// The opacity and layout to start with: the restored monitor's own values when it has
/// them, otherwise the global ones.
pub fn initial_look(
    overlay: &OverlaySettings,
    restored: Option<&MonitorPlacement>,
) -> (f32, veilr_contract::OverlayLayout) {
    let opacity = restored
        .and_then(|p| p.opacity_pct)
        .map(opacity_from_pct)
        .unwrap_or(overlay.opacity.clamp(OPACITY_RANGE.0, OPACITY_RANGE.1));
    let layout = restored.and_then(|p| p.layout).unwrap_or(overlay.layout);
    (opacity, layout)
}

#[cfg(test)]
mod tests {
    use veilr_contract::OverlayLayout;

    use super::*;

    fn display(name: &str, x: i32, w: u32, h: u32) -> Display {
        let rect = Rect {
            x,
            y: 0,
            width: w,
            height: h,
        };
        Display {
            name: name.into(),
            rect,
            work_area: Rect {
                height: h - 48,
                ..rect
            },
            scale: 1.0,
        }
    }

    fn placement(key: &str, x: i32) -> MonitorPlacement {
        MonitorPlacement {
            monitor_key: key.into(),
            x,
            y: 40,
            width: 420,
            height: 560,
            layout: None,
            opacity_pct: None,
        }
    }

    #[test]
    fn keys_include_resolution() {
        assert_eq!(
            monitor_key(r"\\.\DISPLAY1", 2560, 1440),
            r"\\.\DISPLAY1@2560x1440"
        );
        assert_eq!(display("A", 0, 1920, 1080).key(), "A@1920x1080");
    }

    #[test]
    fn restores_the_most_recent_attached_monitor() {
        let displays = [display("A", 0, 1920, 1080), display("B", -2560, 2560, 1440)];
        let saved = [
            placement("C@1920x1080", 10), // unplugged
            placement("B@2560x1440", -900),
            placement("A@1920x1080", 1400),
        ];
        let (p, d) = restore(&saved, &displays).unwrap();
        assert_eq!((p.x, d.name.as_str()), (-900, "B"));
    }

    #[test]
    fn missing_monitor_or_new_resolution_falls_back() {
        let displays = [display("A", 0, 2560, 1440)];
        // Same port, different resolution: not a match, so the caller uses top right.
        assert!(restore(&[placement("A@1920x1080", 100)], &displays).is_none());
        assert!(restore(&[], &displays).is_none());
    }

    #[test]
    fn off_screen_positions_are_pulled_in() {
        let wa = display("A", 0, 1920, 1080).work_area;
        assert_eq!(clamp_position(1800, 900, (420, 560), wa), (1500, 472));
        assert_eq!(clamp_position(-50, -5, (420, 560), wa), (0, 0));
        assert_eq!(clamp_position(300, 200, (420, 560), wa), (300, 200));
    }

    #[test]
    fn upsert_moves_to_front_replaces_and_caps() {
        let saved: Vec<_> = (0..MAX_PLACEMENTS)
            .map(|i| placement(&format!("M{i}@1x1"), 0))
            .collect();
        let out = upsert(&saved, placement("M3@1x1", 77));
        assert_eq!(out.len(), MAX_PLACEMENTS);
        assert_eq!((out[0].monitor_key.as_str(), out[0].x), ("M3@1x1", 77));
        assert_eq!(out.iter().filter(|p| p.monitor_key == "M3@1x1").count(), 1);
        let out = upsert(&saved, placement("New@1x1", 1));
        assert_eq!(out.len(), MAX_PLACEMENTS);
        assert_eq!(out[0].monitor_key, "New@1x1");
        assert!(
            out.iter().all(|p| p.monitor_key != "M7@1x1"),
            "oldest dropped"
        );
    }

    #[test]
    fn opacity_and_font_ranges() {
        assert_eq!(opacity_pct(0.92), 92);
        assert_eq!(opacity_pct(0.1), 40);
        assert_eq!(opacity_from_pct(150), 1.0);
        assert_eq!(opacity_from_pct(10), 0.4);
        assert_eq!(font_size(8), 12);
        assert_eq!(font_size(16), 16);
        assert_eq!(font_size(40), 20);
    }

    #[test]
    fn per_monitor_look_overrides_global() {
        let global = OverlaySettings::default();
        assert_eq!(initial_look(&global, None), (0.92, OverlayLayout::Expanded));
        let p = MonitorPlacement {
            layout: Some(OverlayLayout::Compact),
            opacity_pct: Some(60),
            ..placement("A@1x1", 0)
        };
        assert_eq!(
            initial_look(&global, Some(&p)),
            (0.6, OverlayLayout::Compact)
        );
    }
}
