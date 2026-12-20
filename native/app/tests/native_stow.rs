//! Real Slint + Win32, on a private desktop. Only this process receives fixture messages.
use fluentcal_app::{app, platform::{desk, screens, tray::TrayEvent, window}, shell::{self, stow::Stowed}, startup, StowWindow};
use fluentcal_core::layout::Rect;
use i_slint_backend_testing::ElementHandle;
use serde_json::json;
use slint::{platform::{PointerEventButton, WindowEvent}, ComponentHandle, LogicalPosition};
use std::{cell::RefCell, rc::Rc, sync::atomic::{AtomicBool, Ordering}, time::Duration};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::{Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM}, System::StationsAndDesktops::*, UI::{Shell::{DefSubclassProc, SetWindowSubclass}, WindowsAndMessaging::*}};

static NATIVE_MOVE: AtomicBool = AtomicBool::new(false);

// This private desktop has no Explorer. Give the calendar a desktop owner and an ordinary
// application window so the test can verify actual stacking as well as WS_EX_TOPMOST.
fn fixture_windows() -> (HWND, HWND) {
    unsafe extern "system" fn fixture_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        DefWindowProcW(h, msg, wp, lp)
    }
    unsafe {
        let instance = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap();
        let class = WNDCLASSW {
            lpfnWndProc: Some(fixture_proc), hInstance: instance.into(), lpszClassName: w!("Progman"),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&class), 0);
        let create = |name| CreateWindowExW(WS_EX_NOACTIVATE, name, PCWSTR::null(), WS_POPUP | WS_VISIBLE,
            0, 0, 200, 200, None, None, Some(instance.into()), None).unwrap();
        (create(class.lpszClassName), create(w!("STATIC")))
    }
}

#[track_caller]
fn check_layer(hwnd: HWND, owner: HWND, other: HWND, topmost: bool) {
    assert_eq!(window::hwnd(button().window()), Some(hwnd));
    assert_eq!(button().get_topmost(), topmost);
    assert!(screens::is_visible(hwnd));
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let flags = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0;
        assert_eq!(ex & (flags | WS_EX_APPWINDOW.0), flags);
        assert_eq!(ex & WS_EX_TOPMOST.0 != 0, topmost);
        assert_eq!(GetWindow(hwnd, GW_OWNER).ok(), (!topmost).then_some(owner));
        assert_eq!(GetWindowLongPtrW(owner, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0, 0);
        let mut above = GetWindow(hwnd, GW_HWNDPREV).ok();
        while let Some(h) = above {
            if h == other { break; }
            above = GetWindow(h, GW_HWNDPREV).ok();
        }
        assert_eq!(above == Some(other), !topmost, "relative order of button and app window");
    }
}

// Catch even a posted caption drag, before Windows can enter its interactive move loop.
unsafe extern "system" fn watch_move(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    if msg == WM_ENTERSIZEMOVE || msg == WM_NCLBUTTONDOWN || (msg == WM_SYSCOMMAND && wp.0 & 0xfff0 == SC_MOVE as usize) {
        NATIVE_MOVE.store(true, Ordering::Relaxed);
        return LRESULT(0);
    }
    DefSubclassProc(h, msg, wp, lp)
}

fn begin_drag(w: &slint::Window) {
    let h = window::hwnd(w).unwrap();
    assert!(unsafe { SetWindowSubclass(h, Some(watch_move), 1, 0) }.as_bool());
    let position = LogicalPosition::new(10.0, 10.0);
    w.dispatch_event(WindowEvent::PointerMoved { position });
    w.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
}

// Screen coordinates for the desired top-left, with a fixed grab offset throughout the drag.
fn drag_to(w: &slint::Window, x: i32, y: i32, release: bool) {
    let r = window::hwnd(w).and_then(screens::window_rect).unwrap();
    let scale = w.scale_factor();
    let grab = (10.0 * scale).round();
    let position = LogicalPosition::new(((x - r.x) as f32 + grab) / scale, ((y - r.y) as f32 + grab) / scale);
    if release {
        w.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
    } else {
        w.dispatch_event(WindowEvent::PointerMoved { position });
    }
}

