//! Move-by-hotkey maths (OVL-007): 40 px per press, 10 px with the nudge modifier,
//! clamped so the panel stays inside the current monitor's work area.

use veilr_contract::HotkeyAction;

/// Step for the move modifier (Ctrl + Arrow), logical px.
pub const MOVE_STEP_PX: f64 = 40.0;
/// Step for the nudge modifier (Ctrl + Shift + Arrow), logical px.
pub const NUDGE_STEP_PX: f64 = 10.0;

/// A move direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Towards smaller x.
    Left,
    /// Towards larger x.
    Right,
    /// Towards smaller y.
    Up,
    /// Towards larger y.
    Down,
}

impl Direction {
    /// The direction for a move hotkey action, if it is one.
    pub fn from_action(action: HotkeyAction) -> Option<Self> {
        match action {
            HotkeyAction::MoveLeft => Some(Self::Left),
            HotkeyAction::MoveRight => Some(Self::Right),
            HotkeyAction::MoveUp => Some(Self::Up),
            HotkeyAction::MoveDown => Some(Self::Down),
            _ => None,
        }
    }
}

/// A rectangle in physical px.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
}

/// Converts a logical step into physical px for a monitor's scale factor.
pub fn physical_step(logical_px: f64, scale_factor: f64) -> i32 {
    (logical_px * scale_factor).round() as i32
}

/// New top-left position after moving `window` by `step` physical px in `dir`, clamped
/// so the window stays inside `work_area`. A window larger than the work area is pinned
/// to its top-left corner.
pub fn moved(window: Rect, dir: Direction, step: i32, work_area: Rect) -> (i32, i32) {
    let (dx, dy) = match dir {
        Direction::Left => (-step, 0),
        Direction::Right => (step, 0),
        Direction::Up => (0, -step),
        Direction::Down => (0, step),
    };
    let x = clamp_axis(
        window.x.saturating_add(dx),
        window.width,
        work_area.x,
        work_area.width,
    );
    let y = clamp_axis(
        window.y.saturating_add(dy),
        window.height,
        work_area.y,
        work_area.height,
    );
    (x, y)
}

fn clamp_axis(pos: i32, size: u32, area_start: i32, area_size: u32) -> i32 {
    let max = i64::from(area_start) + i64::from(area_size) - i64::from(size);
    let max = max.max(i64::from(area_start));
    i64::from(pos).clamp(i64::from(area_start), max) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1920x1080 monitor with a 48 px taskbar at the bottom.
    const WORK: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1032,
    };
    const WIN: Rect = Rect {
        x: 500,
        y: 300,
        width: 420,
        height: 560,
    };

    #[test]
    fn step_sizes() {
        assert_eq!(moved(WIN, Direction::Left, 40, WORK), (460, 300));
        assert_eq!(moved(WIN, Direction::Right, 40, WORK), (540, 300));
        assert_eq!(moved(WIN, Direction::Up, 10, WORK), (500, 290));
        assert_eq!(moved(WIN, Direction::Down, 10, WORK), (500, 310));
    }

    #[test]
    fn steps_scale_with_dpi() {
        assert_eq!(physical_step(MOVE_STEP_PX, 1.0), 40);
        assert_eq!(physical_step(MOVE_STEP_PX, 1.5), 60);
        assert_eq!(physical_step(NUDGE_STEP_PX, 1.25), 13);
    }

    #[test]
    fn clamped_to_every_edge() {
        let at = |x, y| Rect { x, y, ..WIN };
        assert_eq!(moved(at(20, 300), Direction::Left, 40, WORK), (0, 300));
        assert_eq!(
            moved(at(1480, 300), Direction::Right, 40, WORK),
            (1500, 300)
        );
        assert_eq!(moved(at(500, 5), Direction::Up, 10, WORK), (500, 0));
        assert_eq!(moved(at(500, 470), Direction::Down, 40, WORK), (500, 472));
        // Already flush: pressing again doesn't move it off.
        assert_eq!(
            moved(at(1500, 472), Direction::Right, 40, WORK),
            (1500, 472)
        );
        assert_eq!(moved(at(1500, 472), Direction::Down, 40, WORK), (1500, 472));
    }

    #[test]
    fn partly_off_screen_window_is_pulled_back_in() {
        let off = Rect {
            x: -200,
            y: 1000,
            ..WIN
        };
        assert_eq!(moved(off, Direction::Up, 10, WORK), (0, 472));
    }

    #[test]
    fn secondary_monitor_with_negative_origin() {
        let left_monitor = Rect {
            x: -2560,
            y: 0,
            width: 2560,
            height: 1400,
        };
        let w = Rect {
            x: -2540,
            y: 100,
            ..WIN
        };
        assert_eq!(moved(w, Direction::Left, 40, left_monitor), (-2560, 100));
        let w = Rect {
            x: -440,
            y: 100,
            ..WIN
        };
        assert_eq!(moved(w, Direction::Right, 40, left_monitor), (-420, 100));
    }

    #[test]
    fn window_larger_than_work_area_pins_to_origin() {
        let tiny = Rect {
            x: 0,
            y: 0,
            width: 300,
            height: 150,
        };
        assert_eq!(moved(WIN, Direction::Right, 40, tiny), (0, 0));
    }

    #[test]
    fn only_move_actions_map_to_directions() {
        assert_eq!(
            Direction::from_action(HotkeyAction::MoveUp),
            Some(Direction::Up)
        );
        assert_eq!(Direction::from_action(HotkeyAction::Say), None);
    }
}
