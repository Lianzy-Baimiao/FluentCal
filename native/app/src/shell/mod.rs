//! Glue between the app and Windows: what a settings change does outside the views, the desk
//! window's layer and place, the tray, hotkeys and the platform's events.

pub mod events;
pub mod stow;
pub mod tray;

use crate::app::App;
use crate::platform::desk::{self as pd, PinMode};
use crate::platform::{autostart, screens, window};
use fluentcal_core::layout::{self, Home};
use fluentcal_core::settings::Settings;
use slint::winit_030::WinitWindowAccessor;
use slint::ComponentHandle;

pub use tray::tray_refresh;

/// Settings changed (`app.doc.settings` is the new state).
pub fn apply_settings(app: &mut App, old: &Settings) {
    let new = app.doc.settings.clone();
    let (o, n) = (&old.desk, &new.desk);
    if !n.stow_enabled && app.stowed.is_some() {
        show_desk(app);
    } else if o.stow_mode != n.stow_mode && app.stowed.is_some() {
        stow::update_auto_hide(app);
        stow::collapse(app);
    } else if o.stow_auto_hide != n.stow_auto_hide {
        stow::update_auto_hide(app);
    }
    if o.stow_layer != n.stow_layer {
        stow::update_layer(app);
    }
    if o.pin_mode != n.pin_mode {
        apply_desk_platform(app);
    } else {
        if o.click_through != n.click_through { pd::set_click_through(n.click_through); }
        if o.no_activate != n.no_activate { pd::set_no_activate(n.no_activate); }
        if o.acrylic != n.acrylic { pd::set_acrylic(n.acrylic); }
    }
    if old.shortcuts != new.shortcuts {
        events::register_hotkeys(app);
    }
    if old.sync != new.sync {
        app.cloud.reconfigure(&app.store.setting("").unwrap_or_default());
    }
    if old.general.autostart != new.general.autostart {
        autostart::sync(new.general.autostart);
    }
    if old.web != new.web {
        app.web_apply();
    }
    if old.mcp != new.mcp {
        app.mcp_apply();
    }
    // Changing window behaviour or placement does not affect the calendar's appearance.
    let look = |d: &fluentcal_core::settings::Desk| fluentcal_core::settings::Desk {
        pin_mode: String::new(), locked: false, click_through: false, no_activate: false,
        bounds: None, stow_enabled: false, stow_mode: String::new(), stow_auto_hide: false,
        stow_layer: String::new(), stow_on_edge: false, ..d.clone()
    };
    let appearance_changed = look(o) != look(n);
    if old.theme != new.theme || appearance_changed {
        app.recompute_theme();
    }
    if old.calendar.weeks_rows != new.calendar.weeks_rows || old.calendar.weeks_past != new.calendar.weeks_past || old.calendar.week_start != new.calendar.week_start {
        let today = app.today();
        app.desk.ui.weeks_start = crate::desk::vm::default_weeks_start(&app.doc, &today);
    }
    if old.calendar.view != new.calendar.view && new.calendar.view == "gantt" {
        let today = app.today();
        app.gantt_scroll_to(&today, 0.3);
    }
    app.desk_refresh();
    // The to-do column opens to the left: the window grows or shrinks, the calendar stays.
    let side = |s: &Settings| side_shown(s) && s.calendar.sidebar_mode == "left";
    if (side(old) != side(&new) || app.side_ext > 0 && appearance_changed) && window::hwnd(app.desk.window.window()).is_some() {
        apply_layout(app, false);
    }
    // Rows that follow their tasks need the grid's room; equal rows only the lanes.
    if old.calendar.fit_rows != new.calendar.fit_rows {
        app.desk_sync_capacity();
    }
    // The list view opens on today (所有 also lists what came before).
    let list = |c: &fluentcal_core::settings::Calendar| (c.view == "list").then(|| c.list_range.clone());
    if list(&new.calendar).is_some() && list(&old.calendar) != list(&new.calendar) {
        app.desk_list_scroll_today();
    }
    app.desk_side_watch();
    tray_refresh(app);
    if old.reminders != new.reminders || old.tasks != new.tasks {
        app.schedule_reminders();
    }
}

