//! Multi-tap summon gesture via a low-level keyboard hook (Windows).
//! Other platforms: no-op stub for now.

use crate::config::{QuickType, SummonGesture};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

static HOOK_HANDLE: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());

static APP: Lazy<Mutex<Option<AppHandle>>> = Lazy::new(|| Mutex::new(None));
static GESTURE: Lazy<Mutex<SummonGesture>> = Lazy::new(|| Mutex::new(SummonGesture::default()));
static CAPTURING: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct TapMachine {
    down: bool,
    dirty: bool,
    count: u32,
    last: Option<Instant>,
}

static MACHINE: Lazy<Mutex<TapMachine>> = Lazy::new(|| Mutex::new(TapMachine::default()));
static QUICK: Lazy<Mutex<QuickType>> = Lazy::new(|| Mutex::new(QuickType::default()));
static HELD: Lazy<Mutex<HashSet<u32>>> = Lazy::new(|| Mutex::new(HashSet::new()));
static QUICK_FOLLOW: AtomicBool = AtomicBool::new(false);
static QUICK_FOLLOW_UNTIL: Lazy<Mutex<Option<Instant>>> = Lazy::new(|| Mutex::new(None));

pub fn set_app_handle(app: AppHandle) {
    *APP.lock() = Some(app);
}

pub fn update_gesture(g: SummonGesture) {
    *GESTURE.lock() = g;
    let mut m = MACHINE.lock();
    *m = TapMachine::default();
}

pub fn update_quick(q: QuickType) {
    *QUICK.lock() = q;
}

pub fn start_capture() {
    CAPTURING.store(true, Ordering::SeqCst);
    let mut m = MACHINE.lock();
    *m = TapMachine::default();
}

pub fn cancel_capture() {
    CAPTURING.store(false, Ordering::SeqCst);
}

pub fn start_hook_thread() {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }

    #[cfg(windows)]
        std::thread::spawn(|| {
        crate::quick::init_com();
        if let Err(e) = windows_hook_loop() {
            eprintln!("[rush] gesture hook failed: {e}");
            RUNNING.store(false, Ordering::SeqCst);
        }
    });

    #[cfg(not(windows))]
    {
        RUNNING.store(false, Ordering::SeqCst);
        eprintln!("[rush] multi-tap gesture is Windows-only for now");
    }
}

fn fire_summon() {
    let gesture = GESTURE.lock().clone();
    if gesture.disable_in_fullscreen && is_foreground_fullscreen() {
        return;
    }
    let Some(app) = APP.lock().clone() else {
        return;
    };
    // Defer out of the LL-hook stack: SetForegroundWindow is unreliable inside the hook.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(16));
        show_and_focus_palette(&app, true);
        let _ = app.emit("palette-shown", ());
    });
}

