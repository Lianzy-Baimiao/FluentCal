//! The restore button has its own window and position. It never becomes the calendar's home.
use crate::app::{run, App};
use crate::platform::{desk, msgwin, screens, tray, window};
use crate::{StowWindow, Theme};
use fluentcal_core::date::parts;
use fluentcal_core::i18n::tr;
use fluentcal_core::layout::{self, Mon, Rect};
use fluentcal_core::store::{patch_settings_silent, Store};
use serde::{Deserialize, Serialize};
use serde_json::json;
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, LogicalPosition, PhysicalPosition, PhysicalSize};
use std::{cell::Cell, rc::Rc, time::{Duration, Instant}};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetCapture, ReleaseCapture, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_SWAPBUTTON};

fn snap_distance(m: &Mon) -> i32 {
    (16.0 * m.scale).round() as i32
}

pub enum Stowed {
    Tray,
    Button { window: StowWindow, anchor: Anchor },
    Preview { anchor: Anchor, home: Rect, shown: Rect, timer: slint::Timer },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Edge { Left, Right, Top, Bottom }

fn button_size(m: &Mon, edge: Option<Edge>) -> (u32, u32) {
    let (width, height) = match edge {
        None => (46, 46),
        Some(Edge::Left | Edge::Right) => (24, 56),
        Some(Edge::Top | Edge::Bottom) => (56, 24),
    };
    let px = |n: i32| (f64::from(n) * m.scale).round() as u32;
    (px(width).min(m.work.w), px(height).min(m.work.h))
}

// The centre relative to the monitor's work area survives changes to DPI and taskbar size.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Anchor {
    monitor: String,
    x: f64,
    y: f64,
    edge: Option<Edge>,
}

impl Anchor {
    fn at(m: &Mon, x: i32, y: i32, edge: Option<Edge>) -> Self {
        Self {
            monitor: m.name.clone(),
            x: (f64::from(x - m.work.x) / f64::from(m.work.w.max(1))).clamp(0.0, 1.0),
            y: (f64::from(y - m.work.y) / f64::from(m.work.h.max(1))).clamp(0.0, 1.0),
            edge,
        }
    }

    fn rect(&self, m: &Mon) -> Rect {
        let (w, h) = button_size(m, self.edge);
        self.aligned(m.work, w, h)
    }

    fn screen<'a>(&self, mons: &'a [Mon]) -> Option<&'a Mon> {
        mons.iter().find(|m| m.name == self.monitor).or_else(|| mons.iter().find(|m| m.primary)).or(mons.first())
    }

    pub(super) fn preview_rect(&self, mons: &[Mon], home: Rect) -> Option<Rect> {
        let to = self.screen(mons)?;
        let size = layout::moved(home, monitor(mons, home).unwrap_or(to), to);
        Some(self.aligned(to.work, size.w, size.h))
    }

    // The expanded calendar covers the tab, including when a corner clamps its centre.
    fn aligned(&self, work: Rect, w: u32, h: u32) -> Rect {
        let max_x = work.x + (work.w - w) as i32;
        let max_y = work.y + (work.h - h) as i32;
        let x = work.x + (self.x.clamp(0.0, 1.0) * f64::from(work.w)).round() as i32 - w as i32 / 2;
        let y = work.y + (self.y.clamp(0.0, 1.0) * f64::from(work.h)).round() as i32 - h as i32 / 2;
        let mut r = Rect { x: x.clamp(work.x, max_x), y: y.clamp(work.y, max_y), w, h };
        match self.edge {
            Some(Edge::Left) => r.x = work.x,
            Some(Edge::Right) => r.x = max_x,
            Some(Edge::Top) => r.y = work.y,
            Some(Edge::Bottom) => r.y = max_y,
            None => {}
        }
        r
    }

    fn save(&self, store: &Store) {
        let key = if self.edge.is_some() { "edge" } else { "floating" };
        patch_settings_silent(store, json!({"desk": {"stowPositions": {key: self}}}));
    }
}

