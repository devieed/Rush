mod config;
mod gesture;
mod i18n;
mod index;
mod quick;
mod shell_menu;

use config::{
    config_file_path_string, load_config, normalize_config, roots_from_config, save_config,
    AppConfig, SummonGesture,
};
use index::{IndexService, RuntimeRules, SearchHit};
use serde::Serialize;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_global_shortcut::{Builder as ShortcutBuilder, GlobalShortcutExt, ShortcutState};
use tauri_plugin_opener::OpenerExt;

pub struct AppState {
    pub index_service: Arc<IndexService>,
    pub suppress_blur_hide: AtomicBool,
    pub hide_on_blur: AtomicBool,
}

#[derive(Serialize, Clone)]
struct IndexStatus {
    count: usize,
    scanning: bool,
}

#[tauri::command]
fn search(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
    scope: Option<String>,
) -> Vec<SearchHit> {
    let cfg = load_config();
    let limit = limit.unwrap_or(cfg.max_results as usize).clamp(1, 100);
    if let Some(scope) = scope.filter(|s| !s.trim().is_empty()) {
        return state
            .index_service
            .index
            .search_scoped(&query, scope.trim(), limit);
    }
    state.index_service.index.search(&query, limit)
}

#[tauri::command]
fn index_status(state: State<'_, AppState>) -> IndexStatus {
    IndexStatus {
        count: state.index_service.index.len(),
        scanning: state.index_service.index.is_scanning(),
    }
}

#[tauri::command]
fn open_path(app: AppHandle, state: State<'_, AppState>, path: String) -> Result<(), String> {
    state.suppress_blur_hide.store(true, Ordering::SeqCst);
    let p = Path::new(&path);
    if p.is_dir() {
        open_folder_path(&path)?;
    } else {
        app.opener()
            .open_path(path.clone(), None::<&str>)
            .map_err(|e| e.to_string())?;
    }
    state.index_service.index.touch_recent(&path);
    let _ = app.emit("index-updated", ());
    Ok(())
}

#[tauri::command]
fn reveal_path(app: AppHandle, state: State<'_, AppState>, path: String) -> Result<(), String> {
    state.suppress_blur_hide.store(true, Ordering::SeqCst);
    reveal_in_file_manager(&path)?;
    state.index_service.index.touch_recent(&path);
    let _ = app.emit("index-updated", ());
    Ok(())
}

#[tauri::command]
fn hide_window(app: AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("main") {
        window.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn resize_palette(app: AppHandle, width: f64, height: f64) -> Result<(), String> {
    use tauri::LogicalSize;
    if let Some(window) = app.get_webview_window("main") {
        let w = width.clamp(480.0, 900.0);
        let h = height.clamp(120.0, 720.0);
        window
            .set_size(LogicalSize::new(w, h))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn reset_palette_position(app: AppHandle) -> Result<(), String> {
    use tauri::LogicalSize;
    if let Some(window) = app.get_webview_window("main") {
        window
            .set_size(LogicalSize::new(664.0, 480.0))
            .map_err(|e| e.to_string())?;
        window.center().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn rebuild_index(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let cfg = load_config();
    let roots = roots_from_config(&cfg);
    state
        .index_service
        .rebuild(app, roots, &cfg.rescan_mode);
    Ok(())
}

#[tauri::command]
fn get_config() -> AppConfig {
    load_config()
}

#[tauri::command]
fn get_config_path() -> String {
    config_file_path_string()
}

#[tauri::command]
fn save_app_config(app: AppHandle, config: AppConfig) -> Result<AppConfig, String> {
    let cfg = normalize_config(config);
    save_config(&cfg)?;
    apply_summon_runtime(&app, &cfg.summon)?;
    apply_autostart(&app, cfg.launch_at_startup);
    apply_index_runtime(&app, &cfg);

    if let Some(state) = app.try_state::<AppState>() {
        state
            .hide_on_blur
            .store(cfg.hide_on_blur, Ordering::SeqCst);
    }
    gesture::update_quick(cfg.quick_type.clone());
    let _ = app.emit("config-updated", &cfg);
    Ok(cfg)
}

#[tauri::command]
fn open_settings_window(app: AppHandle) -> Result<(), String> {
    open_settings(&app)
}

#[tauri::command]
fn ack_tray_tip(app: AppHandle) -> Result<(), String> {
    let mut cfg = load_config();
    cfg.tray_tip_shown = true;
    cfg.first_launch_done = true;
    save_config(&cfg)?;
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.close();
    }
    Ok(())
}

#[tauri::command]
fn resolved_locale() -> String {
    i18n::resolve_locale(&load_config().locale).to_string()
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn start_gesture_capture() -> Result<(), String> {
    gesture::start_capture();
    Ok(())
}

#[tauri::command]
fn cancel_gesture_capture() -> Result<(), String> {
    gesture::cancel_capture();
    Ok(())
}

#[tauri::command]
fn list_shell_menu(
    app: AppHandle,
    path: String,
    extended: Option<bool>,
) -> Result<Vec<shell_menu::ShellMenuItem>, String> {
    let extended = extended.unwrap_or(false);
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(shell_menu::list(&path, extended));
    })
    .map_err(|e| e.to_string())?;
    rx.recv().map_err(|_| "读取快捷菜单被中断".to_string())?
}

#[tauri::command]
fn invoke_shell_menu(
    app: AppHandle,
    path: String,
    index_path: Option<Vec<u32>>,
    verb: Option<String>,
    extended: Option<bool>,
) -> Result<(), String> {
    let extended = extended.unwrap_or(false);
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(shell_menu::invoke(&path, index_path, verb, extended));
    })
    .map_err(|e| e.to_string())?;
    rx.recv().map_err(|_| "执行菜单被中断".to_string())?
}

#[tauri::command]
fn copy_path(path: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let status = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!("Set-Clipboard -Value '{}'", path.replace('\'', "''")),
            ])
            .status()
            .map_err(|e| e.to_string())?;
        if status.success() {
            return Ok(());
        }
        return Err("复制失败".into());
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        Err("copy not implemented on this platform yet".into())
    }
}