fn click(w: &slint::Window, position: LogicalPosition) {
    let button = PointerEventButton::Left;
    w.dispatch_event(WindowEvent::PointerMoved { position });
    w.dispatch_event(WindowEvent::PointerPressed { position, button });
    w.dispatch_event(WindowEvent::PointerReleased { position, button });
}

fn button() -> StowWindow {
    app::with(|a| match &a.stowed {
        Some(Stowed::Button { window, .. }) => window.clone_strong(),
        _ => panic!("missing restore button"),
    }).unwrap()
}

fn gesture(h: HWND, target: Rect, moving: bool) {
    let mut r = RECT { left: target.x, top: target.y, right: target.x + target.w as i32, bottom: target.y + target.h as i32 };
    unsafe {
        SendMessageW(h, WM_ENTERSIZEMOVE, None, None);
        if moving { SendMessageW(h, WM_MOVING, None, Some(LPARAM(&mut r as *mut RECT as isize))); }
        screens::place(h, target);
        SendMessageW(h, WM_EXITSIZEMOVE, None, None);
    }
}

#[test]
#[ignore = "requires a Windows window station, uses an isolated desktop"]
fn native_stow_and_restore() {
    let name = format!("fluentcal-stow-{}", std::process::id());
    let access = DESKTOP_CREATEWINDOW.0 | DESKTOP_READOBJECTS.0 | DESKTOP_WRITEOBJECTS.0 | DESKTOP_ENUMERATE.0;
    let private = unsafe { CreateDesktopW(&HSTRING::from(&name), None, None, Default::default(), access, None).unwrap() };
    unsafe { SetThreadDesktop(private).unwrap() };
    let (owner, other) = fixture_windows();
    let dir = std::env::temp_dir().join(name);
    std::fs::create_dir(&dir).unwrap();
    std::env::set_var("FLUENTCAL_DATA_DIR", &dir);
    std::fs::write(dir.join("data.json"), json!({
        "version": 1, "tasks": {}, "groups": {}, "dayMarks": {}, "holidays": {},
        "settings": {"general": {"seeded": true, "onboarded": true, "language": "zh-CN"},
            "holidays": {"autoUpdate": false}, "desk": {"locked": false, "stowEnabled": true, "stowOnEdge": true}}
    }).to_string()).unwrap();
    slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into())
        .with_winit_window_attributes_hook(window::attributes).select().unwrap();
    fluentcal_app::fonts::setup();
    let app = startup::build(dir.clone()).unwrap();
    let desk = app.desk.window.clone_strong();
    app::install(app);
    app::run(|a| startup::init(a, false));
    let screen = screens::monitors().into_iter().find(|m| m.primary).unwrap();
    let work = screen.work;
    let px = move |value: f64| (value * screen.scale).round() as u32;
    let mut home = Rect { x: work.x + 60, y: work.y + 30, w: px(480.0), h: px(360.0) };
    let mut previous = HWND::default();
    let mut saved_icon = None;
    let mut saved_tab = None;
    let mut active_before_hover = HWND::default();
    let mut step = 0;
    let failure = Rc::new(RefCell::new(None));
    let result = failure.clone();
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(180), move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let h = window::hwnd(desk.window()).unwrap();
            let rect = || screens::window_rect(h).unwrap();
            match step {
                0 => screens::place(h, home),
                1 => {
                    home = rect();
                    let e = ElementHandle::find_by_accessible_label(&desk, "收纳日历").next().expect("title button");
                    let p = e.absolute_position();
                    assert!(p.x + e.size().width <= home.w as f32 / desk.window().scale_factor());
                    click(desk.window(), LogicalPosition::new(p.x + 16.0, p.y + 16.0));
                }
                2 => {
                    assert!(!screens::is_visible(h));
                    let icon = button();
                    previous = window::hwnd(icon.window()).unwrap();
                    check_layer(previous, owner, other, false);
                    let r = screens::window_rect(previous).unwrap();
                    assert_eq!((r.w, r.h), (px(46.0), px(46.0)));
                    let w = icon.window();
                    let target = Rect { x: work.x + 150, y: work.y + 130, ..r };
                    let near = work.x + px(12.0) as i32;
                    begin_drag(w);
                    drag_to(w, near, target.y, false);
                    assert!(icon.get_moving());
                    assert_eq!(screens::window_rect(previous).unwrap(), Rect { x: work.x, ..target });
                    assert!(app::with(|a| a.store.setting("/desk/stowPositions/floating").is_none()).unwrap());
                    drag_to(w, target.x, target.y, false);
                    assert_eq!(screens::window_rect(previous).unwrap(), target);
                    drag_to(w, target.x, target.y, true);
                    assert!(!icon.get_moving() && w.is_visible());
                    begin_drag(w);
                    drag_to(w, target.x, work.y + px(10.0) as i32, false);
                    assert_eq!(screens::window_rect(previous).unwrap().y, work.y);
                    w.dispatch_event(WindowEvent::PointerExited);
                    assert!(!icon.get_moving());
                    assert_eq!(screens::window_rect(previous).unwrap(), target);
                    // A fast flick can deliver the release before a coalesced pointer move.
                    begin_drag(w);
                    drag_to(w, near, target.y, true);
                    saved_icon = Some(Rect { x: work.x, ..target });
                    assert_eq!(screens::window_rect(previous), saved_icon);
                    assert_eq!(icon.get_edge(), "");
                    assert!(w.is_visible() && !screens::is_visible(h));
                    app::with(|a| a.patch_settings(json!({"desk":{"stowLayer":"top"}}))).unwrap();
                    check_layer(previous, owner, other, true);
                }
                3 => {
                    check_layer(previous, owner, other, true);
                    assert_eq!(screens::window_rect(previous), saved_icon);
                    assert_eq!(desk::PinMode::current(), desk::PinMode::Desktop);
                    click(button().window(), LogicalPosition::new(20.0, 20.0));
                }
                4 => {
                    assert!(screens::is_visible(h) && !screens::is_visible(previous));
                    assert_eq!(rect(), home);
                    assert!(app::with(|a| a.store.setting("/desk/stowPositions/floating").is_some()).unwrap());
                    // Resize at the left edge: save the new bounds, keep the calendar open.
                    gesture(h, Rect { x: work.x, w: home.w + 60, ..home }, false);
                }
                5 => {
                    assert!(screens::is_visible(h));
                    home = rect();
                    assert_eq!(home.x, work.x);
                    gesture(h, Rect { x: work.x + work.w as i32 - home.w as i32, ..home }, true);
                }
                6 => {
                    assert!(!screens::is_visible(h));
                    let tab = button();
                    assert_eq!(tab.get_edge(), "right");
                    previous = window::hwnd(tab.window()).unwrap();
                    let r = screens::window_rect(previous).unwrap();
                    check_layer(previous, owner, other, true);
                    app::with(|a| a.patch_settings(json!({"desk":{"stowLayer":"desktop"}}))).unwrap();
                    check_layer(previous, owner, other, false);
                    assert_eq!(screens::window_rect(previous), Some(r));
                    assert_eq!(r.x + r.w as i32, work.x + work.w as i32);
                    assert_eq!((r.w, r.h), (px(24.0), px(56.0)));
                    begin_drag(tab.window());
                    let x = work.x + work.w as i32 / 2;
                    let y = work.y + px(10.0) as i32;
                    drag_to(tab.window(), x, y, false);
                    assert_eq!(tab.get_edge(), "top");
                    assert_eq!(screens::window_rect(previous).unwrap().y, work.y);
                    drag_to(tab.window(), x, y, true);
                    assert!(!tab.get_moving() && tab.window().is_visible());
                }
                7 => {
                    check_layer(previous, owner, other, false);
                    assert_eq!(button().get_edge(), "top");
                    let r = screens::window_rect(previous).unwrap();
                    assert_eq!((r.w, r.h, r.y), (px(56.0), px(24.0), work.y));
                    let y = work.y + work.h as i32 - px(110.0) as i32;
                    begin_drag(button().window());
                    drag_to(button().window(), r.x, y, false);
                    assert_eq!(screens::window_rect(previous).unwrap().y, y);
                    drag_to(button().window(), r.x, y, true);
                    assert_eq!(button().get_edge(), "bottom");
                    let bottom = screens::window_rect(previous).unwrap();
                    assert_eq!(bottom.y + bottom.h as i32, work.y + work.h as i32);
                    app::with(shell::toggle_desk).unwrap();
                }
                8 => {
                    assert!(screens::is_visible(h) && !screens::is_visible(previous));
                    assert_eq!(rect(), home);
                    assert_eq!(app::with(|a| a.store.setting("/desk/bounds/x")).unwrap(), Some(json!(home.x)));
                    app::with(|a| shell::tray::on_tray(a, TrayEvent::Command("stow".into()))).unwrap();
                }
                9 => {
                    let icon = button();
                    check_layer(window::hwnd(icon.window()).unwrap(), owner, other, false);
                    assert_eq!(icon.get_edge(), "");
                    assert_eq!(window::hwnd(icon.window()).and_then(screens::window_rect), saved_icon);
                    app::with(|a| a.patch_settings(json!({"desk":{"stowMode":"tray"}}))).unwrap();
                    assert!(!icon.window().is_visible());
                    app::with(|a| shell::tray::on_tray(a, TrayEvent::Click)).unwrap();
                }
                10 => {
                    assert!(!NATIVE_MOVE.load(Ordering::Relaxed));
                    assert!(screens::is_visible(h));
                    assert_eq!(rect(), home);
                    app::with(|a| {
                        a.patch_settings(json!({"desk":{"stowMode":"edge","stowAutoHide":true}}));
                        shell::stow::collapse(a);
                    }).unwrap();
                }
                11 => {
                    let tab = button();
                    assert!(tab.get_auto_hide());
                    assert_eq!(tab.get_edge(), "bottom");
                    let w = tab.window();
                    begin_drag(w);
                    let x = work.x + work.w as i32 - px(24.0) as i32;
                    let y = work.y + work.h as i32 - px(70.0) as i32;
                    drag_to(w, x, y, false);
                    drag_to(w, x, y, true);
                    assert_eq!(tab.get_edge(), "right");
                    previous = window::hwnd(w).unwrap();
                    saved_tab = screens::window_rect(previous);
                }
                12 => assert!(!screens::is_visible(h)),
                13 => {
                    assert!(!screens::is_visible(h), "drag release opened the tab");
                    button().window().dispatch_event(WindowEvent::PointerExited);
                }
                14 => {
                    active_before_hover = unsafe { GetForegroundWindow() };
                    button().window().dispatch_event(WindowEvent::PointerMoved { position: LogicalPosition::new(10., 10.) });
                }
                15 => {}
                16 => {
                    assert!(screens::is_visible(h) && !screens::is_visible(previous), "hover should reveal the calendar");
                    assert_eq!(unsafe { GetForegroundWindow() }, active_before_hover);
                    assert_eq!(rect().x + rect().w as i32, work.x + work.w as i32);
                    assert_eq!((rect().w, rect().h), (home.w, home.h));
                    assert!(app::with(|a| matches!(a.stowed, Some(Stowed::Preview { .. }))).unwrap());
                    desk.invoke_more_menu(10., 10., 24., 24.);
                    assert!(desk.get_keep_expanded());
                }
                17 => {
                    assert!(screens::is_visible(h));
                    gesture(h, rect(), true);
                }
                18 => {
                    assert!(app::with(|a| matches!(a.stowed, Some(Stowed::Preview { .. }))).unwrap());
                    assert_eq!(app::with(|a| a.store.setting("/desk/bounds/x")).unwrap(), Some(json!(home.x)));
                    app::with(|a| a.patch_settings(json!({"calendar":{"sidebar":true,"sidebarMode":"left"}}))).unwrap();
                    assert!(rect().w > home.w);
                    assert_eq!(rect().x + rect().w as i32, work.x + work.w as i32);
                }
                19 => {
                    assert!(screens::is_visible(h), "calendar closed during menu interaction");
                    app::with(|a| a.desk_side_set(false)).unwrap();
                    assert_eq!(rect().w, home.w);
                }
                20 => {
                    desk.invoke_close_menu();
                    assert!(!desk.get_keep_expanded());
                }
                21 => assert!(screens::is_visible(h), "missing grace period"),
                22 => {}
                23 => {
                    // The isolated desktop has no physical pointer over the preview.
                    assert!(!screens::is_visible(h), "preview should close after pointer exit");
                    assert_eq!(rect(), home);
                    let tab = button();
                    assert_eq!(window::hwnd(tab.window()).and_then(screens::window_rect), saved_tab);
                    check_layer(window::hwnd(tab.window()).unwrap(), owner, other, false);
                    tab.window().dispatch_event(WindowEvent::PointerMoved { position: LogicalPosition::new(10., 10.) });
                }
                24 => {}
                25 => {
                    assert!(screens::is_visible(h));
                    app::with(|a| a.patch_settings(json!({"desk":{"stowAutoHide":false}}))).unwrap();
                    assert_eq!(rect(), home);
                    assert!(app::with(|a| a.stowed.is_none()).unwrap());
                }
                26..=28 => assert!(screens::is_visible(h)),
                29 => {
                    assert_eq!(rect(), home);
                    assert_eq!(app::with(|a| a.store.setting("/desk/bounds/x")).unwrap(), Some(json!(home.x)));
                    app::with(|a| {
                        a.patch_settings(json!({"desk":{"stowAutoHide":true,"stowLayer":"top"}}));
                        shell::stow::collapse(a);
                    }).unwrap();
                }
                30 => {
                    let tab = button();
                    check_layer(window::hwnd(tab.window()).unwrap(), owner, other, true);
                    tab.window().dispatch_event(WindowEvent::PointerMoved { position: LogicalPosition::new(10., 10.) });
                }
                31 => {}
                32 => {
                    assert!(screens::is_visible(h));
                    gesture(h, Rect { x: work.x, ..rect() }, true);
                }
                33 => {
                    let tab = button();
                    assert_eq!(tab.get_edge(), "left");
                    assert_eq!(rect(), home);
                    click(tab.window(), LogicalPosition::new(10., 10.));
                }
                34..=36 => assert!(screens::is_visible(h)),
                37 => {
                    assert_eq!(rect(), home);
                    assert!(app::with(|a| a.stowed.is_none()).unwrap());
                    assert!(!NATIVE_MOVE.load(Ordering::Relaxed));
                    slint::quit_event_loop().unwrap();
                }
                _ => unreachable!(),
            }
            step += 1;
        }));
        if let Err(e) = r {
            *result.borrow_mut() = Some(e);
            let _ = slint::quit_event_loop();
        }
    });
    slint::run_event_loop_until_quit().unwrap();
    timer.stop();
    desk::uninstall();
    if let Some(app) = app::uninstall() { app.store.flush(); }
    unsafe {
        DestroyWindow(other).unwrap();
        DestroyWindow(owner).unwrap();
    }
    assert_eq!(dir.canonicalize().unwrap().parent(), Some(std::env::temp_dir().canonicalize().unwrap().as_path()));
    std::fs::remove_dir_all(dir).unwrap();
    if let Some(e) = failure.borrow_mut().take() { std::panic::resume_unwind(e); };
}
