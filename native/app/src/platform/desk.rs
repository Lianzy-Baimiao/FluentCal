//! Pinning the desk window to the Windows desktop (0.2's desktop.rs, without Tauri).
//!
//! Windows 11 24H2 renders the desktop (Progman) through DirectComposition, so re-parenting a
//! window into Progman/WorkerW no longer draws anything. The desk window stays a top-level
//! WS_EX_TOOLWINDOW whose owner is Progman: owned windows always sit above their owner, so the
//! calendar survives "Show desktop", and a subclass keeps it just above the desktop on z-order
//! changes so clicking it never lifts it above other apps.

use super::placement::{AcrylicState, UserPlacement};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU8, Ordering};
use std::sync::OnceLock;
use windows::core::{s, w, BOOL, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum PinMode {
    /// On the desktop layer: below all windows, survives Show Desktop, not in taskbar/Alt+Tab.
    Desktop = 0,
    /// Always on top, not in taskbar.
    Top = 1,
    /// Ordinary window with a taskbar button.
    Normal = 2,
}

impl PinMode {
    pub fn parse(s: &str) -> Self {
        match s {
            "top" => Self::Top,
            "normal" => Self::Normal,
            _ => Self::Desktop,
        }
    }

    pub fn current() -> Self {
        match MODE.load(Ordering::Relaxed) {
            1 => Self::Top,
            2 => Self::Normal,
            _ => Self::Desktop,
        }
    }
}

/// What the desk window's subclass reports to the app (handled on a later event-loop turn).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeskEvent {
    /// Back from sleep.
    Resumed,
    /// System theme, accent or colours changed.
    Theme,
    /// A screen was added, removed or rearranged (sent twice: 1 s and 4 s later).
    DisplayChanged,
    /// End of a move or resize by the user: the new home.
    MovedByUser(u64, Option<fluentcal_core::layout::Rect>),
    /// The window moved or changed size (any cause).
    Moved,
    DpiChanged,
    /// Explorer restarted and Progman is back: re-apply the layer.
    Reattach,
    /// The desk lost the keyboard after a summon or typing.
    Deactivated,
}

static MODE: AtomicU8 = AtomicU8::new(0);
thread_local! {
    static PLACEMENT: RefCell<UserPlacement> = RefCell::default();
    static ACRYLIC: RefCell<AcrylicState> = RefCell::default();
}

pub(crate) fn display_layout_due() -> bool {
    PLACEMENT.with_borrow_mut(UserPlacement::display_due)
}

pub(crate) fn finish_user_placement(generation: u64) -> Option<bool> {
    PLACEMENT.with_borrow_mut(|placement| placement.finish(generation))
}

/// True while Windows is inside the desk window's native move/resize modal loop
/// (`WM_ENTERSIZEMOVE` .. `WM_EXITSIZEMOVE`).
pub(crate) fn in_size_move() -> bool {
    PLACEMENT.with_borrow(UserPlacement::in_size_move)
}

static CLICK_THROUGH: AtomicBool = AtomicBool::new(false);
/// Temporarily raised by the hotkey/tray; dropped back to the desktop layer on deactivation.
static SUMMONED: AtomicBool = AtomicBool::new(false);
/// An edge tab raised the calendar without requesting keyboard focus.
static PREVIEW: AtomicBool = AtomicBool::new(false);
/// The user is typing in the calendar (see `activate_for_keyboard`); cleared on deactivation.
static KEYBOARD: AtomicBool = AtomicBool::new(false);
/// Setting desk.noActivate.
static NO_ACTIVATE: AtomicBool = AtomicBool::new(true);
static DESK: AtomicIsize = AtomicIsize::new(0);
static MSG_TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static ON_EVENT: OnceLock<Box<dyn Fn(DeskEvent) + Send + Sync>> = OnceLock::new();
/// Window that was in front before the hotkey summoned the calendar.
static PREV_FOREGROUND: AtomicIsize = AtomicIsize::new(0);
/// Presses on the desk window are reported (`watch_presses`).
static PRESS_WATCH: AtomicBool = AtomicBool::new(false);
static ON_PRESS: OnceLock<Box<dyn Fn(i32, i32) + Send + Sync>> = OnceLock::new();