fn monitor(mons: &[Mon], r: Rect) -> Option<&Mon> {
    if let Some(i) = layout::monitor_at(mons, r) { return Some(&mons[i]); }
    // A drag by the title bar can put the centre beyond the bottom or side of a screen.
    mons.iter().filter_map(|m| {
        let s = m.rect;
        let w = (r.x + r.w as i32).min(s.x + s.w as i32) - r.x.max(s.x);
        let h = (r.y + r.h as i32).min(s.y + s.h as i32) - r.y.max(s.y);
        (w > 0 && h > 0).then(|| (i64::from(w) * i64::from(h), m))
    }).max_by_key(|(area, _)| *area).map(|(_, m)| m)
}

// Signed gaps to the four edges. Require actual travel towards the edge on auto-collapse,
// so dragging along a side (or cancelling with Esc) doesn't tuck the calendar away.
fn edges(r: Rect, work: Rect) -> [(Edge, i32); 4] {
    [
        (Edge::Left, r.x - work.x),
        (Edge::Right, work.x + work.w as i32 - r.x - r.w as i32),
        (Edge::Top, r.y - work.y),
        (Edge::Bottom, work.y + work.h as i32 - r.y - r.h as i32),
    ]
}

fn dragged_anchor(m: &Mon, before: Rect, after: Rect) -> Option<Anchor> {
    let threshold = snap_distance(m);
    let travel = (4.0 * m.scale).round() as i32;
    let (edge, _) = edges(after, m.work).into_iter().zip(edges(before, m.work))
        .filter(|((_, gap), (_, start))| *gap <= threshold && start - gap >= travel)
        .map(|(end, _)| end).min_by_key(|(_, gap)| *gap)?;
    Some(Anchor::at(m, after.x + after.w as i32 / 2, after.y + after.h as i32 / 2, Some(edge)))
}

fn anchor_for(m: &Mon, r: Rect, docked: bool) -> Anchor {
    let gaps = edges(r, m.work);
    let edge = docked.then(|| gaps.into_iter().min_by_key(|(_, gap)| *gap).unwrap().0);
    let mut anchor = Anchor::at(m, r.x + r.w as i32 / 2, r.y + r.h as i32 / 2, edge);
    if docked { return anchor; }
    // Floating icons keep their shape and remember which axes were snapped, even after a DPI change.
    let threshold = snap_distance(m);
    for (side, gap) in gaps {
        if gap > threshold { continue; }
        match side {
            Edge::Left => anchor.x = 0.0,
            Edge::Right => anchor.x = 1.0,
            Edge::Top => anchor.y = 0.0,
            Edge::Bottom => anchor.y = 1.0,
        }
    }
    anchor
}

fn place_rect(w: &StowWindow, r: Rect, edge: Option<Edge>) {
    w.set_edge(match edge {
        Some(Edge::Left) => "left", Some(Edge::Right) => "right",
        Some(Edge::Top) => "top", Some(Edge::Bottom) => "bottom", None => "",
    }.into());
    if let Some(h) = window::hwnd(w.window()) {
        if screens::window_rect(h) != Some(r) { screens::place(h, r); }
    } else {
        w.window().set_position(PhysicalPosition::new(r.x, r.y));
        w.window().set_size(PhysicalSize::new(r.w, r.h));
    }
}

fn place(w: &StowWindow, anchor: &Anchor, m: &Mon) {
    place_rect(w, anchor.rect(m), anchor.edge);
}

pub(super) fn reposition(app: &App) {
    let Some(Stowed::Button { window, anchor }) = &app.stowed else { return };
    if window.get_moving() { return; }
    let mons = screens::monitors();
    if let Some(m) = anchor.screen(&mons) {
        place(window, anchor, m);
    }
}

