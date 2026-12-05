//! Replays loss of a window's displayed pixels independently of the Slint scene.
//! A display/session transition can invalidate GDI contents while the software back buffer
//! and its age remain valid. Run on Windows with --ignored in a separate test process.

use fluentcal_app::{platform::window, theme::{apply, Look}, windows::editor::Offline};
use fluentcal_core::{editor::Payload, tasks::Doc, theme::{desk_style, tokens}};
use slint::ComponentHandle;
use std::{cell::{Cell, RefCell}, rc::Rc, time::Duration};
use windows::core::HSTRING;
use windows::Win32::{
    Foundation::{COLORREF, HWND, RECT},
    Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, GetDC, GetPixel, InvalidateRect, ReleaseDC, UpdateWindow},
    System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
    UI::WindowsAndMessaging::GetClientRect,
};

fn pixels(hwnd: HWND) -> Vec<u32> {
    unsafe {
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect).unwrap();
        let dc = GetDC(Some(hwnd));
        assert!(!dc.is_invalid());
        let mut samples = Vec::new();
        // Skip the title input's blinking caret, include labels, card fills and controls.
        for y in (140..rect.bottom - 40).step_by(11) {
            for x in (30..rect.right - 30).step_by(11) {
                samples.push(GetPixel(dc, x, y).0);
            }
        }
        ReleaseDC(Some(hwnd), dc);
        samples
    }
}

fn damage_client(hwnd: HWND, synchronous: bool) {
    unsafe {
        let dc = GetDC(Some(hwnd));
        assert!(!dc.is_invalid());
        let brush = CreateSolidBrush(COLORREF(0x00ff00ff));
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect).unwrap();
        FillRect(dc, &rect, brush);
        let _ = DeleteObject(brush.into());
        ReleaseDC(Some(hwnd), dc);
        assert!(InvalidateRect(Some(hwnd), None, false).as_bool());
        if synchronous {
            // Windows can send WM_PAINT while an application callback is running. winit
            // then defers RedrawRequested until the callback returns; its eventual paint
            // must still know that the displayed pixels, not just the scene, were lost.
            assert!(UpdateWindow(hwnd).as_bool());
        }
    }
}

fn assert_restored(hwnd: HWND, original: &[u32], path: &str) {
    let restored = pixels(hwnd);
    assert_eq!(restored.len(), original.len(), "client size changed during {path}");
    let missing = restored.iter().zip(original).filter(|(a, b)| a != b).count();
    assert!(missing < 20, "{missing}/{} static samples were not restored after {path}", original.len());
    println!("{path}: {}/{} static samples restored", original.len() - missing, original.len());
}

#[test]
#[ignore = "uses Win32 painting on a private desktop; run separately"]
fn invalidated_editor_restores_static_controls() {
    let previous = unsafe { GetThreadDesktop(GetCurrentThreadId()).unwrap() };
    let access = DESKTOP_CREATEWINDOW.0 | DESKTOP_READOBJECTS.0 | DESKTOP_WRITEOBJECTS.0 | DESKTOP_ENUMERATE.0;
    let name = HSTRING::from(format!("fluentcal-repaint-{}", std::process::id()));
    let private = unsafe { CreateDesktopW(&name, None, None, Default::default(), access, None).unwrap() };
    unsafe { SetThreadDesktop(private).unwrap() };
    slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into())
        .with_winit_window_attributes_hook(window::attributes).select().unwrap();
    fluentcal_app::fonts::setup();
    let doc = Doc::from_value(&serde_json::json!({"version":1,"tasks":{},"settings":{}}));
    let palette = tokens(true, "#0078D4", None);
    let style = desk_style(&doc.settings.desk, &palette);
    let editor = Offline::new(doc, &Payload::new_on(Some("2026-12-04".into())), "2026-12-04", palette.clone()).unwrap();
    apply(&editor.window, &Look { tokens: &palette, desk: &style, reduce_motion: true, win11: true, scale: 1.0 });
    editor.window.window().set_size(slint::LogicalSize::new(560.0, 720.0));
    editor.window.show().unwrap();
    let w = editor.window.clone_strong();
    let step = Rc::new(Cell::new(0));
    let reference = Rc::new(RefCell::new(Vec::new()));
    let failure = Rc::new(RefCell::new(None));
    let result = failure.clone();
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(400), move || {
        let check = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let hwnd = window::hwnd(w.window()).expect("editor HWND");
            match step.get() {
                0 => {
                    let original = pixels(hwnd);
                    assert!(original.iter().any(|&p| p != original[0] && p != 0xffffffff), "editor was painted");
                    *reference.borrow_mut() = original;
                    damage_client(hwnd, false);
                }
                1 => {
                    assert_restored(hwnd, &reference.borrow(), "asynchronous WM_PAINT");
                    damage_client(hwnd, true);
                }
                2 => {
                    assert_restored(hwnd, &reference.borrow(), "synchronous UpdateWindow");
                    slint::quit_event_loop().unwrap();
                }
                _ => unreachable!(),
            }
        }));
        if let Err(e) = check {
            *result.borrow_mut() = Some(e);
            let _ = slint::quit_event_loop();
        }
        step.set(step.get() + 1);
    });
    slint::run_event_loop_until_quit().unwrap();
    timer.stop();
    editor.window.hide().unwrap();
    drop(timer);
    drop(editor);
    unsafe {
        // winit retains its message window until process exit, so changing the thread's
        // desktop can be refused here. The test process owns the private desktop.
        let _ = SetThreadDesktop(previous);
        let _ = CloseDesktop(private);
    }
    if let Some(e) = failure.borrow_mut().take() { std::panic::resume_unwind(e); };
}