fn apply_index_runtime(app: &AppHandle, cfg: &AppConfig) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    state.index_service.index.set_rules(RuntimeRules {
        ignore_paths: cfg.ignore_paths.clone(),
        ignore_names: cfg.ignore_names.clone(),
        enable_type_filters: cfg.enable_type_filters,
    });
    let roots = roots_from_config(cfg);
    state.index_service.apply_rescan_policy(
        app.clone(),
        roots,
        &cfg.rescan_mode,
        cfg.rescan_interval_minutes,
    );
}

fn open_folder_path(path: &str) -> Result<(), String> {
    let cfg = load_config();
    if cfg.open_folder.enabled && !cfg.open_folder.path.trim().is_empty() {
        let args = cfg.open_folder.args.replace("%1", path);
        let mut cmd = Command::new(&cfg.open_folder.path);
        // naive split respecting simple quotes
        for arg in split_args(&args) {
            cmd.arg(arg);
        }
        cmd.spawn().map_err(|e| format!("打开文件夹失败：{e}"))?;
        return Ok(());
    }

    #[cfg(target_os = "windows")]
    {
        Command::new("explorer")
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = path;
        Err("open folder not supported".into())
    }
}

fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in s.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ' ' | '\t' if !in_quotes => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn reveal_in_file_manager(path: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer")
            .arg(format!("/select,{path}"))
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .args(["-R", path])
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        let parent = std::path::PathBuf::from(path)
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from(path));
        Command::new("xdg-open")
            .arg(parent)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = path;
        Err("reveal not supported on this platform".into())
    }
}

fn show_palette(app: &AppHandle) {
    if gesture::should_block_for_fullscreen() {
        return;
    }
    gesture::show_and_focus_palette(app, true);
    let _ = app.emit("palette-shown", ());
}

fn hide_palette(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
}

fn toggle_palette(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        match window.is_visible() {
            Ok(true) => hide_palette(app),
            _ => show_palette(app),
        }
    }
}

fn open_settings(app: &AppHandle) -> Result<(), String> {
    let cfg = load_config();
    let title = i18n::settings_window_title(&cfg.locale);

    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.set_title(title);
        let _ = win.show();
        let _ = win.set_focus();
        let _ = win.unminimize();
        return Ok(());
    }

    let win = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("settings.html".into()))
        .title(title)
        .inner_size(820.0, 640.0)
        .min_inner_size(680.0, 480.0)
        .resizable(true)
        .center()
        .build()
        .map_err(|e| e.to_string())?;

    let app_handle = app.clone();
    win.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            let cfg = load_config();
            if !cfg.tray_tip_shown {
                api.prevent_close();
                let _ = app_handle.emit("show-tray-tip", ());
            } else if !cfg.first_launch_done {
                let mut next = cfg;
                next.first_launch_done = true;
                let _ = save_config(&next);
            }
        }
    });
    Ok(())
}

fn shortcut_to_plugin_format(s: &str) -> String {
    s.replace(' ', "")
        .replace("Ctrl", "Control")
        .replace("Win", "Super")
        .to_lowercase()
        .replace("control", "ctrl")
}