// Keep the original grab point in logical pixels. The pointer can cross monitors or leave
// the button as it snaps, so accumulating mouse deltas relative to the moving HWND drifts.
struct Drag {
    grab: LogicalPosition,
    start: PhysicalPosition,
    threshold: i32,
    mouse: bool,
    edge: Option<Edge>,
    monitors: Vec<Mon>,
}

fn screen_point(w: &StowWindow, local: LogicalPosition) -> PhysicalPosition {
    let origin = w.window().position();
    let scale = w.window().scale_factor();
    PhysicalPosition::new(origin.x + (local.x * scale).round() as i32, origin.y + (local.y * scale).round() as i32)
}

fn cursor() -> Option<PhysicalPosition> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p).ok()? };
    Some(PhysicalPosition::new(p.x, p.y))
}

fn contains(r: Rect, p: PhysicalPosition) -> bool {
    (0..r.w as i32).contains(&(p.x - r.x)) && (0..r.h as i32).contains(&(p.y - r.y))
}

impl Drag {
    fn target(&self, p: PhysicalPosition) -> Option<(&Mon, Rect)> {
        let point = Rect { x: p.x, y: p.y, w: 1, h: 1 };
        let m = &self.monitors[layout::monitor_at(&self.monitors, point)?];
        let (w, h) = button_size(m, self.edge);
        let r = Rect {
            x: p.x - (f64::from(self.grab.x) * m.scale).round() as i32,
            y: p.y - (f64::from(self.grab.y) * m.scale).round() as i32,
            w, h,
        };
        Some((m, r))
    }

    fn update(&mut self, w: &StowWindow, local: LogicalPosition, release: bool) {
        let p = if self.mouse {
            let Some(p) = cursor() else {
                if release {
                    w.set_moving(false);
                    run(|app| reposition(app));
                }
                return;
            };
            p
        } else {
            screen_point(w, local)
        };
        let moved = w.get_moving() || (p.x - self.start.x).abs().max((p.y - self.start.y).abs()) >= self.threshold;
        w.set_moving(moved && !release);
        if !moved {
            if release {
                let size = w.window().size();
                let origin = w.window().position();
                if (0..size.width as i32).contains(&(p.x - origin.x)) && (0..size.height as i32).contains(&(p.y - origin.y)) {
                    w.invoke_restore();
                }
            }
            return;
        }
        if release { self.monitors = screens::monitors(); }
        let Some((m, r)) = self.target(p) else {
            if release { run(|app| reposition(app)); }
            return;
        };
        // While crossing the desktop the tab keeps its original shape. Only rotate it when
        // snapping, and compute the final edge from the unsnapped rectangle, even in corners.
        if !release && edges(r, m.work).iter().all(|(_, gap)| *gap > snap_distance(m)) {
            place_rect(w, r, self.edge);
            return;
        }
        let target = anchor_for(m, r, self.edge.is_some());
        place(w, &target, m);
        if release {
            let weak = w.as_weak();
            run(move |app| {
                let Some(Stowed::Button { window, anchor }) = &mut app.stowed else { return };
                let Some(source) = weak.upgrade() else { return };
                if !std::ptr::eq(source.window(), window.window()) { return; }
                *anchor = target;
                anchor.save(&app.store);
            });
        }
    }
}

// A non-activating tool window can miss mouse events outside its bounds. Poll only while
// pressed, and complete the same Slint gesture if Windows delivered the release elsewhere.
fn poll_mouse(w: &StowWindow) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let Some(h) = window::hwnd(w.window()) else { return };
    let key = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 { VK_RBUTTON } else { VK_LBUTTON };
    if unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0 {
        w.invoke_drag_move(0.0, 0.0, false);
    } else {
        if unsafe { GetCapture() } == h { let _ = unsafe { ReleaseCapture() }; }
        w.window().dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::default(), button: PointerEventButton::Left,
        });
    }
}

