use fluentcal_core::layout::Rect;

#[derive(Default)]
pub(super) struct UserPlacement {
    generation: u64,
    active: bool,
    in_size_move: bool,
    restore_pending: bool,
    origin: Option<Rect>,
    moving: bool,
}

impl UserPlacement {
    pub(super) fn position_notice_due(&self) -> bool { !self.active }

    pub(super) fn in_size_move(&self) -> bool { self.in_size_move }

    pub(super) fn begin(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.active = true;
        self.in_size_move = true;
        self.origin = None;
        self.moving = false;
    }

    pub(super) fn start_at(&mut self, origin: Option<Rect>) {
        self.begin();
        self.origin = origin;
    }

    pub(super) fn moving(&mut self) {
        self.moving = true;
    }

    pub(super) fn move_origin(&self) -> Option<Rect> {
        self.origin.filter(|_| self.active && self.moving && !self.restore_pending)
    }

    pub(super) fn display_due(&mut self) -> bool {
        if self.active {
            self.restore_pending = true;
            return false;
        }
        true
    }

    pub(super) fn end_message(&mut self) -> u64 {
        if !self.active { self.begin(); }
        self.in_size_move = false;
        self.generation
    }

    pub(super) fn finish(&mut self, generation: u64) -> Option<bool> {
        if !self.active || self.generation != generation { return None; }
        self.active = false;
        self.in_size_move = false;
        Some(std::mem::take(&mut self.restore_pending))
    }

    pub(super) fn reset(&mut self) {
        *self = Self { generation: self.generation.wrapping_add(1), ..Self::default() };
    }
}

/// Tracks the user's acrylic preference separately from its live DWM accent state.
/// Windows' legacy ACCENT_ENABLE_ACRYLICBLURBEHIND (state 4) stalls DWM during a native
/// move/resize modal loop, so it is suspended on WM_ENTERSIZEMOVE and restored on WM_EXITSIZEMOVE.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AcrylicState {
    enabled: bool,
    suspended: bool,
}

impl AcrylicState {
    pub(super) fn set(&mut self, enable: bool, in_size_move: bool) -> Option<u32> {
        let was_applied = self.enabled && !self.suspended;
        self.enabled = enable;
        self.suspended = enable && in_size_move;
        let now_applied = self.enabled && !self.suspended;
        if now_applied {
            Some(4)
        } else if was_applied {
            Some(0)
        } else {
            None
        }
    }

    pub(super) fn begin_gesture(&mut self) -> Option<u32> {
        if self.enabled && !self.suspended {
            self.suspended = true;
            return Some(0);
        }
        None
    }

    pub(super) fn end_gesture(&mut self) -> Option<u32> {
        if self.suspended {
            self.suspended = false;
            if self.enabled {
                return Some(4);
            }
        }
        None
    }