/// Show the main palette and forcibly take foreground focus (Windows).
pub fn show_and_focus_palette(app: &AppHandle, reset_geometry: bool) {
    if let Some(state) = app.try_state::<crate::AppState>() {
        state.suppress_blur_hide.store(true, Ordering::SeqCst);
    }
    if let Some(window) = app.get_webview_window("main") {
        if reset_geometry {
            let _ = window.set_size(tauri::LogicalSize::new(664.0, 480.0));
            let _ = window.center();
        }
        let _ = window.show();
        let _ = window.unminimize();
        steal_focus(&window);
        let app2 = app.clone();
        std::thread::spawn(move || {
            for delay in [40u64, 120, 240] {
                std::thread::sleep(Duration::from_millis(delay));
                if let Some(win) = app2.get_webview_window("main") {
                    if win.is_visible().unwrap_or(false) {
                        steal_focus(&win);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(80));
            if let Some(state) = app2.try_state::<crate::AppState>() {
                state.suppress_blur_hide.store(false, Ordering::SeqCst);
            }
        });
    }
}

fn steal_focus(window: &tauri::WebviewWindow) {
    let _ = window.set_focus();
    #[cfg(windows)]
    {
        if let Ok(hwnd) = window.hwnd() {
            force_foreground(hwnd.0 as isize);
        }
    }
}

#[cfg(windows)]
fn force_foreground(target: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetActiveWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsWindow,
        SetForegroundWindow, ShowWindow, SW_SHOW,
    };

    unsafe {
        let hwnd = target as HWND;
        if hwnd.is_null() || IsWindow(hwnd) == 0 {
            return;
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        let fg = GetForegroundWindow();
        let fg_tid = if fg.is_null() {
            0
        } else {
            GetWindowThreadProcessId(fg, std::ptr::null_mut())
        };
        let target_tid = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        let cur_tid = GetCurrentThreadId();
        let mut attached_fg = false;
        let mut attached_target = false;
        if fg_tid != 0 && fg_tid != cur_tid {
            attached_fg = AttachThreadInput(cur_tid, fg_tid, 1) != 0;
        }
        if target_tid != 0 && target_tid != cur_tid && target_tid != fg_tid {
            attached_target = AttachThreadInput(cur_tid, target_tid, 1) != 0;
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetActiveWindow(hwnd);
        if attached_target {
            let _ = AttachThreadInput(cur_tid, target_tid, 0);
        }
        if attached_fg {
            let _ = AttachThreadInput(cur_tid, fg_tid, 0);
        }
        // Fallback: momentary Alt allows SetForegroundWindow on stubborn desktops.
        if GetForegroundWindow() != hwnd {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
                keybd_event, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, VK_MENU,
            };
            keybd_event(VK_MENU as u8, 0, KEYEVENTF_EXTENDEDKEY, 0);
            keybd_event(VK_MENU as u8, 0, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP, 0);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetActiveWindow(hwnd);
        }
    }
}

pub fn should_block_for_fullscreen() -> bool {
    let gesture = GESTURE.lock();
    gesture.disable_in_fullscreen && is_foreground_fullscreen()
}

fn is_foreground_fullscreen() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{HWND, RECT};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
            GWL_STYLE, SM_CXSCREEN, SM_CYSCREEN,
        };

        unsafe {
            let hwnd: HWND = GetForegroundWindow();
            if hwnd.is_null() {
                return false;
            }
            let mut buf = [0u16; 64];
            let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if n > 0 {
                let class = String::from_utf16_lossy(&buf[..n as usize]);
                // Desktop, Explorer and the taskbar are not exclusive-fullscreen games.
                if matches!(
                    class.as_str(),
                    "Progman" | "WorkerW" | "CabinetWClass" | "Shell_TrayWnd" | "NotifyIconOverflowWindow"
                ) {
                    return false;
                }
            }
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            const WS_CAPTION: u32 = 0x00C0_0000;
            const WS_MAXIMIZE: u32 = 0x0100_0000;
            // Maximized apps still have a title bar — don't treat them as fullscreen.
            if style & WS_CAPTION != 0 || style & WS_MAXIMIZE != 0 {
                return false;
            }
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd, &mut rect) == 0 {
                return false;
            }
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            let ww = rect.right - rect.left;
            let wh = rect.bottom - rect.top;
            ww >= sw - 8 && wh >= sh - 8
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn key_matches(configured: &str, vk: u32) -> bool {
    let c = configured.trim().to_ascii_lowercase();
    match c.as_str() {
        "ctrl" | "control" => vk == 0xA2 || vk == 0xA3 || vk == 0x11, // L/R/generic
        "alt" | "menu" => vk == 0xA4 || vk == 0xA5 || vk == 0x12,
        "shift" => vk == 0xA0 || vk == 0xA1 || vk == 0x10,
        "win" | "meta" | "super" => vk == 0x5B || vk == 0x5C,
        "space" => vk == 0x20,
        "capslock" | "caps" => vk == 0x14,
        "tab" => vk == 0x09,
        "esc" | "escape" => vk == 0x1B,
        other if other.len() == 1 => {
            let ch = other.chars().next().unwrap().to_ascii_uppercase() as u32;
            vk == ch
        }
        _ => false,
    }
}

fn on_key(vk: u32, is_down: bool) -> bool {
    let repeat = if is_down {
        !HELD.lock().insert(vk)
    } else {
        HELD.lock().remove(&vk);
        false
    };

    if CAPTURING.load(Ordering::SeqCst) {
        return false;
    }

    // Palette visible but webview lost/never got focus: Esc still closes it.
    if is_down && !repeat && vk == 0x1B && rush_palette_visible() && !rush_palette_focused() {
        if let Some(app) = APP.lock().clone() {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.hide();
            }
            let _ = app.emit("palette-dismissed", ());
        }
        QUICK_FOLLOW.store(false, Ordering::SeqCst);
        return true;
    }

    let gesture = GESTURE.lock().clone();
    if gesture.enabled && gesture.mode == "tap" && !repeat {
        let mut m = MACHINE.lock();
        let target = key_matches(&gesture.key, vk);

        if is_down {
            if target {
                if !m.down {
                    m.down = true;
                    m.dirty = false;
                }
            } else if m.down {
                m.dirty = true;
            }
        } else if target && m.down {
            m.down = false;
            if m.dirty {
                m.dirty = false;
            } else {
                let now = Instant::now();
                let window = Duration::from_millis(gesture.window_ms as u64);
                if let Some(last) = m.last {
                    if now.duration_since(last) > window {
                        m.count = 0;
                    }
                }
                m.count = m.count.saturating_add(1);
                m.last = Some(now);
                if m.count >= gesture.taps {
                    m.count = 0;
                    m.last = None;
                    drop(m);
                    fire_summon();
                }
            }
        }
    }

    if !is_down || repeat {
        return false;
    }
    if follow_quick_type(vk) {
        return true;
    }
    start_quick_type(vk)
}