fn context_menu() {
    let Some(h) = msgwin::hwnd() else { return };
    let command = |id: &str, title: &str| tray::Item::Command { id: id.into(), title: title.into() };
    let items = [command("restore", tr("展开日历")), command("new", tr("新建任务…")),
        command("settings", tr("设置…")), tray::Item::Separator, command("hide", tr("隐藏日历"))];
    if let Some(id) = tray::track(h, &items) {
        run(move |app| match id.as_str() {
            "restore" => super::summon_desk(app),
            "hide" => super::hide_desk(app),
            _ => super::tray::on_tray(app, tray::TrayEvent::Command(id)),
        });
    }
}

fn wire(w: &StowWindow) {
    // No resize handles on the small restore button, including when a captured pointer
    // just left its bounds. Windows must never begin a system move or resize here.
    let mut styled = false;
    let weak = w.as_weak();
    w.window().on_winit_window_event(move |native, _| {
        if !styled {
            if let Some(h) = window::hwnd(native) {
                native.with_winit_window(|win| win.set_resizable(false));
                if let Some(button) = weak.upgrade() {
                    desk::set_stow_layer(h, button.get_topmost());
                }
                styled = true;
            }
        }
        slint::winit_030::EventResult::Propagate
    });
    w.on_restore(|| run(super::summon_desk));
    let weak = w.as_weak();
    w.on_hover_open(move || {
        let Some(source) = weak.upgrade() else { return };
        run(move |app| preview(app, &source));
    });
    // A system title-bar drag would open the Windows Snap Layouts drop zone.
    let drag = Rc::new(Cell::new(None));
    let begin = drag.clone();
    let weak = w.as_weak();
    w.on_begin_move(move |x, y| {
        let Some(w) = weak.upgrade() else { return false };
        let grab = LogicalPosition::new(x, y);
        let mouse = window::hwnd(w.window()).is_some_and(|h| unsafe { GetCapture() } == h);
        let edge = crate::app::with(|app| match &app.stowed {
            Some(Stowed::Button { anchor, .. }) => anchor.edge,
            _ => None,
        }).flatten();
        w.set_moving(false);
        begin.set(Some(Drag {
            grab, start: screen_point(&w, grab), mouse, edge,
            threshold: (4.0 * w.window().scale_factor()).round() as i32,
            monitors: screens::monitors(),
        }));
        mouse
    });
    let active = drag.clone();
    let weak = w.as_weak();
    w.on_drag_move(move |x, y, release| {
        let (Some(w), Some(mut state)) = (weak.upgrade(), active.take()) else { return };
        state.update(&w, LogicalPosition::new(x, y), release);
        if !release { active.set(Some(state)); }
    });
    let weak = w.as_weak();
    w.on_poll_mouse(move || {
        if let Some(w) = weak.upgrade() { poll_mouse(&w); }
    });
    let weak = w.as_weak();
    w.on_cancel_move(move || {
        if drag.take().is_some() {
            if let Some(w) = weak.upgrade() { w.set_moving(false); }
            run(|app| reposition(app));
        }
    });
    w.on_context_menu(context_menu);
    w.window().on_close_requested(|| {
        run(super::hide_desk);
        slint::CloseRequestResponse::KeepWindowShown
    });
}

fn update_face(app: &App, w: &StowWindow) {
    let theme = w.global::<Theme>();
    theme.set_c(crate::theme::palette(&app.tokens));
    theme.set_reduce_motion(app.doc.settings.theme.reduce_motion);
    if !crate::fonts::is_win11() {
        theme.set_font_icon("Segoe MDL2 Assets".into());
        theme.set_font_ui("Segoe UI".into());
        theme.set_font_display("Segoe UI".into());
    }
    w.set_day(parts(&app.today()).2 as i32);
}

pub(crate) fn refresh_face(app: &App) {
    if let Some(Stowed::Button { window, .. }) = &app.stowed { update_face(app, window); }
}