const SUBCLASS_ID: usize = 0xFC01;
const STOW_SUBCLASS_ID: usize = 0xFC02;
const DESTROYED: isize = -1;
const WM_APP_RESTORE_LAYER: u32 = WM_APP + 1;
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

pub fn desk_hwnd() -> Option<HWND> {
    let v = DESK.load(Ordering::Relaxed);
    (v != 0 && v != DESTROYED).then_some(HWND(v as *mut _))
}

fn progman() -> Option<HWND> {
    unsafe { FindWindowW(w!("Progman"), PCWSTR::null()).ok().filter(|h| !h.is_invalid()) }
}

fn emit(e: DeskEvent) {
    if let Some(f) = ON_EVENT.get() {
        f(e);
    }
}

/// Sets the handler for desk events (once). It is called on the UI thread inside the window
/// procedure or from helper threads: post the work to the event loop, don't do it inline.
pub fn on_event(f: impl Fn(DeskEvent) + Send + Sync + 'static) {
    let _ = ON_EVENT.set(Box::new(f));
}

/// Sets the handler for mouse presses on the desk window (once): where, in client px. It is
/// called on the UI thread inside the window procedure, before the window itself gets the
/// press, and only while `watch_presses` is on.
pub fn on_press(f: impl Fn(i32, i32) + Send + Sync + 'static) {
    let _ = ON_PRESS.set(Box::new(f));
}

pub fn watch_presses(on: bool) {
    PRESS_WATCH.store(on, Ordering::Relaxed);
}

/// Subclasses the desk window. Call once per window, on the main thread.
pub fn install(hwnd: HWND) {
    PLACEMENT.with_borrow_mut(UserPlacement::reset);
    ACRYLIC.with_borrow_mut(AcrylicState::reset_gesture);
    DESK.store(hwnd.0 as isize, Ordering::Relaxed);
    unsafe {
        MSG_TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        let _ = SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, 0);
    }
}

/// The window is gone (recreated after an Explorer restart, or quitting).
pub fn uninstall() {
    PREVIEW.store(false, Ordering::Relaxed);
    PLACEMENT.with_borrow_mut(UserPlacement::reset);
    ACRYLIC.with_borrow_mut(AcrylicState::reset_gesture);
    DESK.store(0, Ordering::Relaxed);
}

pub(crate) fn installed_window_gone() -> bool {
    match DESK.load(Ordering::Relaxed) {
        0 => false,
        DESTROYED => true,
        handle => unsafe { !IsWindow(Some(HWND(handle as *mut _))).as_bool() },
    }
}

unsafe fn desktop_insert_after(hwnd: HWND) -> HWND {
    let Ok(owner) = GetWindow(hwnd, GW_OWNER) else { return HWND_BOTTOM };
    let topmost = |window| GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
    match GetWindow(owner, GW_HWNDPREV) {
        Ok(previous) if previous == hwnd => HWND_BOTTOM,
        Ok(previous) if !topmost(previous) => previous,
        _ if topmost(hwnd) => HWND_NOTOPMOST,
        _ => HWND_TOP,
    }
}

// The restore button has its own layer, independent of the calendar's mode and hotkey.
fn stow_style(ex: u32, topmost: bool) -> u32 {
    let ex = (ex | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) & !WS_EX_APPWINDOW.0;
    if topmost { ex | WS_EX_TOPMOST.0 } else { ex & !WS_EX_TOPMOST.0 }
}