fn typed_char(vk: u32) -> Option<char> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState};
        unsafe {
            if GetAsyncKeyState(0x11) < 0
                || GetAsyncKeyState(0x12) < 0
                || GetAsyncKeyState(0x5B) < 0
                || GetAsyncKeyState(0x5C) < 0
            {
                return None;
            }
            if (0x30..=0x39).contains(&vk) {
                return char::from_u32(vk);
            }
            if (0x41..=0x5A).contains(&vk) {
                let shift = GetAsyncKeyState(0x10) < 0;
                let caps = GetKeyState(0x14) & 1 != 0;
                let upper = shift ^ caps;
                let base = vk as u8;
                return Some(if upper { base as char } else { (base + 32) as char });
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        let _ = vk;
        None
    }
}

fn rush_palette_focused() -> bool {
    let Some(app) = APP.lock().clone() else {
        return false;
    };
    let Some(window) = app.get_webview_window("main") else {
        return false;
    };
    window.is_focused().unwrap_or(false)
}

fn rush_palette_visible() -> bool {
    let Some(app) = APP.lock().clone() else {
        return false;
    };
    let Some(window) = app.get_webview_window("main") else {
        return false;
    };
    window.is_visible().unwrap_or(false)
}

fn follow_quick_type(vk: u32) -> bool {
    if !QUICK_FOLLOW.load(Ordering::SeqCst) {
        return false;
    }
    let expired = match *QUICK_FOLLOW_UNTIL.lock() {
        Some(until) => Instant::now() > until,
        None => true,
    };
    if expired || rush_palette_focused() {
        QUICK_FOLLOW.store(false, Ordering::SeqCst);
        return false;
    }
    let Some(ch) = typed_char(vk) else {
        return false;
    };
    let Some(app) = APP.lock().clone() else {
        return false;
    };
    let _ = app.emit(
        "quick-append",
        serde_json::json!({ "ch": ch.to_string(), "force": true }),
    );
    true
}