pub(super) fn clear(app: &mut App) {
    match app.stowed.take() {
        Some(Stowed::Button { window, .. }) => { let _ = window.hide(); }
        Some(Stowed::Preview { home, .. }) => {
            desk::set_preview(false);
            if let Some(h) = window::hwnd(app.desk.window.window()) { screens::place(h, home); }
        }
        _ => {}
    }
}

fn auto_hide(app: &App, anchor: &Anchor) -> bool {
    let d = &app.doc.settings.desk;
    d.stow_enabled && d.stow_mode == "edge" && d.stow_auto_hide && anchor.edge.is_some()
}

pub(super) fn update_auto_hide(app: &mut App) {
    match &app.stowed {
        Some(Stowed::Button { window, anchor }) => window.set_auto_hide(auto_hide(app, anchor)),
        Some(Stowed::Preview { .. }) => clear(app),
        _ => {}
    }
}

// A hover is temporary. Keep the original window rectangle out of the settings, just
// like the tab's position, and leave keyboard focus with the current application.
fn preview(app: &mut App, source: &StowWindow) {
    let Some(Stowed::Button { window, anchor }) = &app.stowed else { return };
    if !std::ptr::eq(source.window(), window.window()) || !auto_hide(app, anchor) || window.get_moving() { return; }
    if desk::installed_window_gone() {
        super::show_desk(app);
        return;
    }
    let Some(h) = window::hwnd(app.desk.window.window()) else { return };
    let Some(home) = screens::window_rect(h) else { return };
    let Some(shown) = anchor.preview_rect(&screens::monitors(), home) else { return };
    screens::place(h, shown);
    desk::set_preview(true);
    if app.desk.window.show().is_err() || window.hide().is_err() {
        let _ = app.desk.window.hide();
        desk::set_preview(false);
        screens::place(h, home);
        return;
    }
    let timer = slint::Timer::default();
    let mut outside_since = None;
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(75), move || {
        crate::app::with(|app| {
            if collapse_due(&mut outside_since, keep_preview(app), Instant::now()) {
                collapse(app);
            }
        });
    });
    app.stowed = Some(Stowed::Preview { anchor: anchor.clone(), home, shown, timer });
    super::apply_desk_platform(app);
    app.desk_side_watch();
    app.settings_refresh();
    super::tray_refresh(app);
}

fn collapse_due(outside_since: &mut Option<Instant>, keep_open: bool, now: Instant) -> bool {
    if keep_open {
        *outside_since = None;
        return false;
    }
    now.duration_since(*outside_since.get_or_insert(now)) >= Duration::from_millis(300)
}

fn keep_preview(app: &App) -> bool {
    let d = &app.desk;
    if d.window.get_keep_expanded() || app.editor.is_some() || d.drag.is_some() || d.side_drag.is_some()
        || app.gantt_dragging() || d.gantt.split.is_some() {
        return true;
    }
    let Some(h) = window::hwnd(d.window.window()) else { return false };
    if unsafe { GetCapture() } == h { return true; }
    screens::window_rect(h).zip(cursor()).is_some_and(|(r, p)| contains(r, p))
}

/// Ignore an empty or cancelled drag over the preview. Only a new placement replaces home.
pub(super) fn accept_placement(app: &mut App, r: Rect) -> bool {
    if let Some(Stowed::Preview { shown, .. }) = &app.stowed {
        if *shown == r { return false; }
        app.stowed = None;
        desk::set_preview(false);
    }
    true
}