    pub(super) fn reset_gesture(&mut self) {
        self.suspended = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{AcrylicState, UserPlacement};
    use fluentcal_core::layout::{target, Home, Mon, Rect};

    #[test]
    fn acrylic_suspends_during_size_move_and_tracks_live_toggles() {
        let mut a = AcrylicState::default();
        assert_eq!(a.begin_gesture(), None);
        assert_eq!(a.end_gesture(), None);

        assert_eq!(a.set(true, false), Some(4));
        assert_eq!(a.begin_gesture(), Some(0));
        assert_eq!(a.begin_gesture(), None, "repeated enter is a no-op");
        assert_eq!(a.end_gesture(), Some(4));
        assert_eq!(a.end_gesture(), None);

        // Disabling acrylic mid-drag must not re-enable it when the drag ends.
        assert_eq!(a.begin_gesture(), Some(0));
        assert_eq!(a.set(false, true), None, "already disabled while suspended");
        assert_eq!(a.end_gesture(), None);

        // Enabling acrylic mid-drag defers applying state 4 until the drag ends.
        assert_eq!(a.set(true, true), None);
        assert_eq!(a.end_gesture(), Some(4));

        // Window recreation clears temporary suspension and re-applies state 4.
        assert_eq!(a.begin_gesture(), Some(0));
        a.reset_gesture();
        assert_eq!(a.end_gesture(), None);
        assert_eq!(a.set(true, false), Some(4));
        assert_eq!(a.set(false, false), Some(0));
    }

    #[test]
    fn in_size_move_clears_at_exit_message_while_placement_waits_for_save() {
        let mut p = UserPlacement::default();
        assert!(!p.in_size_move());
        p.begin();
        assert!(p.in_size_move());
        let gen = p.end_message();
        assert!(!p.in_size_move());
        assert!(!p.position_notice_due(), "still waiting for deferred save_home");
        assert_eq!(p.finish(gen), Some(false));
        assert!(!p.in_size_move());
    }

    #[test]
    fn only_a_real_move_can_collapse_the_calendar() {
        let rect = Rect { x: 50, y: 60, w: 800, h: 600 };
        let mut p = UserPlacement::default();
        p.start_at(Some(rect));
        assert_eq!(p.move_origin(), None, "resize or simple click");
        p.moving();
        assert_eq!(p.move_origin(), Some(rect));
        assert!(!p.display_due());
        assert_eq!(p.move_origin(), None, "monitor rearranged during move");
        let end = p.end_message();
        assert_eq!(p.finish(end), Some(true));
        p.start_at(Some(rect));
        assert_eq!(p.move_origin(), None, "no stale move on next resize");
    }

    #[test]
    fn a_native_gesture_does_not_schedule_monitor_enumeration_per_position() {
        let mut placement = UserPlacement::default();
        assert!(placement.position_notice_due());
        placement.begin();
        let notices = (0..240).filter(|_| placement.position_notice_due()).count();
        assert_eq!(notices, 0, "ordinary drag and resize ticks must not queue monitor scans");
        let end = placement.end_message();
        assert!(!placement.position_notice_due());
        assert_eq!(placement.finish(end), Some(false));
        assert!(placement.position_notice_due());
    }

    #[test]
    fn delayed_display_restore_does_not_pull_a_drag_back_home() {
        let screen = Rect { x: 0, y: 0, w: 1920, h: 1080 };
        let monitors = [Mon { name: "fixture".into(), rect: screen, work: screen, primary: true, scale: 1.0 }];
        let home = Home { x: 80, y: 80, w: 1000, h: 720, monitor: None };
        let dragged = Rect { x: 200, y: 110, ..home.rect() };
        let mut position = dragged;
        let mut placement = UserPlacement::default();
        assert_eq!(target(&monitors, Some(&home), Some(position)), Some(home.rect()));
        placement.begin();
        for _ in 0..2 {
            if placement.display_due() {
                position = target(&monitors, Some(&home), Some(position)).unwrap();
            }
            assert_eq!(position, dragged, "a delayed display check interrupted the gesture");
        }
        let end = placement.end_message();
        assert!(!placement.display_due(), "the end message is queued but the new home is not yet saved");
        assert_eq!(placement.finish(end), Some(true));
        let saved = Home::from_user_rect(&monitors, position).unwrap();
        assert!(placement.display_due());
        assert_eq!(target(&monitors, Some(&saved), Some(position)), Some(dragged));
    }

    #[test]
    fn stale_end_does_not_finish_a_new_gesture_or_recreated_window() {
        let mut placement = UserPlacement::default();
        placement.begin();
        let first = placement.end_message();
        assert!(!placement.display_due());
        placement.begin();
        assert_eq!(placement.finish(first), None);
        assert_eq!(placement.finish(placement.generation), Some(true));
        placement.begin();
        let before_recreation = placement.end_message();
        assert!(!placement.display_due());
        placement.reset();
        assert_eq!(placement.finish(before_recreation), None);
        assert!(placement.display_due());
        let end_without_begin = placement.end_message();
        assert_eq!(placement.finish(end_without_begin), Some(false));
    }
}