fn start_quick_type(vk: u32) -> bool {
    if rush_palette_visible() {
        return false;
    }
    let Some(ch) = typed_char(vk) else {
        return false;
    };
    let cfg = QUICK.lock().clone();
    let Some(ctx) = crate::quick::current_type_context(&cfg) else {
        return false;
    };
    let Some(app) = APP.lock().clone() else {
        return false;
    };
    if let Some(window) = app.get_webview_window("main") {
        if ctx.dock && ctx.hwnd != 0 {
            dock_to_hwnd(&window, ctx.hwnd);
        } else {
            let _ = window.set_size(tauri::LogicalSize::new(664.0, 480.0));
            let _ = window.center();
        }
        show_and_focus_palette(&app, false);
        let _ = app.emit(
            "palette-shown",
            serde_json::json!({
                "quick": {
                    "path": ctx.path,
                    "title": ctx.title,
                    "seed": ch.to_string(),
                    "dock": ctx.dock,
                }
            }),
        );
        // Resolve folder path off the hook. Must use the Explorer HWND — Rush already stole focus.
        if ctx.dock {
            let app3 = app.clone();
            let hwnd = ctx.hwnd;
            let cfg2 = cfg.clone();
            std::thread::spawn(move || {
                crate::quick::init_com();
                if let Some(resolved) = crate::quick::resolve_context(&cfg2, hwnd) {
                    if !resolved.path.is_empty() {
                        let _ = app3.emit(
                            "quick-scope",
                            serde_json::json!({
                                "path": resolved.path,
                                "title": resolved.title,
                            }),
                        );
                    }
                }
            });
        }
        QUICK_FOLLOW.store(true, Ordering::SeqCst);
        *QUICK_FOLLOW_UNTIL.lock() = Some(Instant::now() + Duration::from_millis(900));
        return true;
    }
    false
}

#[cfg(windows)]
fn dock_to_hwnd(window: &tauri::WebviewWindow, hwnd: isize) {
    use tauri::{PhysicalPosition, PhysicalSize};
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;

    unsafe {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if hwnd == 0 || GetWindowRect(hwnd as HWND, &mut rect) == 0 {
            let _ = window.set_size(tauri::LogicalSize::new(664.0, 480.0));
            let _ = window.center();
            return;
        }
        let width = 520i32;
        let height = 400i32;
        let margin = 16i32;
        let mut x = rect.right - width - margin;
        let mut y = rect.bottom - height - margin;
        if x < rect.left + margin {
            x = rect.left + margin;
        }
        if y < rect.top + margin {
            y = rect.top + margin;
        }
        let _ = window.set_size(PhysicalSize::new(width as u32, height as u32));
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
}

#[cfg(not(windows))]
fn dock_to_hwnd(_window: &tauri::WebviewWindow, _hwnd: isize) {}

#[cfg(windows)]
fn windows_hook_loop() -> Result<(), String> {
    use std::ptr;
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
        UnhookWindowsHookEx, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
        WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            let info = &*(lparam as *const KBDLLHOOKSTRUCT);
            let vk = info.vkCode;
            let down = matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let up = matches!(wparam as u32, WM_KEYUP | WM_SYSKEYUP);
            if (down || up) && on_key(vk, down) {
                return 1;
            }
        }
        CallNextHookEx(HOOK_HANDLE.load(Ordering::SeqCst), code, wparam, lparam)
    }

    unsafe {
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), ptr::null_mut(), 0);
        if hook.is_null() {
            return Err("SetWindowsHookExW failed".into());
        }
        HOOK_HANDLE.store(hook, Ordering::SeqCst);

        // Keep current Explorer/Desktop folder warm so the LL hook never does COM.
        unsafe extern "system" fn cache_timer(
            _: windows_sys::Win32::Foundation::HWND,
            _: u32,
            _: usize,
            _: u32,
        ) {
            let cfg = QUICK.lock().clone();
            crate::quick::refresh_cache(&cfg);
        }
        use windows_sys::Win32::UI::WindowsAndMessaging::SetTimer;
        let _ = SetTimer(ptr::null_mut(), 1, 120, Some(cache_timer));

        let mut msg = MSG {
            hwnd: ptr::null_mut(),
            message: 0,
            wParam: 0,
            lParam: 0,
            time: 0,
            pt: windows_sys::Win32::Foundation::POINT { x: 0, y: 0 },
        };
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        UnhookWindowsHookEx(hook);
        HOOK_HANDLE.store(ptr::null_mut(), Ordering::SeqCst);
    }
    Ok(())
}