unsafe extern "system" fn stow_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, data: usize) -> LRESULT {
    let topmost = data != 0;
    match msg {
        WM_STYLECHANGING if wp.0 as i32 == GWL_EXSTYLE.0 => {
            let style = &mut *(lp.0 as *mut STYLESTRUCT);
            style.styleNew = stow_style(style.styleNew, topmost);
        }
        WM_WINDOWPOSCHANGING => {
            let pos = &mut *(lp.0 as *mut WINDOWPOS);
            if !pos.flags.contains(SWP_NOZORDER) {
                pos.hwndInsertAfter = if topmost { HWND_TOPMOST } else { desktop_insert_after(hwnd) };
                pos.flags |= SWP_NOOWNERZORDER;
            }
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

pub(crate) fn set_stow_layer(hwnd: HWND, topmost: bool) {
    unsafe {
        // Reusing this subclass ID updates the per-window flag on a live settings change.
        let _ = SetWindowSubclass(hwnd, Some(stow_proc), STOW_SUBCLASS_ID, topmost as usize);
        let owner = if topmost { HWND::default() } else { progman().unwrap_or_default() };
        SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner.0 as isize);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, stow_style(ex, topmost) as isize);
        let after = if topmost { HWND_TOPMOST } else { desktop_insert_after(hwnd) };
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_FRAMECHANGED;
        let _ = SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, flags);
    }
}

pub(crate) fn repair_stow_layer(hwnd: HWND, topmost: bool) {
    unsafe {
        let owner = GetWindow(hwnd, GW_OWNER).ok();
        let owner_ok = if topmost {
            owner.is_none()
        } else {
            progman().map_or(true, |expected| owner == Some(expected))
        };
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let style_ok = ex == stow_style(ex, topmost);
        if !owner_ok || !style_ok {
            set_stow_layer(hwnd, topmost);
        }
    }
}

fn restack(hwnd: HWND, mode: PinMode) {
    let after = match mode {
        PinMode::Desktop if test_raised() => HWND_TOPMOST,
        PinMode::Desktop | PinMode::Normal if PREVIEW.load(Ordering::Relaxed) => HWND_TOP,
        PinMode::Desktop => unsafe { desktop_insert_after(hwnd) },
        PinMode::Top => HWND_TOPMOST,
        PinMode::Normal => HWND_NOTOPMOST,
    };
    unsafe { let _ = SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
}

pub(crate) fn set_preview(enabled: bool) {
    PREVIEW.store(enabled, Ordering::Relaxed);
    if let Some(hwnd) = desk_hwnd() { restack(hwnd, PinMode::current()); }
}

pub(crate) fn repair_desktop_owner() {
    if PinMode::current() != PinMode::Desktop { return; }
    let (Some(hwnd), Some(owner)) = (desk_hwnd(), progman()) else { return };
    unsafe {
        if GetWindow(hwnd, GW_OWNER).ok() == Some(owner) { return; }
        SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner.0 as isize);
        if !is_summoned() && GetWindow(hwnd, GW_OWNER).ok() == Some(owner) {
            restack(hwnd, PinMode::Desktop);
        }
    }
}

pub fn set_mode(mode: PinMode) {
    MODE.store(mode as u8, Ordering::Relaxed);
    SUMMONED.store(false, Ordering::Relaxed);
    let Some(hwnd) = desk_hwnd() else { return };
    unsafe {
        if mode != PinMode::Desktop {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
        } else if let Some(owner) = progman() {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner.0 as isize);
        }
        refresh_ex_style(hwnd);
    }
    restack(hwnd, mode);
}

/// Whether the desk window belongs in the topmost band: only in "always on top" mode.
fn wants_topmost() -> bool {
    match PinMode::current() {
        PinMode::Top => true,
        PinMode::Desktop => test_raised(),
        PinMode::Normal => false,
    }
}

