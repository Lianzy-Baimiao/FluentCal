//! Native tooltip routing on a private, never displayed Windows desktop.
//! Run in its own process: cargo test -p fluentcal-native --test native_tooltip -- --ignored --test-threads=1 --nocapture
//! Input comes only from Win32 messages; do not call prepare_tooltip_event or Slint's
//! dispatch_event here, because either would bypass the production winit hook.

#![cfg(target_os = "windows")]

use fluentcal_app::{
    desk::Desk,
    platform::window,
    theme::{apply, Look},
    DeskWindow, Tip,
};
use fluentcal_core::{tasks::Doc, theme::{desk_style, tokens}};
use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementRoot};
use serde_json::json;
use slint::{winit_030::WinitWindowAccessor, ComponentHandle, LogicalPosition, Model};
use std::{cell::{Cell, RefCell}, rc::Rc, time::{Duration, Instant}};
use windows::core::HSTRING;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
    UI::{Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass}, WindowsAndMessaging::{
        GetClientRect, GetWindowRect, PostMessageW, SendMessageW,
        WM_DPICHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    }},
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const INPUT_SUBCLASS: usize = 0xFCA1;
const EXPLICIT_LEAVE: usize = 0xFCA2;
thread_local! {
    static NATIVE_MOVES: Cell<usize> = const { Cell::new(0) };
    static AUTOMATIC_LEAVES: Cell<usize> = const { Cell::new(0) };
    static EXPLICIT_LEAVES: Cell<usize> = const { Cell::new(0) };
}

/// PostMessageW never moves the real cursor onto this private desktop. Winit's
/// TrackMouseEvent therefore generates WM_MOUSELEAVE immediately after synthetic
/// entry. A pass-through trace confirmed that it cancels the pending tooltip.
/// Ignore only those automatic leaves; every move, click, and explicitly marked
/// leave still reaches the unchanged production winit event hook. The test ends
/// by forwarding a marked leave while a tooltip is visible and verifying hiding.
unsafe extern "system" fn private_desktop_input(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    match message {
        WM_MOUSEMOVE => NATIVE_MOVES.with(|count| count.set(count.get() + 1)),
        WM_MOUSELEAVE if wp.0 != EXPLICIT_LEAVE => {
            AUTOMATIC_LEAVES.with(|count| count.set(count.get() + 1));
            return LRESULT(0);
        }
        WM_MOUSELEAVE => EXPLICIT_LEAVES.with(|count| count.set(count.get() + 1)),
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wp, lp) }
}

fn visible_tasks(w: &DeskWindow) -> Vec<ElementHandle> {
    let viewport = ElementHandle::find_by_element_id(w, "AgendaList::flick")
        .next().expect("list viewport");
    let vp = viewport.absolute_position();
    let vs = viewport.size();
    let mut rows = w.root_element().query_descendants().match_predicate(|e| {
        e.accessible_role() == Some(AccessibleRole::ListItem)
            && e.accessible_label().is_some_and(|s| s.starts_with("原生 **任务"))
    }).find_all();
    rows.retain(|e| {
        let p = e.absolute_position();
        p.y >= vp.y && p.y + e.size().height <= vp.y + vs.height
    });
    rows.sort_by(|a, b| a.absolute_position().y.total_cmp(&b.absolute_position().y));
    assert!(rows.len() >= 3, "at least three task rows are fully visible");
    rows
}