/// Layer, taskbar button, click-through, no-activate and acrylic from the settings.
pub fn apply_desk_platform(app: &mut App) {
    let d = &app.doc.settings.desk;
    let mode = PinMode::parse(&d.pin_mode);
    pd::set_mode(mode);
    pd::set_click_through(d.click_through);
    pd::set_no_activate(d.no_activate);
    pd::set_acrylic(d.acrylic);
    app.desk.window.window().with_winit_window(|w| {
        use slint::winit_030::winit::platform::windows::WindowExtWindows;
        w.set_skip_taskbar(mode != PinMode::Normal);
    });
    pd::refresh();
}

/// The to-do column is shown (the month and multi-week views have it).
pub fn side_shown(s: &Settings) -> bool {
    s.calendar.sidebar && s.calendar.view != "gantt" && s.calendar.view != "list"
}

/// The to-do column floats over the calendar, is open, and closes on a press outside it
/// (设置 › 日历 › 浮动待办栏的收起方式). Not while the calendar is being moved or lets the mouse
/// through: the column can't be used then either.
pub fn side_closes_outside(s: &Settings) -> bool {
    side_shown(s) && s.calendar.sidebar_mode == "float" && s.calendar.sidebar_close == "outside" && s.desk.locked && !s.desk.click_through
}

/// Physical px the window grows on its left for the to-do column (设置 › 日历 › 向左扩展窗口
/// only), on the screen `r` is on:
/// the column (desk.slint: 200px × the font scale) and its gap to the calendar.
fn side_ext(app: &App, mons: &[layout::Mon], r: layout::Rect) -> u32 {
    if !side_shown(&app.doc.settings) || app.doc.settings.calendar.sidebar_mode != "left" {
        return 0;
    }
    let scale = layout::monitor_at(mons, r).and_then(|i| mons.get(i)).map_or(1.0, |m| m.scale);
    ((200.0 * app.style.fs + app.style.cell_gap + 2.0) * scale).round() as u32
}

/// Where the desk window goes: home if its screen is there, else stay if reachable, else the
/// default place. `startup`: the window isn't placed yet.
pub fn apply_layout(app: &mut App, startup: bool) {
    let mons = screens::monitors();
    if mons.is_empty() {
        return; // not enumerated yet; the next display change runs this again
    }
    let home = app.store.setting("/desk/bounds").and_then(|v| Home::parse(&v));
    let hwnd = window::hwnd(app.desk.window.window());
    let current = if startup { None } else { hwnd.and_then(screens::window_rect) };
    // bounds is the calendar alone: the to-do column is added on its left
    let original = match &app.stowed {
        Some(stow::Stowed::Preview { home, .. }) => Some(*home),
        _ => current,
    };
    let current_cal = original.map(|c| layout::without_side(c, app.side_ext));
    let Some(cal) = layout::target(&mons, home.as_ref(), current_cal) else { return };
    let ext = side_ext(app, &mons, cal);
    let t = match layout::monitor_at(&mons, cal).and_then(|i| mons.get(i)).filter(|_| ext > 0) {
        Some(m) => layout::with_side(cal, ext, m.work),
        None => cal,
    };
    app.side_ext = t.w.saturating_sub(cal.w);
    // Sidebar and monitor changes resize the calendar at home and at the tab independently.
    let t = if let Some(stow::Stowed::Preview { home, shown, anchor, .. }) = &mut app.stowed {
        *home = t;
        *shown = anchor.preview_rect(&mons, t).unwrap_or(t);
        *shown
    } else { t };
    if Some(t) == current {
        return;
    }
    match hwnd.filter(|_| !startup) {
        Some(h) => screens::place(h, t),
        None => {
            // Not created yet: created off-screen with its size, so it never shows above other
            // windows before it is on the desktop layer; moved into place once pinned.
            let w = app.desk.window.window();
            w.set_position(slint::PhysicalPosition::new(-32000, -32000));
            w.set_size(slint::PhysicalSize::new(t.w, t.h));
        }
    }
}