/// Extended style the desk window must have for the current mode. winit rewrites the
/// extended style whenever one of its own flags changes, so this is enforced in
/// WM_STYLECHANGING as well. That message also comes with SetWindowPos(HWND_TOPMOST), so
/// WS_EX_TOPMOST must follow the mode here, or the window could never become topmost.
fn fix_ex(new: u32) -> u32 {
    let mut ex = new;
    if PinMode::current() == PinMode::Normal {
        ex = (ex | WS_EX_APPWINDOW.0) & !WS_EX_TOOLWINDOW.0;
    } else {
        ex = (ex | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0;
    }
    if CLICK_THROUGH.load(Ordering::Relaxed) {
        ex |= WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0;
    } else {
        ex &= !(WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0);
    }
    if no_activate() {
        ex |= WS_EX_NOACTIVATE.0;
    } else {
        ex &= !WS_EX_NOACTIVATE.0;
    }
    if wants_topmost() {
        ex | WS_EX_TOPMOST.0
    } else {
        ex & !WS_EX_TOPMOST.0
    }
}

/// On the desktop layer clicks must not activate the calendar: activating any window ends
/// Windows' "Show desktop" state, so the next Win+D would not bring the windows back.
/// Keyboard input (typing in a box, hotkey summon) activates it explicitly.
fn no_activate() -> bool {
    PinMode::current() == PinMode::Desktop
        && NO_ACTIVATE.load(Ordering::Relaxed)
        && !SUMMONED.load(Ordering::Relaxed)
        && !KEYBOARD.load(Ordering::Relaxed)
}

pub fn set_no_activate(enable: bool) {
    NO_ACTIVATE.store(enable, Ordering::Relaxed);
    if let Some(hwnd) = desk_hwnd() {
        unsafe { refresh_ex_style(hwnd) };
    }
}

/// Test hook: FLUENTCAL_TEST_RAISED=1 keeps every desktop-mode rule (owner, tool window,
/// no-activate) but puts the window in the topmost band instead of the bottom, so real
/// mouse tests can reach it without uncovering the user's desktop.
pub fn test_raised() -> bool {
    static V: OnceLock<bool> = OnceLock::new();
    *V.get_or_init(|| std::env::var("FLUENTCAL_TEST_RAISED").is_ok_and(|v| v == "1"))
}

/// Before opening a link or another window from a click in the calendar or the tray menu:
/// passes the right to come to the foreground on, so that window comes up instead of only
/// flashing on the taskbar (the desk window doesn't activate).
pub fn allow_foreground() {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

/// The user started typing in the calendar: let it take keyboard focus. The caller then
/// focuses the window; it drops back to no-activate when it loses focus.
pub fn allow_keyboard() -> bool {
    if is_foreground() {
        return false;
    }
    KEYBOARD.store(true, Ordering::Relaxed);
    if let Some(hwnd) = desk_hwnd() {
        unsafe { refresh_ex_style(hwnd) };
    }
    true
}

/// Brings the desk window to the foreground (after allow_keyboard or begin_summon).
pub fn focus() {
    if let Some(hwnd) = desk_hwnd() {
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

unsafe fn refresh_ex_style(hwnd: HWND) {
    let cur = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    let want = fix_ex(cur);
    if want == cur {
        return;
    }
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want as isize);
    if want & WS_EX_LAYERED.0 != 0 {
        // A layered window stays invisible until its attributes are set.
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
    }
    let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
}

/// Re-applies the extended style (after winit changed something, or a mode switch).
pub fn refresh() {
    if let Some(hwnd) = desk_hwnd() {
        unsafe { refresh_ex_style(hwnd) };
    }
}

unsafe extern "system" fn subclass_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    match msg {
        WM_NCDESTROY => {
            if DESK.compare_exchange(hwnd.0 as isize, DESTROYED, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
                PLACEMENT.with_borrow_mut(UserPlacement::reset);
                ACRYLIC.with_borrow_mut(AcrylicState::reset_gesture);
            }
        }
        WM_WINDOWPOSCHANGING => {
            let pos = &mut *(lp.0 as *mut WINDOWPOS);
            if PREVIEW.load(Ordering::Relaxed) {
                pos.flags |= SWP_NOOWNERZORDER;
                if pos.flags.contains(SWP_SHOWWINDOW) { pos.flags |= SWP_NOACTIVATE; }
            } else if !pos.flags.contains(SWP_NOZORDER) && PinMode::current() == PinMode::Desktop && !is_summoned() && !test_raised() {
                pos.hwndInsertAfter = desktop_insert_after(hwnd);
                pos.flags |= SWP_NOOWNERZORDER;
            }
        }
        WM_WINDOWPOSCHANGED => {
            let pos = &*(lp.0 as *const WINDOWPOS);
            if pos.flags.0 & (SWP_NOMOVE.0 | SWP_NOSIZE.0) != (SWP_NOMOVE.0 | SWP_NOSIZE.0) && PLACEMENT.with_borrow(UserPlacement::position_notice_due) {
                emit(DeskEvent::Moved);
            }
        }
        WM_DPICHANGED => emit(DeskEvent::DpiChanged),
        WM_STYLECHANGING if wp.0 as i32 == GWL_EXSTYLE.0 => {
            let ss = &mut *(lp.0 as *mut STYLESTRUCT);
            ss.styleNew = fix_ex(ss.styleNew);
        }
        WM_ACTIVATE => {
            let inactive = (wp.0 & 0xFFFF) as u32 == WA_INACTIVE;
            if inactive && (SUMMONED.load(Ordering::Relaxed) || KEYBOARD.load(Ordering::Relaxed)) {
                let _ = PostMessageW(Some(hwnd), WM_APP_RESTORE_LAYER, WPARAM(0), LPARAM(0));
            }
        }
        WM_APP_RESTORE_LAYER => {
            KEYBOARD.store(false, Ordering::Relaxed);
            restore_layer();
            refresh_ex_style(hwnd);
            emit(DeskEvent::Deactivated);
            return LRESULT(0);
        }
        // PBT_APMRESUMESUSPEND (7) / PBT_APMRESUMEAUTOMATIC (0x12): back from sleep.
        WM_POWERBROADCAST if matches!(wp.0, 7 | 0x12) => emit(DeskEvent::Resumed),
        WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED | WM_SYSCOLORCHANGE => emit(DeskEvent::Theme),
        WM_DISPLAYCHANGE => {
            // A screen was added, removed or rearranged. Windows itself moves windows around
            // afterwards (screen waking up, "remember window locations"), so check twice.
            std::thread::spawn(|| {
                for wait in [1000, 3000] {
                    std::thread::sleep(std::time::Duration::from_millis(wait));
                    emit(DeskEvent::DisplayChanged);
                }
            });
        }
        // A button went down on the calendar while that is watched (the floating to-do column
        // closes on a press outside it): told first, then the calendar gets the press as ever.
        // (a finger or a pen: WM_POINTERDOWN, with the place on the screen)
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_POINTERDOWN if PRESS_WATCH.load(Ordering::Relaxed) => {
            let mut pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
            if msg == WM_POINTERDOWN {
                let _ = ScreenToClient(hwnd, &mut pt);
            }
            if let Some(f) = ON_PRESS.get() {
                f(pt.x, pt.y);
            }
        }
        // Track a user drag or resize through the deferred save of its final rectangle.
        // Suspend legacy acrylic blur for the duration of the modal loop to avoid Win10/11 DWM drag stutter.
        WM_ENTERSIZEMOVE if desk_hwnd() == Some(hwnd) => {
            let origin = super::screens::window_rect(hwnd);
            PLACEMENT.with_borrow_mut(|p| p.start_at(origin));
            if let Some(state) = ACRYLIC.with_borrow_mut(AcrylicState::begin_gesture) {
                set_accent(hwnd, state);
            }
        }
        WM_MOVING if desk_hwnd() == Some(hwnd) => PLACEMENT.with_borrow_mut(UserPlacement::moving),
        WM_EXITSIZEMOVE if desk_hwnd() == Some(hwnd) => {
            let generation = PLACEMENT.with_borrow_mut(UserPlacement::end_message);
            if let Some(state) = ACRYLIC.with_borrow_mut(AcrylicState::end_gesture) {
                set_accent(hwnd, state);
            }
            emit(DeskEvent::MovedByUser(generation, PLACEMENT.with_borrow(UserPlacement::move_origin)));
        }
        m if m != 0 && m == MSG_TASKBAR_CREATED.load(Ordering::Relaxed) => reattach_later(),
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

/// Explorer restarted: wait for the new Progman, then re-apply ownership and layer.
fn reattach_later() {
    std::thread::spawn(|| {
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if progman().is_some() {
                emit(DeskEvent::Reattach);
                return;
            }
        }
    });
}

pub fn is_foreground() -> bool {
    desk_hwnd().is_some_and(|h| unsafe { GetForegroundWindow() } == h)
}

pub fn is_summoned() -> bool {
    SUMMONED.load(Ordering::Relaxed)
}

/// Back to the desktop layer after a summon.
pub fn restore_layer() {
    if !SUMMONED.swap(false, Ordering::Relaxed) {
        return;
    }
    if let (Some(hwnd), PinMode::Desktop) = (desk_hwnd(), PinMode::current()) {
        restack(hwnd, PinMode::Desktop);
        unsafe { refresh_ex_style(hwnd); }
    }
}

/// Hotkey pressed again: send the calendar back and give keyboard focus back to the window
/// the user was in, so typing doesn't go to the (now hidden) calendar.
pub fn dismiss() {
    let prev = PREV_FOREGROUND.swap(0, Ordering::Relaxed);
    restore_layer();
    if prev != 0 {
        let h = HWND(prev as *mut _);
        unsafe {
            if IsWindow(Some(h)).as_bool() && IsWindowVisible(h).as_bool() && Some(h) != desk_hwnd() {
                let _ = SetForegroundWindow(h);
            }
        }
    }
}

/// Puts the calendar in front of everything and focuses it (the window must be shown). In
/// desktop mode it drops back to the desktop layer as soon as it loses focus; the caller
/// checks after a moment whether it got the focus at all (`restore_if_not_foreground`).
pub fn summon() {
    let fg = unsafe { GetForegroundWindow() };
    if Some(fg) != desk_hwnd() {
        PREV_FOREGROUND.store(fg.0 as isize, Ordering::Relaxed);
    }
    if PinMode::current() == PinMode::Desktop {
        if let Some(hwnd) = desk_hwnd() {
            SUMMONED.store(true, Ordering::Relaxed);
            unsafe {
                refresh_ex_style(hwnd); // drop WS_EX_NOACTIVATE so it can take focus
                // In front of the other windows, but not "always on top": it is a desktop calendar.
                let _ = SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER);
            }
        }
    }
    focus();
}

/// Without focus there is no WM_ACTIVATE(WA_INACTIVE) to send a summoned calendar back.
pub fn restore_if_not_foreground() {
    if is_summoned() && !is_foreground() {
        restore_layer();
    }
}

pub fn set_click_through(enable: bool) {
    CLICK_THROUGH.store(enable, Ordering::Relaxed);
    refresh();
}

/// Acrylic blur behind the desk window. Uses the accent policy API rather than the DWM
/// system backdrop because the latter turns opaque whenever the window is inactive, and a
/// desktop calendar is inactive almost all the time. Temporarily suspended during a native
/// move/resize modal loop (WM_ENTERSIZEMOVE..WM_EXITSIZEMOVE) to avoid DWM drag stutter.
pub fn set_acrylic(enable: bool) {
    let Some(hwnd) = desk_hwnd() else { return };
    let accent = ACRYLIC.with_borrow_mut(|a| a.set(enable, in_size_move()));
    unsafe {
        if let Some(state) = accent {
            set_accent(hwnd, state);
        }
        let corner = if enable { DWMWCP_ROUND } else { DWMWCP_DONOTROUND };
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as *const _, std::mem::size_of_val(&corner) as u32);
        let none = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &none as *const _ as *const _, 4);
    }
}

#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    gradient: u32,
    animation: u32,
}

#[repr(C)]
struct CompositionData {
    attrib: u32,
    data: *mut std::ffi::c_void,
    size: usize,
}

unsafe fn set_accent(hwnd: HWND, state: u32) {
    type Swca = unsafe extern "system" fn(HWND, *mut CompositionData) -> BOOL;
    let Ok(user32) = GetModuleHandleW(w!("user32.dll")) else { return };
    let Some(proc_addr) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) else { return };
    let swca: Swca = std::mem::transmute(proc_addr);
    // The visible tint comes from the UI layer so it can follow the theme and opacity
    // settings; acrylic misbehaves with a fully transparent gradient, hence alpha 1.
    let mut policy = AccentPolicy { state, flags: 0, gradient: 0x0100_0000, animation: 0 };
    let mut data = CompositionData { attrib: 19, data: &mut policy as *mut _ as *mut _, size: std::mem::size_of::<AccentPolicy>() };
    let _ = swca(hwnd, &mut data);
}