fn show_button(app: &mut App, anchor: Anchor, m: &Mon) -> bool {
    window::next(window::Kind::Stow);
    let Ok(w) = StowWindow::new() else { return false };
    w.set_topmost(app.doc.settings.desk.stow_layer == "top");
    w.set_auto_hide(auto_hide(app, &anchor));
    w.set_wait_for_exit(w.get_auto_hide() && cursor().is_some_and(|p| contains(anchor.rect(m), p)));
    wire(&w);
    update_face(app, &w);
    place(&w, &anchor, m);
    if w.show().is_err() { return false; }
    if let Some(h) = window::hwnd(w.window()) {
        desk::set_stow_layer(h, w.get_topmost());
    }
    let desk_window_exists = window::hwnd(app.desk.window.window())
        .map_or(true, |h| unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(h)).as_bool() });
    if desk_window_exists && app.desk.window.hide().is_err() {
        let _ = w.hide();
        return false;
    }
    clear(app);
    app.stowed = Some(Stowed::Button { window: w, anchor });
    app.desk_close_popups();
    app.desk_side_watch();
    app.settings_refresh();
    super::tray_refresh(app);
    true
}

/// Applies a layer change while a restore button is visible, keeping its screen anchor intact.
pub(super) fn update_layer(app: &App) {
    let Some(Stowed::Button { window, .. }) = &app.stowed else { return };
    let topmost = app.doc.settings.desk.stow_layer == "top";
    window.set_topmost(topmost);
    if let Some(h) = window::hwnd(window.window()) {
        desk::set_stow_layer(h, topmost);
    }
}

/// Rebinds an existing button to Progman after Explorer recreates the desktop.
pub(crate) fn repair_layer(app: &mut App) {
    let Some(Stowed::Button { window, anchor }) = &app.stowed else { return };
    if let Some(h) = window::hwnd(window.window()).filter(|h| unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(*h)).as_bool() }) {
        desk::repair_stow_layer(h, window.get_topmost());
        return;
    }
    let anchor = anchor.clone();
    let monitors = screens::monitors();
    if let Some(monitor) = anchor.screen(&monitors) {
        show_button(app, anchor, monitor);
    }
}

pub fn collapse(app: &mut App) {
    if !app.doc.settings.desk.stow_enabled { return; }
    let mode = app.doc.settings.desk.stow_mode.as_str();
    if mode == "tray" {
        super::hide_desk(app);
        if !app.desk.window.window().is_visible() { app.stowed = Some(Stowed::Tray); }
        return;
    }
    let mons = screens::monitors();
    let Some(r) = window::hwnd(app.desk.window.window()).and_then(screens::window_rect)
        .or_else(|| layout::default_rect(&mons)) else { return };
    let Some(m) = monitor(&mons, r).or_else(|| mons.iter().find(|m| m.primary)).or(mons.first()) else { return };
    let docked = mode == "edge";
    let saved = match &app.stowed {
        Some(Stowed::Preview { anchor, .. }) if docked => Some(anchor.clone()),
        _ => app.store.setting(&format!("/desk/stowPositions/{mode}"))
            .and_then(|v| serde_json::from_value::<Anchor>(v).ok())
            .filter(|a| a.edge.is_some() == docked && mons.iter().any(|s| s.name == a.monitor)),
    };
    let anchor = saved.unwrap_or_else(|| {
        if docked { return anchor_for(m, r, true); }
        let inset = (36.0 * m.scale).round() as i32;
        Anchor::at(m, r.x + r.w as i32 - inset, r.y + inset, None)
    });
    let screen = mons.iter().find(|s| s.name == anchor.monitor).unwrap_or(m);
    show_button(app, anchor, screen);
}

