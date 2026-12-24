//! The live desk window's state and how the app refreshes it.

use fluentcal_core::i18n::{trf};

use super::vm::DeskUi;
use crate::app::App;
use crate::theme::{apply, Look};
use crate::DeskWindow;
use slint::ComponentHandle;

/// A chip being dragged onto another day.
pub struct Drag {
    pub key: String,
    pub task_id: String,
    /// The occurrence's date (repeating tasks: identifies the instance).
    pub date: String,
    pub title: String,
    /// Where the press was (window logical px).
    pub x: f32,
    pub y: f32,
    /// Days from the occurrence's start to the day under the press: keeps a multi-day bar
    /// under the pointer.
    pub offset: i32,
    pub active: bool,
    /// Out of the "+N" list (the list hides while it is on its way and closes when it lands).
    pub from_list: bool,
    /// … and the list's data changed meanwhile: it is filled again when the drag ends.
    pub stale: bool,
}

pub struct DeskLive {
    pub window: DeskWindow,
    pub ui: DeskUi,
    pub room: Option<super::vm::Room>,
    pub drag: Option<Drag>,
    /// A to-do of the column being dragged to another place (GitHub #7).
    pub side_drag: Option<super::reorder::SideDrag>,
    pub toast_timer: slint::Timer,
    pub flash_timer: slint::Timer,
    pub flash_stop_timer: slint::Timer,
    /// Scale factor the theme images (shadows) were rendered for.
    pub scale: f32,
    /// Week-row layout was deferred or simplified during a live resize gesture.
    pub deferred_capacity: bool,
    /// Last throttled fit-rows update inside a live resize gesture.
    pub resize_sync_at: Option<std::time::Instant>,
    pub gantt: super::gantt::GanttUi,
    pub popups: super::popups::Popups,
}

impl DeskLive {
    pub fn new(window: DeskWindow, ui: DeskUi) -> DeskLive {
        super::install_note_tooltips(&window);
        DeskLive { window, ui, room: None, drag: None, side_drag: None, toast_timer: Default::default(), flash_timer: Default::default(), flash_stop_timer: Default::default(), scale: 0.0, deferred_capacity: false, resize_sync_at: None, gantt: Default::default(), popups: Default::default() }
    }
}

impl App {
    /// Everything the desk window shows.
    pub fn desk_refresh(&mut self) {
        let today = self.today();
        super::vm::tidy_filter(&self.doc, &mut self.desk.ui);
        let d = &self.desk;
        super::push_all(&d.window, &self.doc, &d.ui, &today, d.room, &self.tokens);
        self.desk_refresh_status();
        self.gantt_refresh();
        self.desk_refresh_overlays();
    }

    /// The parts that follow tasks (week rows, countdowns).
    pub fn desk_refresh_data(&mut self) {
        let today = self.today();
        super::vm::tidy_filter(&self.doc, &mut self.desk.ui);
        let d = &self.desk;
        super::push_weeks(&d.window, &self.doc, &d.ui, &today, d.room, &self.tokens);
        self.gantt_refresh();
        self.desk_refresh_overlays();
    }

    /// The open day list and search results, and the info bars.
    pub fn desk_refresh_overlays(&mut self) {
        self.desk_refresh_day_list();
        self.desk_filter_refresh();
        self.desk_search_refresh();
        self.desk_changes_refresh();
        self.desk_refresh_bars();
        self.group_delete_refresh(crate::group_delete::Host::Desk);
    }

    /// Title, paging and selection (after paging or a view switch).
    pub fn desk_refresh_view(&mut self) {
        self.desk_refresh();
    }

    /// Sync button and save error.
    pub fn desk_refresh_status(&mut self) {
        let w = &self.desk.window;
        let s = &self.sync;
        w.set_sync_enabled(s.enabled);
        w.set_sync_busy(s.syncing);
        if s.syncing && slint::Model::row_count(&w.get_spin_frames()) == 0 {
            let frames: Vec<slint::SharedString> = crate::spin::frames('\u{E895}').iter().map(|f| f.as_str().into()).collect();
            w.set_spin_frames(slint::ModelRc::new(slint::VecModel::from(frames)));
        }
        w.set_sync_failed(s.error.is_some());
        let line = fluentcal_core::sync_text::status_line(s, fluentcal_core::date::now_ms(), fluentcal_core::date::utc_offset_minutes());
        w.set_sync_tip(trf("{0}（点击立即同步）", &[format!("{}", line)]).into());
    }