fn apply_summon_runtime(app: &AppHandle, summon: &SummonGesture) -> Result<(), String> {
    let _ = app.global_shortcut().unregister_all();

    if !summon.enabled {
        let mut disabled = summon.clone();
        disabled.enabled = false;
        gesture::update_gesture(disabled);
        return Ok(());
    }

    if summon.mode == "tap" {
        gesture::update_gesture(summon.clone());
        return Ok(());
    }

    let mut idle = summon.clone();
    idle.mode = "shortcut".into();
    gesture::update_gesture(idle);

    let formatted = shortcut_to_plugin_format(&summon.shortcut);
    app.global_shortcut()
        .on_shortcut(formatted.as_str(), |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                toggle_palette(app);
            }
        })
        .map_err(|e| format!("注册组合键失败（可能被占用）：{e}"))?;
    Ok(())
}

fn apply_autostart(app: &AppHandle, enabled: bool) {
    let manager = app.autolaunch();
    let result = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };
    if let Err(e) = result {
        eprintln!("[rush] autostart: {e}");
    }
}

fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let cfg = load_config();
    let [show_l, settings_l, rebuild_l, quit_l] = i18n::tray_labels(&cfg.locale);
    let show_i = MenuItem::with_id(app, "show", show_l, true, None::<&str>)?;
    let settings_i = MenuItem::with_id(app, "settings", settings_l, true, None::<&str>)?;
    let rebuild_i = MenuItem::with_id(app, "rebuild", rebuild_l, true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_i = MenuItem::with_id(app, "quit", quit_l, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_i, &settings_i, &rebuild_i, &sep, &quit_i])?;

    let icon = app
        .default_window_icon()
        .cloned()
        .expect("window icon required for tray");

    TrayIconBuilder::new()
        .icon(icon)
        .menu(&menu)
        .tooltip("Rush")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_palette(app),
            "settings" => {
                let _ = open_settings(app);
            }
            "rebuild" => {
                if let Some(state) = app.try_state::<AppState>() {
                    let cfg = load_config();
                    let roots = roots_from_config(&cfg);
                    state
                        .index_service
                        .rebuild(app.clone(), roots, &cfg.rescan_mode);
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_palette(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let index_service = Arc::new(IndexService::new().expect("open index db"));

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(ShortcutBuilder::new().build())
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .manage(AppState {
            index_service: Arc::clone(&index_service),
            suppress_blur_hide: AtomicBool::new(false),
            hide_on_blur: AtomicBool::new(true),
        })
        .invoke_handler(tauri::generate_handler![
            search,
            index_status,
            open_path,
            reveal_path,
            hide_window,
            resize_palette,
            reset_palette_position,
            rebuild_index,
            get_config,
            get_config_path,
            save_app_config,
            open_settings_window,
            start_gesture_capture,
            cancel_gesture_capture,
            copy_path,
            list_shell_menu,
            invoke_shell_menu,
            ack_tray_tip,
            resolved_locale,
            quit_app
        ])
        .setup(move |app| {
            setup_tray(app)?;

            gesture::set_app_handle(app.handle().clone());
            gesture::start_hook_thread();

            let cfg = load_config();
            if let Some(state) = app.try_state::<AppState>() {
                state
                    .hide_on_blur
                    .store(cfg.hide_on_blur, Ordering::SeqCst);
            }
            index_service.index.set_rules(RuntimeRules {
                ignore_paths: cfg.ignore_paths.clone(),
                ignore_names: cfg.ignore_names.clone(),
                enable_type_filters: cfg.enable_type_filters,
            });

            gesture::update_quick(cfg.quick_type.clone());
            gesture::update_gesture(cfg.summon.clone());
            if let Err(e) = apply_summon_runtime(app.handle(), &cfg.summon) {
                eprintln!("[rush] apply summon failed: {e}");
            }
            apply_autostart(app.handle(), cfg.launch_at_startup);

            let roots = roots_from_config(&cfg);
            index_service.start(
                app.handle().clone(),
                roots,
                &cfg.rescan_mode,
                cfg.rescan_interval_minutes,
            );

            if let Some(window) = app.get_webview_window("main") {
                let app_handle = app.handle().clone();
                window.on_window_event(move |event| {
                    if let WindowEvent::Focused(false) = event {
                        if let Some(state) = app_handle.try_state::<AppState>() {
                            if state.suppress_blur_hide.load(Ordering::SeqCst) {
                                return;
                            }
                            if !state.hide_on_blur.load(Ordering::SeqCst) {
                                return;
                            }
                        }
                        if let Some(win) = app_handle.get_webview_window("main") {
                            let _ = win.hide();
                        }
                    }
                });
                let _ = window.hide();
            }

            // First launch: open settings as the welcome surface. Later launches stay in tray.
            if !cfg.first_launch_done {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(600));
                    let _ = open_settings(&handle);
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running rush");
}