/// Consume a completed move before save_home, restoring the original rectangle while hidden.
pub(super) fn try_edge(app: &mut App, before: Rect) -> bool {
    let d = &app.doc.settings.desk;
    if !d.stow_enabled || !d.stow_on_edge || d.locked || d.click_through || !super::desk_visible(app) { return false; }
    let Some(h) = window::hwnd(app.desk.window.window()) else { return false };
    let Some(after) = screens::window_rect(h) else { return false };
    let mons = screens::monitors();
    let Some(m) = monitor(&mons, after) else { return false };
    let Some(anchor) = dragged_anchor(m, before, after) else { return false };
    let previewing = matches!(app.stowed, Some(Stowed::Preview { .. }));
    if !show_button(app, anchor.clone(), m) { return false; }
    if !previewing { screens::place(h, before); }
    anchor.save(&app.store);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Mon {
        let rect = Rect { x: -1920, y: -200, w: 1920, h: 1080 };
        Mon { name: "second".into(), rect, work: Rect { x: -1860, w: 1860, h: 1020, ..rect }, scale: 1.5, primary: false }
    }

    #[test]
    fn stow_preview_covers_each_tab_and_keeps_size_in_logical_pixels() {
        let primary = Rect { x: 0, y: 0, w: 1920, h: 1080 };
        let mons = [Mon { name: "first".into(), rect: primary, work: primary, primary: true, scale: 1.0 }, screen()];
        let m = &mons[1];
        let home = Rect { x: 100, y: 60, w: 600, h: 450 };
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            for (x, y) in [(-1860, -200), (-1000, 300), (0, 820)] {
                let a = Anchor::at(m, x, y, Some(edge));
                let r = a.preview_rect(&mons, home).unwrap();
                let tab = a.rect(m);
                assert_eq!((r.w, r.h), (900, 675));
                assert!(edges(r, m.work).iter().all(|(_, gap)| *gap >= 0));
                assert!(contains(r, PhysicalPosition::new(tab.x, tab.y)));
                assert!(contains(r, PhysicalPosition::new(tab.x + tab.w as i32 - 1, tab.y + tab.h as i32 - 1)));
                assert_eq!(a.preview_rect(&mons, primary), Some(m.work));
            }
        }
    }

    #[test]
    fn stow_preview_reentry_cancels_the_pending_close() {
        let start = Instant::now();
        let mut outside = None;
        let mut due = |ms, keep| collapse_due(&mut outside, keep, start + Duration::from_millis(ms));
        assert!(!due(0, false));
        assert!(!due(250, true));
        assert!(!due(400, false));
        assert!(!due(699, false));
        assert!(due(700, false));
    }

    #[test]
    fn floating_icon_snaps_at_sixteen_logical_pixels_and_releases_outside() {
        let m = screen(); // 150%, with a left and bottom work-area inset
        let r = Rect { x: -900, y: 150, w: 69, h: 69 };
        for (near, snapped, away) in [
            (Rect { x: -1836, ..r }, Rect { x: -1860, ..r }, Rect { x: -1835, ..r }),
            (Rect { x: -93, ..r }, Rect { x: -69, ..r }, Rect { x: -94, ..r }),
            (Rect { y: -176, ..r }, Rect { y: -200, ..r }, Rect { y: -175, ..r }),
            (Rect { y: 727, ..r }, Rect { y: 751, ..r }, Rect { y: 726, ..r }),
        ] {
            let anchor = anchor_for(&m, near, false);
            assert_eq!(anchor.edge, None);
            assert_eq!(anchor.rect(&m), snapped);
            assert_eq!(anchor_for(&m, away, false).rect(&m), away);
        }
        let corner = anchor_for(&m, Rect { x: -80, y: 738, ..r }, false);
        let restored: Anchor = serde_json::from_value(json!(corner)).unwrap();
        let changed = Mon { scale: 1.0, work: Rect { x: 0, y: 0, w: 1920, h: 1080 }, ..m };
        assert_eq!(restored.rect(&changed), Rect { x: 1874, y: 1034, w: 46, h: 46 });
    }

    #[test]
    fn crossing_a_monitor_seam_uses_the_pointer_screen_and_scales_the_grab_offset() {
        let primary = Rect { x: 0, y: 0, w: 1920, h: 1080 };
        let drag = Drag {
            grab: LogicalPosition::new(10.0, 14.0), start: PhysicalPosition::new(110, 214),
            threshold: 4, mouse: true, edge: None,
            monitors: vec![Mon { name: "first".into(), rect: primary, work: primary, primary: true, scale: 1.0 }, screen()],
        };
        let (m, r) = drag.target(PhysicalPosition::new(-1, 214)).unwrap();
        assert_eq!(m.name, "second");
        assert_eq!(r, Rect { x: -16, y: 193, w: 69, h: 69 });
        assert_eq!(anchor_for(m, r, false).rect(m).x, -69);
        let (m, r) = drag.target(PhysicalPosition::new(0, 214)).unwrap();
        assert_eq!(m.name, "first");
        assert_eq!(r, Rect { x: -10, y: 200, w: 46, h: 46 });
        assert_eq!(anchor_for(m, r, false).rect(m).x, 0);
        assert!(drag.target(PhysicalPosition::new(0, -50)).is_none());
    }

    #[test]
    fn tabs_stay_inside_work_area_on_each_edge_at_mixed_dpi() {
        let m = screen();
        let before = Rect { x: -1200, y: 40, w: 600, h: 450 };
        for (after, edge, expected) in [
            (Rect { x: -1836, ..before }, Edge::Left, Rect { x: -1860, y: 223, w: 36, h: 84 }),
            (Rect { x: -590, ..before }, Edge::Right, Rect { x: -36, y: 223, w: 36, h: 84 }),
            (Rect { y: -205, ..before }, Edge::Top, Rect { x: -942, y: -200, w: 84, h: 36 }),
            (Rect { y: 370, ..before }, Edge::Bottom, Rect { x: -942, y: 784, w: 84, h: 36 }),
        ] {
            let anchor = dragged_anchor(&m, before, after).unwrap();
            assert_eq!(anchor.edge, Some(edge));
            assert_eq!(anchor.rect(&m), expected);
        }
        assert!(dragged_anchor(&m, before, Rect { x: -1835, ..before }).is_none());
        let on_edge = Rect { x: -1860, ..before };
        assert!(dragged_anchor(&m, on_edge, on_edge).is_none());
        assert!(dragged_anchor(&m, on_edge, Rect { y: 100, ..on_edge }).is_none());
        assert!(dragged_anchor(&m, on_edge, Rect { x: -1850, ..on_edge }).is_none());
    }

    #[test]
    fn drag_past_the_last_screen_still_uses_the_visible_part() {
        let second = screen();
        let primary = Rect { x: 0, y: 0, w: 1920, h: 1080 };
        let mons = [Mon { name: "first".into(), rect: primary, work: primary, primary: true, scale: 1.0 }, second];
        let before = Rect { x: -1000, y: 20, w: 760, h: 560 };
        let after = Rect { y: 760, ..before };
        let m = monitor(&mons, after).unwrap();
        assert_eq!(m.name, "second");
        assert_eq!(dragged_anchor(m, before, after).unwrap().edge, Some(Edge::Bottom));
        let across = Rect { x: -100, ..before };
        let m = monitor(&mons, across).unwrap();
        assert_eq!(m.name, "first");
        assert!(dragged_anchor(m, before, across).is_none());
        assert!(monitor(&mons, Rect { y: 1200, ..before }).is_none());
    }

    #[test]
    fn icon_clamps_after_screen_changes_and_does_not_accumulate_rounding() {
        let m = screen();
        let anchor = Anchor::at(&m, 0, 820, None);
        assert_eq!(anchor.rect(&m), Rect { x: -69, y: 751, w: 69, h: 69 });
        let small = Mon { scale: 1.0, work: Rect { x: 10, y: 20, w: 800, h: 600 }, ..m.clone() };
        assert_eq!(anchor.rect(&small), Rect { x: 764, y: 574, w: 46, h: 46 });
        let dock = anchor_for(&m, Rect { x: -1859, y: 223, w: 36, h: 84 }, true);
        let saved: Anchor = serde_json::from_value(json!(dock)).unwrap();
        assert_eq!(saved.rect(&m), dock.rect(&m));
        assert_eq!(saved.rect(&small).x, small.work.x);
        assert_eq!(anchor_for(&m, dock.rect(&m), true).rect(&m), dock.rect(&m));
    }
}