    /// The room the layout gives the rows changed (lanes, or the grid for rows that follow
    /// their tasks): lay the chips out again.
    pub fn desk_sync_capacity(&mut self) {
        self.desk_sync_capacity_with(crate::platform::desk::in_size_move(), std::time::Instant::now());
    }

    pub fn desk_sync_capacity_with(&mut self, in_size_move: bool, now: std::time::Instant) {
        let calendar = &self.doc.settings.calendar;
        if matches!(calendar.view.as_str(), "list" | "gantt") || !in_size_move {
            self.desk.deferred_capacity = false;
            self.desk.resize_sync_at = None;
            let desk = &mut self.desk;
            super::sync_grid_capacity(&desk.window, &self.doc, &desk.ui, &self.day, &mut desk.room, &self.tokens);
            return;
        }
        // Inside Windows' native resize modal loop (WM_ENTERSIZEMOVE..WM_EXITSIZEMOVE), Slint
        // already stretches equal-height rows and columns smoothly. Deferring week-row rebuilds
        // and smart title-wrap probes avoids running full month layout + text measurement per px.
        self.desk.deferred_capacity = true;
        if !calendar.fit_rows {
            return;
        }
        let next = super::room_of(&self.desk.window, true, false);
        let vertical_changed = match (self.desk.room, next) {
            (Some(prev), Some(cur)) => {
                prev.grid_h != cur.grid_h || prev.top != cur.top || prev.lane != cur.lane || prev.gap != cur.gap
            }
            _ => true,
        };
        if !vertical_changed {
            return;
        }
        const FIT_THROTTLE: std::time::Duration = std::time::Duration::from_millis(50);
        if self.desk.resize_sync_at.is_some_and(|t| now.duration_since(t) < FIT_THROTTLE) {
            return;
        }
        self.desk.resize_sync_at = Some(now);
        self.desk.room = next;
        let desk = &self.desk;
        super::push_week_rows_fast(&desk.window, &self.doc, &desk.ui, &self.day, next, &self.tokens);
    }

    /// Completes any week-row layout deferred during a native resize gesture.
    pub fn desk_finish_resize_sync(&mut self) {
        if !std::mem::take(&mut self.desk.deferred_capacity) {
            return;
        }
        self.desk.resize_sync_at = None;
        self.desk.room = None;
        self.desk_sync_capacity();
    }

    /// Theme global of the desk window (and its chip colours, which come from the theme).
    pub fn desk_apply_theme(&mut self) {
        let scale = self.desk.window.window().scale_factor();
        self.desk.scale = scale;
        let look = Look {
            tokens: &self.tokens,
            desk: &self.style,
            reduce_motion: self.doc.settings.theme.reduce_motion,
            win11: crate::fonts::is_win11(),
            scale,
        };
        apply(&self.desk.window, &look);
        // Gantt bars: 0 1px 2px rgba(0,0,0,.12).
        let bar = [fluentcal_core::theme::Shadow { x: 0.0, y: 1.0, blur: 2.0, color: fluentcal_core::theme::Rgba::new(0.0, 0.0, 0.0, 0.12) }];
        slint::ComponentHandle::global::<crate::GanttData>(&self.desk.window).set_bar_shadow(crate::shadow::render(&bar, 4.0, scale));
        self.desk_refresh_data();
    }

    /// The window moved to a screen with another scale: the shadow images follow.
    pub fn desk_check_scale(&mut self) {
        if (self.desk.window.window().scale_factor() - self.desk.scale).abs() > 0.01 {
            self.desk_apply_theme();
        }
    }

    pub fn today(&self) -> String {
        fluentcal_core::date::local_of_ms(fluentcal_core::date::now_ms(), fluentcal_core::date::utc_offset_minutes()).0
    }
}