/// Find a task under actual visible rich text, excluding the old tooltip's plain
/// metadata, ellipsis, clipped overflow, and the new task's checkbox.
fn covered_task(w: &DeskWindow, anchor: &str) -> (String, LogicalPosition) {
    let viewport = ElementHandle::find_by_element_id(w, "TipLayer::notes-viewport")
        .next().expect("visible rich tooltip viewport");
    let vp = viewport.absolute_position();
    let vs = viewport.size();
    let paragraphs = viewport.query_descendants().match_type_name("StyledText").find_all();
    for item in visible_tasks(w) {
        let title = item.accessible_label().unwrap().to_string();
        if title == anchor { continue; }
        let p = item.absolute_position();
        let s = item.size();
        for paragraph in &paragraphs {
            let pp = paragraph.absolute_position();
            let ps = paragraph.size();
            let left = (p.x + 32.0).max(vp.x).max(pp.x);
            let right = (p.x + s.width - 4.0).min(vp.x + vs.width).min(pp.x + ps.width);
            let top = (p.y + 3.0).max(vp.y).max(pp.y);
            let bottom = (p.y + s.height - 3.0).min(vp.y + vs.height).min(pp.y + ps.height);
            if right - left > 4.0 && bottom - top > 4.0 {
                let point = LogicalPosition::new((left + right) / 2.0, (top + bottom) / 2.0);
                println!("covered task {title:?}: rich intersection ({left:.1},{top:.1})–({right:.1},{bottom:.1}), point {point:?}");
                return (title, point);
            }
        }
    }
    panic!("another visible task must intersect the tooltip's clipped StyledText");
}

fn post_mouse(w: &DeskWindow, message: u32, point: LogicalPosition) {
    let scale = w.window().with_winit_window(|native| native.scale_factor()).expect("native window");
    assert!((scale - 1.5).abs() < 0.001, "test uses non-unit native DPI: {scale}");
    assert!((w.window().scale_factor() as f64 - scale).abs() < 0.001, "Slint and winit agree on logical coordinates");
    let (x, y) = ((point.x as f64 * scale).round() as i32, (point.y as f64 * scale).round() as i32);
    let hwnd = window::hwnd(w.window()).expect("desk HWND");
    let mut client = RECT::default();
    unsafe { GetClientRect(hwnd, &mut client).unwrap(); }
    assert!(x >= 0 && x < client.right && y >= 0 && y < client.bottom, "physical client point ({x},{y}) is inside {client:?}");
    assert!(x <= i16::MAX as i32 && y <= i16::MAX as i32);
    let packed = LPARAM(((x as u16 as u32) | ((y as u16 as u32) << 16)) as isize);
    let buttons = WPARAM(usize::from(message == WM_LBUTTONDOWN));
    unsafe { PostMessageW(Some(hwnd), message, buttons, packed).unwrap(); }
    if message == WM_MOUSEMOVE {
        println!("posted one WM_MOUSEMOVE: logical {point:?}, physical ({x},{y}), scale {scale}");
    }
}