/// The user put the calendar somewhere (end of a drag or resize, "显示在"): remember the
/// place and the screen it is on.
pub fn save_home(app: &mut App) {
    let Some(h) = window::hwnd(app.desk.window.window()) else { return };
    if !screens::is_visible(h) {
        return;
    }
    let Some(r) = screens::window_rect(h).filter(|r| r.x > -20000 && r.y > -20000 && r.w >= 100 && r.h >= 100) else { return };
    if !stow::accept_placement(app, r) { return; }
    let mons = screens::monitors();
    // what is remembered is the calendar alone, without the to-do column on its left
    let extension = side_ext(app, &mons, r).min(r.w.saturating_sub(100));
    let Some(home) = Home::from_user_rect(&mons, layout::without_side(r, extension)) else { return };
    app.side_ext = extension;
    fluentcal_core::store::patch_settings_silent(&app.store, serde_json::json!({ "desk": { "bounds": home } }));
}

/// "显示在": moves the calendar to screen `index`, keeping its corner and logical size.
pub fn move_to_screen(app: &mut App, index: usize) {
    if !desk_visible(app) || app.stowed.is_some() { show_desk(app); }
    let Some(h) = window::hwnd(app.desk.window.window()) else { return };
    let mons = screens::monitors();
    let (Some(to), Some(r)) = (mons.get(index), screens::window_rect(h)) else { return };
    let target = match layout::monitor_at(&mons, r).and_then(|i| mons.get(i)) {
        Some(from) => layout::moved(r, from, to),
        None => layout::default_rect(std::slice::from_ref(to)).unwrap_or(r),
    };
    screens::place(h, target);
    save_home(app);
}

/// The screen the calendar is on (index into `screens::monitors()`).
pub fn current_screen(app: &App) -> Option<usize> {
    let h = window::hwnd(app.desk.window.window())?;
    layout::monitor_at(&screens::monitors(), screens::window_rect(h)?)
}

pub fn desk_visible(app: &App) -> bool {
    window::hwnd(app.desk.window.window()).is_some_and(screens::is_visible)
}

pub fn hide_desk(app: &mut App) {
    app.desk_close_popups();
    if app.desk.window.hide().is_ok() {
        stow::clear(app);
        app.desk_side_watch();
        app.settings_refresh();
        tray_refresh(app);
    }
}

fn reveal_desk(app: &mut App, summon: bool) {
    if crate::startup::recreate_desk_if_gone(app, summon) {
        if app.desk.window.window().is_visible() {
            stow::clear(app);
            app.settings_refresh();
        }
        return;
    }
    let hidden = !desk_visible(app);
    if hidden {
        if app.desk.window.show().is_err() { return; }
        apply_desk_platform(app);
        app.desk_side_watch();
        app.settings_refresh();
    }
    stow::clear(app);
    if summon {
        raise_desk();
    }
    if hidden || summon { tray_refresh(app); }
}

pub fn show_desk(app: &mut App) {
    reveal_desk(app, false);
}

/// In front of everything with the keyboard; in desktop mode back to the desktop layer when
/// it loses the focus (0.2's summon).
pub fn summon_desk(app: &mut App) {
    reveal_desk(app, true);
}

pub(crate) fn raise_desk() {
    pd::summon();
    slint::Timer::single_shot(std::time::Duration::from_millis(400), pd::restore_if_not_foreground);
}

/// The hotkey: summon when hidden or in the background, else send it back (or hide it).
pub fn toggle_desk(app: &mut App) {
    if !(desk_visible(app) && pd::is_foreground()) {
        summon_desk(app);
        return;
    }
    match PinMode::current() {
        PinMode::Desktop if pd::is_summoned() => pd::dismiss(),
        PinMode::Desktop => summon_desk(app),
        _ => return hide_desk(app),
    }
    tray_refresh(app);
}