#[test]
#[ignore = "uses a private Windows desktop and real winit event loop; run separately"]
fn native_move_switches_task_under_rich_tooltip() {
    let previous = unsafe { GetThreadDesktop(GetCurrentThreadId()).unwrap() };
    let access = DESKTOP_CREATEWINDOW.0 | DESKTOP_READOBJECTS.0 | DESKTOP_WRITEOBJECTS.0 | DESKTOP_ENUMERATE.0;
    let name = HSTRING::from(format!("fluentcal-tooltip-{}", std::process::id()));
    let private = unsafe { CreateDesktopW(&name, None, None, Default::default(), access, None).unwrap() };
    unsafe { SetThreadDesktop(private).unwrap(); }
    slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into())
        .with_winit_window_attributes_hook(window::attributes).select().unwrap();
    fluentcal_app::fonts::setup();

    let today = "2026-12-05";
    let source = format!("**原生事件备注** {}", "这段长备注用于验证鼠标事件在富文本覆盖另一任务时仍然正确路由。".repeat(35));
    let tasks: serde_json::Map<String, serde_json::Value> = (0..8).map(|i| {
        let id = format!("t{i}");
        (id.clone(), json!({"id":id,"title":format!("原生 **任务{i}**"),"start":today,"end":today,
            "notes":source,"done":false,"progress":0,"order":i + 1,"createdAt":0,"updatedAt":0}))
    }).collect();
    let doc = Doc::from_value(&json!({"version":1,"tasks":tasks,"groups":{},"dayMarks":{},"holidays":{},
        "settings":{"general":{"seeded":true,"onboarded":true,"language":"zh-CN"},
            "calendar":{"view":"list","countdownFestival":false},"holidays":{"autoUpdate":false}}}));
    let palette = tokens(false, "#0078D4", None);
    let style = desk_style(&doc.settings.desk, &palette);
    window::next(window::Kind::Desk);
    let w = DeskWindow::new().unwrap();
    fluentcal_app::i18n::select("zh-CN");
    fluentcal_app::fluent::install(&w, today, None);
    apply(&w, &Look { tokens: &palette, desk: &style, reduce_motion: true, win11: true, scale: 1.0 });
    let mut desk = Desk::new(w.clone_strong(), doc, today.into(), palette);
    desk.refresh();
    w.window().set_size(slint::LogicalSize::new(360.0, 360.0));
    let opened = Rc::new(RefCell::new(None));
    let open_result = opened.clone();
    w.on_list_open(move |chip| *open_result.borrow_mut() = Some(chip.title.to_string()));
    w.show().unwrap();

    let step = Cell::new(0);
    let anchor = RefCell::new(String::new());
    let target = RefCell::new(String::new());
    let anchor_point = Cell::new(LogicalPosition::new(0.0, 0.0));
    let target_point = Cell::new(LogicalPosition::new(0.0, 0.0));
    let old_token = Cell::new(0);
    let failure = Rc::new(RefCell::new(None));
    let result = failure.clone();
    let shown = w.clone_strong();
    let started = Instant::now();
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(100), move || {
        let check = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let tip = shown.global::<Tip>();
            assert!(started.elapsed() < Duration::from_secs(12), "native tooltip timed out at step {}: shown={}, pending={}, text={:?}", step.get(), tip.get_shown(), tip.get_pending(), tip.get_text());
            let Some(hwnd) = window::hwnd(shown.window()) else { return; };
            match step.get() {
                0 => {
                    assert!(unsafe { SetWindowSubclass(hwnd, Some(private_desktop_input), INPUT_SUBCLASS, 0).as_bool() });
                    // Exercise physical/logical conversion even on a 100% host. This
                    // changes only this private window and follows winit's native DPI path.
                    let mut rect = RECT::default();
                    unsafe { GetWindowRect(hwnd, &mut rect).unwrap(); }
                    let suggested = RECT { left: rect.left, top: rect.top, right: rect.left + 540, bottom: rect.top + 540 };
                    let dpi = 144usize;
                    unsafe { SendMessageW(hwnd, WM_DPICHANGED, Some(WPARAM(dpi | (dpi << 16))), Some(LPARAM(&suggested as *const RECT as isize))); }
                    step.set(1);
                }
                1 => {
                    let scale = shown.window().with_winit_window(|native| native.scale_factor()).unwrap();
                    if (scale - 1.5).abs() > 0.001 || (shown.window().scale_factor() - 1.5).abs() > 0.001 { return; }
                    let rows = visible_tasks(&shown);
                    let item = rows.last().unwrap();
                    *anchor.borrow_mut() = item.accessible_label().unwrap().to_string();
                    let p = item.absolute_position();
                    let point = LogicalPosition::new(p.x + item.size().width / 2.0, p.y + item.size().height / 2.0);
                    anchor_point.set(point);
                    post_mouse(&shown, WM_MOUSEMOVE, point);
                    step.set(2);
                }
                2 => {
                    if !tip.get_shown() { return; }
                    assert_eq!(tip.get_text().lines().next(), Some(anchor.borrow().as_str()));
                    assert_eq!(tip.get_notes().row_count(), 1, "the real window parsed the rich note");
                    old_token.set(tip.get_token());
                    let p = anchor_point.get();
                    post_mouse(&shown, WM_MOUSEMOVE, LogicalPosition::new(p.x + 1.0, p.y));
                    step.set(3);
                }
                3 => {
                    assert!(tip.get_shown() && !tip.get_pending(), "150% native pointer coordinates remain inside the original task");
                    assert_eq!(tip.get_token(), old_token.get(), "a one-pixel move does not restart hover after DPI conversion");
                    let (title, point) = covered_task(&shown, &anchor.borrow());
                    *target.borrow_mut() = title;
                    target_point.set(point);
                    // Exactly one native move; no pre-dispatch helper, retry, or move
                    // outside the tooltip is allowed to repair the event routing.
                    post_mouse(&shown, WM_MOUSEMOVE, point);
                    step.set(4);
                }
                4 => {
                    if !tip.get_shown() || tip.get_text().lines().next() != Some(target.borrow().as_str()) { return; }
                    assert!(!tip.get_pending() && tip.get_token() > old_token.get());
                    assert_eq!(tip.get_notes().row_count(), 1);
                    assert_eq!(NATIVE_MOVES.with(Cell::get), 3, "no extra native move repaired the covered-task routing");
                    println!("native single-move switch reached {:?}", target.borrow());
                    // No extra movement between the verified hover and both clicks.
                    for _ in 0..2 {
                        post_mouse(&shown, WM_LBUTTONDOWN, target_point.get());
                        post_mouse(&shown, WM_LBUTTONUP, target_point.get());
                    }
                    step.set(5);
                }
                5 => {
                    if opened.borrow().is_none() { return; }
                    assert_eq!(opened.borrow().as_deref(), Some(target.borrow().as_str()), "native double-click opens the covered task");
                    assert!(!tip.get_shown() && !tip.get_pending(), "native mouse presses hide the tooltip");
                    println!("native double-click opened {:?}", target.borrow());
                    post_mouse(&shown, WM_MOUSEMOVE, anchor_point.get());
                    step.set(6);
                }
                6 => {
                    if !tip.get_shown() { return; }
                    assert_eq!(tip.get_text().lines().next(), Some(anchor.borrow().as_str()));
                    assert_eq!(EXPLICIT_LEAVES.with(Cell::get), 0);
                    // WM_MOUSELEAVE does not use WPARAM. This marker only tells the
                    // private-desktop adapter to forward our deliberate departure.
                    unsafe { PostMessageW(Some(hwnd), WM_MOUSELEAVE, WPARAM(EXPLICIT_LEAVE), LPARAM(0)).unwrap(); }
                    step.set(7);
                }
                7 => {
                    assert_eq!(EXPLICIT_LEAVES.with(Cell::get), 1);
                    assert!(!tip.get_shown() && !tip.get_pending(), "an explicit native leave hides a visible tooltip");
                    assert!(AUTOMATIC_LEAVES.with(Cell::get) > 0, "the private desktop generated its expected automatic leave");
                    println!("native input: {} moves delivered, {} automatic leaves suppressed, {} explicit leave forwarded",
                        NATIVE_MOVES.with(Cell::get), AUTOMATIC_LEAVES.with(Cell::get), EXPLICIT_LEAVES.with(Cell::get));
                    slint::quit_event_loop().unwrap();
                }
                _ => unreachable!(),
            }
        }));
        if let Err(e) = check {
            *result.borrow_mut() = Some(e);
            let _ = slint::quit_event_loop();
        }
    });
    let event_loop = slint::run_event_loop_until_quit();
    timer.stop();
    if let Some(hwnd) = window::hwnd(w.window()) {
        assert!(unsafe { RemoveWindowSubclass(hwnd, Some(private_desktop_input), INPUT_SUBCLASS).as_bool() });
    }
    w.hide().unwrap();
    drop(timer);
    drop(desk);
    drop(w);
    unsafe {
        // winit retains its message window until process exit; restoring the thread
        // desktop may therefore be refused. The separate process owns this desktop.
        let _ = SetThreadDesktop(previous);
        let _ = CloseDesktop(private);
    }
    event_loop.unwrap();
    if let Some(e) = failure.borrow_mut().take() { std::panic::resume_unwind(e); };
}
