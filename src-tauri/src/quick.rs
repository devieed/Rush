//! Detect Explorer folder / Desktop context for type-to-filter.
//!
//! Listary-style: keep the current folder cached off the hot path. The keyboard
//! hook only does cheap class/focus checks and reads the cache — never heavy COM.

use crate::config::QuickType;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct TypeContext {
    pub path: String,
    pub title: String,
    /// Explorer/Desktop top-level HWND used to dock the palette.
    pub hwnd: isize,
    pub dock: bool,
}

#[derive(Debug, Clone)]
struct CacheEntry {
    hwnd: isize,
    path: String,
    title: String,
    #[allow(dead_code)]
    dock: bool,
    at: Instant,
}

static CACHE: Lazy<Mutex<Option<CacheEntry>>> = Lazy::new(|| Mutex::new(None));

pub fn init_com() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        let _ = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
    }
}

/// Refresh the Explorer/Desktop folder cache. Safe to call from a timer; not from the LL hook body.
pub fn refresh_cache(cfg: &QuickType) {
    if !cfg.enabled {
        *CACHE.lock() = None;
        return;
    }
    #[cfg(windows)]
    {
        let Some(entry) = resolve_foreground(cfg) else {
            return;
        };
        *CACHE.lock() = Some(entry);
    }
    #[cfg(not(windows))]
    {
        let _ = cfg;
    }
}

/// Lightweight peek for the keyboard hook. Avoids ShellWindows/COM.
pub fn current_type_context(cfg: &QuickType) -> Option<TypeContext> {
    if !cfg.enabled {
        return None;
    }
    #[cfg(windows)]
    {
        return peek_context(cfg);
    }
    #[cfg(not(windows))]
    {
        let _ = cfg;
        None
    }
}

/// Re-resolve path for an already-shown quick palette (after the key was swallowed).
/// Uses the Explorer HWND captured before Rush took focus.
pub fn resolve_context(cfg: &QuickType, hwnd: isize) -> Option<TypeContext> {
    if !cfg.enabled || hwnd == 0 {
        return None;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::HWND;
        let hwnd = hwnd as HWND;
        let class = class_name(hwnd);
        let desktop = class == "Progman" || class == "WorkerW";
        let explorer = class == "CabinetWClass" || class == "ExploreWClass";
        if desktop {
            if !cfg.allow_desktop {
                return None;
            }
            let path = desktop_dir()?;
            let path_str = path.to_string_lossy().to_string();
            if path_blocked(&path_str, &cfg.blocked_paths) {
                return None;
            }
            let entry = CacheEntry {
                hwnd: hwnd as isize,
                path: path_str.clone(),
                title: "桌面".into(),
                dock: false,
                at: Instant::now(),
            };
            *CACHE.lock() = Some(entry.clone());
            return Some(TypeContext {
                path: entry.path,
                title: entry.title,
                hwnd: entry.hwnd,
                dock: false,
            });
        }
        if !explorer {
            return None;
        }
        let path = explorer_path(hwnd)?;
        let path_str = path.to_string_lossy().to_string();
        if path_blocked(&path_str, &cfg.blocked_paths) {
            return None;
        }
        let entry = CacheEntry {
            hwnd: hwnd as isize,
            path: path_str,
            title: folder_title(&path),
            dock: true,
            at: Instant::now(),
        };
        *CACHE.lock() = Some(entry.clone());
        Some(TypeContext {
            path: entry.path,
            title: entry.title,
            hwnd: entry.hwnd,
            dock: true,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (cfg, hwnd);
        None
    }
}

pub fn path_blocked(path: &str, blocked: &[String]) -> bool {
    let p = norm_path(path);
    blocked.iter().any(|b| covers(&p, &norm_path(b)))
}

fn covers(path: &str, block: &str) -> bool {
    if block.is_empty() {
        return false;
    }
    if path == block {
        return true;
    }
    let prefix = if block.ends_with('\\') {
        block.to_string()
    } else {
        format!("{block}\\")
    };
    path.starts_with(&prefix)
}

fn norm_path(p: &str) -> String {
    let mut s = p.trim().trim_matches('"').replace('/', "\\");
    if s.len() == 2 && s.as_bytes().get(1) == Some(&b':') {
        s.push('\\');
    }
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s.to_ascii_lowercase()
}

#[cfg(windows)]
fn peek_context(cfg: &QuickType) -> Option<TypeContext> {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    unsafe {
        let fg: HWND = GetForegroundWindow();
        if fg.is_null() {
            return None;
        }
        let class = class_name(fg);
        let desktop = class == "Progman" || class == "WorkerW";
        let explorer = class == "CabinetWClass" || class == "ExploreWClass";
        if !desktop && !explorer {
            return None;
        }
        if focus_is_editor(fg) {
            return None;
        }
        if desktop && !cfg.allow_desktop {
            return None;
        }

        let hwnd = fg as isize;
        if let Some(cache) = CACHE.lock().clone() {
            if hwnd_same(cache.hwnd, hwnd) && cache.at.elapsed().as_secs() < 3 {
                if !cache.path.is_empty() && path_blocked(&cache.path, &cfg.blocked_paths) {
                    return None;
                }
                return Some(TypeContext {
                    path: cache.path,
                    title: cache.title,
                    hwnd,
                    dock: explorer,
                });
            }
        }

        // Cache miss: still swallow the key like Listary. Path is filled in right after show.
        if desktop {
            let path = desktop_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            if !path.is_empty() && path_blocked(&path, &cfg.blocked_paths) {
                return None;
            }
            return Some(TypeContext {
                path,
                title: "桌面".into(),
                hwnd,
                dock: false,
            });
        }

        let title = {
            let t = window_title(fg);
            if t.is_empty() {
                "当前文件夹".into()
            } else {
                t
            }
        };
        Some(TypeContext {
            path: String::new(),
            title,
            hwnd,
            dock: true,
        })
    }
}

#[cfg(windows)]
fn resolve_foreground(cfg: &QuickType) -> Option<CacheEntry> {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    unsafe {
        let fg: HWND = GetForegroundWindow();
        if fg.is_null() {
            return None;
        }
        let class = class_name(fg);
        let desktop = class == "Progman" || class == "WorkerW";
        let explorer = class == "CabinetWClass" || class == "ExploreWClass";
        if !desktop && !explorer {
            return None;
        }
        if focus_is_editor(fg) {
            return None;
        }

        if desktop {
            if !cfg.allow_desktop {
                return None;
            }
            let path = desktop_dir()?;
            let path_str = path.to_string_lossy().to_string();
            if path_blocked(&path_str, &cfg.blocked_paths) {
                return None;
            }
            return Some(CacheEntry {
                hwnd: fg as isize,
                path: path_str,
                title: "桌面".into(),
                dock: false,
                at: Instant::now(),
            });
        }

        let path = explorer_path(fg)?;
        let path_str = path.to_string_lossy().to_string();
        if path_blocked(&path_str, &cfg.blocked_paths) {
            return None;
        }
        Some(CacheEntry {
            hwnd: fg as isize,
            path: path_str,
            title: folder_title(&path),
            dock: true,
            at: Instant::now(),
        })
    }
}

#[cfg(windows)]
fn window_title(hwnd: windows_sys::Win32::Foundation::HWND) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    unsafe {
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n <= 0 {
            return String::new();
        }
        let title = String::from_utf16_lossy(&buf[..n as usize]);
        title
            .split(" - ")
            .next()
            .unwrap_or(&title)
            .trim()
            .to_string()
    }
}

#[cfg(windows)]
fn folder_title(path: &Path) -> String {
    let s = path.to_string_lossy();
    let raw = s.trim_end_matches('\\');
    if raw.len() == 2 && raw.as_bytes().get(1) == Some(&b':') {
        return format!("{raw}\\");
    }
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| s.to_string())
}

#[cfg(windows)]
fn focus_is_editor(fg: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetGUIThreadInfo, GetWindowRect, GetWindowThreadProcessId, GUITHREADINFO,
    };

    unsafe {
        let tid = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        let mut info: GUITHREADINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(tid, &mut info) == 0 || info.hwndFocus.is_null() {
            return false;
        }
        let class = class_name(info.hwndFocus).to_ascii_lowercase();
        if class == "edit" || class.starts_with("richedit") || class.contains("combobox") {
            return true;
        }
        if class == "syslistview32" || class == "directuihwnd" || class == "shelldll_defview" {
            return false;
        }
        let mut rect: RECT = std::mem::zeroed();
        let mut short_bar = false;
        if GetWindowRect(info.hwndFocus, &mut rect) != 0 {
            let h = rect.bottom - rect.top;
            let w = rect.right - rect.left;
            // Address and search bars are short strips. The Win11 file list is a tall InputSite.
            short_bar = (1..96).contains(&h) && w >= 160;
        }
        if class.contains("search") || class.contains("address") || class.contains("breadcrumb") {
            return true;
        }
        if class.contains("inputsite") || class.contains("desktopchildsite") {
            return short_bar;
        }
        short_bar
    }
}

#[cfg(windows)]
fn class_name(hwnd: windows_sys::Win32::Foundation::HWND) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
    unsafe {
        let mut buf = [0u16; 128];
        let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

#[cfg(windows)]
fn desktop_dir() -> Option<PathBuf> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{SHGetKnownFolderPath, FOLDERID_Desktop};
    unsafe {
        let mut raw = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_Desktop, 0, std::ptr::null_mut(), &mut raw);
        if hr < 0 || raw.is_null() {
            return None;
        }
        let path = utf16_lossy(raw);
        CoTaskMemFree(raw as *const _);
        if path.is_empty() {
            None
        } else {
            Some(PathBuf::from(path))
        }
    }
}

#[cfg(windows)]
fn utf16_lossy(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let mut len = 0usize;
        while *p.add(len) != 0 {
            len += 1;
            if len > 4096 {
                break;
            }
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    }
}

#[cfg(windows)]
fn hwnd_same(shell_hwnd: isize, fg: isize) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};
    if shell_hwnd == 0 || fg == 0 {
        return false;
    }
    if shell_hwnd == fg || (shell_hwnd as u32) == (fg as u32) {
        return true;
    }
    unsafe {
        let root = GetAncestor(fg as HWND, GA_ROOT);
        if !root.is_null() && (root as isize == shell_hwnd || (root as isize as u32) == shell_hwnd as u32) {
            return true;
        }
        let shell_root = GetAncestor(shell_hwnd as HWND, GA_ROOT);
        if !shell_root.is_null()
            && (shell_root as isize == fg || (!root.is_null() && shell_root == root))
        {
            return true;
        }
    }
    false
}

#[cfg(windows)]
unsafe fn com_release(p: *mut core::ffi::c_void) {
    if p.is_null() {
        return;
    }
    #[repr(C)]
    struct Head {
        _qi: usize,
        _add: usize,
        release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
    }
    let vtbl = *(p as *const *const Head);
    ((*vtbl).release)(p);
}

#[cfg(windows)]
unsafe fn com_qi(p: *mut core::ffi::c_void, iid: &windows_sys::core::GUID) -> *mut core::ffi::c_void {
    if p.is_null() {
        return std::ptr::null_mut();
    }
    #[repr(C)]
    struct Head {
        qi: unsafe extern "system" fn(
            *mut core::ffi::c_void,
            *const windows_sys::core::GUID,
            *mut *mut core::ffi::c_void,
        ) -> i32,
    }
    let vtbl = *(p as *const *const Head);
    let mut out = std::ptr::null_mut();
    if ((*vtbl).qi)(p, iid, &mut out) < 0 {
        std::ptr::null_mut()
    } else {
        out
    }
}

/// Active Explorer tab, via the shell view's folder PIDL. LocationURL is often the wrong tab.
#[cfg(windows)]
unsafe fn active_view_path(disp: *mut core::ffi::c_void) -> Option<PathBuf> {
    use std::ptr::null_mut;
    use windows_sys::core::GUID;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows_sys::Win32::UI::Shell::{SHGetIDListFromObject, SHGetNameFromIDList, SIGDN_FILESYSPATH};

    const IID_ISERVICEPROVIDER: GUID = GUID::from_u128(0x6D5140C1_281B_11CF_AE22_08002B2E1262);
    const SID_STOPLEVELBROWSER: GUID = GUID::from_u128(0x4C96BE40_915C_11CF_99D3_00AA004AE837);
    const IID_ISHELLBROWSER: GUID = GUID::from_u128(0x000214E2_0000_0000_C000_000000000046);
    const IID_IFOLDERVIEW: GUID = GUID::from_u128(0xCDE725B0_CCC9_4519_917E_325D72FAB4CE);
    const IID_IPERSISTFOLDER2: GUID = GUID::from_u128(0x1AC3D9F0_175C_11D1_95BE_00609797EA4F);

    let sp = com_qi(disp, &IID_ISERVICEPROVIDER);
    if sp.is_null() {
        return None;
    }
    #[repr(C)]
    struct SpVtbl {
        _qi: usize,
        _add: usize,
        _rel: usize,
        query_service: unsafe extern "system" fn(
            *mut core::ffi::c_void,
            *const GUID,
            *const GUID,
            *mut *mut core::ffi::c_void,
        ) -> i32,
    }
    let sp_vt = *(sp as *const *const SpVtbl);
    let mut browser = null_mut();
    let hr = ((*sp_vt).query_service)(sp, &SID_STOPLEVELBROWSER, &IID_ISHELLBROWSER, &mut browser);
    com_release(sp);
    if hr < 0 || browser.is_null() {
        return None;
    }

    #[repr(C)]
    struct BrowserVtbl {
        _reserved: [usize; 15],
        query_active_shell_view: unsafe extern "system" fn(*mut core::ffi::c_void, *mut *mut core::ffi::c_void) -> i32,
    }
    let browser_vt = *(browser as *const *const BrowserVtbl);
    let mut view = null_mut();
    let hr = ((*browser_vt).query_active_shell_view)(browser, &mut view);
    com_release(browser);
    if hr < 0 || view.is_null() {
        return None;
    }

    let mut pidl: *mut ITEMIDLIST = null_mut();
    let folder_view = com_qi(view, &IID_IFOLDERVIEW);
    if !folder_view.is_null() {
        #[repr(C)]
        struct FolderViewVtbl {
            _reserved: [usize; 5],
            get_folder: unsafe extern "system" fn(
                *mut core::ffi::c_void,
                *const GUID,
                *mut *mut core::ffi::c_void,
            ) -> i32,
        }
        let fv = *(folder_view as *const *const FolderViewVtbl);
        let mut persist = null_mut();
        let hr = ((*fv).get_folder)(folder_view, &IID_IPERSISTFOLDER2, &mut persist);
        com_release(folder_view);
        if hr >= 0 && !persist.is_null() {
            #[repr(C)]
            struct PersistVtbl {
                _reserved: [usize; 5],
                get_cur_folder: unsafe extern "system" fn(*mut core::ffi::c_void, *mut *mut ITEMIDLIST) -> i32,
            }
            let pv = *(persist as *const *const PersistVtbl);
            let hr = ((*pv).get_cur_folder)(persist, &mut pidl);
            com_release(persist);
            if hr < 0 {
                pidl = null_mut();
            }
        }
    }
    if pidl.is_null() {
        let _ = SHGetIDListFromObject(view, &mut pidl);
    }
    com_release(view);
    if pidl.is_null() {
        return None;
    }
    let mut name = null_mut();
    let hr = SHGetNameFromIDList(pidl, SIGDN_FILESYSPATH, &mut name);
    CoTaskMemFree(pidl as *const core::ffi::c_void);
    if hr < 0 || name.is_null() {
        if !name.is_null() {
            CoTaskMemFree(name as *const core::ffi::c_void);
        }
        return None;
    }
    let path = utf16_lossy(name);
    CoTaskMemFree(name as *const _);
    if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

#[cfg(windows)]
fn explorer_path(foreground: windows_sys::Win32::Foundation::HWND) -> Option<PathBuf> {
    use std::cell::RefCell;
    use std::time::{Duration, Instant};
    struct Slot {
        hwnd: isize,
        at: Instant,
        path: Option<PathBuf>,
    }
    thread_local! {
        static LAST: RefCell<Option<Slot>> = const { RefCell::new(None) };
    }
    let key = foreground as isize;
    let cached = LAST.with(|slot| {
        slot.borrow().as_ref().and_then(|slot| {
            if slot.hwnd == key && slot.at.elapsed() < Duration::from_millis(350) {
                Some(slot.path.clone())
            } else {
                None
            }
        })
    });
    if let Some(path) = cached {
        return path;
    }
    let path = explorer_path_inner(foreground);
    LAST.with(|slot| {
        *slot.borrow_mut() = Some(Slot {
            hwnd: key,
            at: Instant::now(),
            path: path.clone(),
        });
    });
    path
}

#[cfg(windows)]
fn explorer_path_inner(foreground: windows_sys::Win32::Foundation::HWND) -> Option<PathBuf> {
    use windows_sys::Win32::Foundation::SysStringLen;
    use windows_sys::Win32::System::Com::{
        CoCreateInstance, CLSCTX_ALL, DISPATCH_PROPERTYGET, DISPPARAMS,
    };
    use windows_sys::Win32::System::Variant::{VariantClear, VARIANT, VT_BSTR, VT_DISPATCH, VT_I4};
    use windows_sys::core::GUID;

    const CLSID_SHELL_WINDOWS: GUID = GUID::from_u128(0x9BA05972_F6A8_11CF_A442_00A0C90A8F39);
    const IID_SHELL_WINDOWS: GUID = GUID::from_u128(0x85CB6900_4D95_11CF_960C_0080C7F4EE85);
    const GUID_NULL: GUID = GUID::from_u128(0);

    #[repr(C)]
    struct Vtbl {
        query_interface: unsafe extern "system" fn(
            *mut core::ffi::c_void,
            *const GUID,
            *mut *mut core::ffi::c_void,
        ) -> i32,
        add_ref: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
        release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
        _gtic: usize,
        _gti: usize,
        get_ids: unsafe extern "system" fn(
            *mut core::ffi::c_void,
            *const GUID,
            *mut *mut u16,
            u32,
            u32,
            *mut i32,
        ) -> i32,
        invoke: unsafe extern "system" fn(
            *mut core::ffi::c_void,
            i32,
            *const GUID,
            u32,
            u16,
            *const DISPPARAMS,
            *mut VARIANT,
            *mut core::ffi::c_void,
            *mut u32,
        ) -> i32,
        get_count: unsafe extern "system" fn(*mut core::ffi::c_void, *mut i32) -> i32,
        item: unsafe extern "system" fn(
            *mut core::ffi::c_void,
            VARIANT,
            *mut *mut core::ffi::c_void,
        ) -> i32,
    }

    unsafe fn release(ptr: *mut core::ffi::c_void) {
        if ptr.is_null() {
            return;
        }
        let vtbl = *(ptr as *const *const Vtbl);
        ((*vtbl).release)(ptr);
    }

    unsafe fn shell_ptr() -> *mut core::ffi::c_void {
        // Create fresh each refresh — a long-lived ShellWindows pointer goes stale on Win11.
        let mut ptr = std::ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_SHELL_WINDOWS,
            std::ptr::null_mut(),
            CLSCTX_ALL,
            &IID_SHELL_WINDOWS,
            &mut ptr,
        );
        if hr < 0 || ptr.is_null() {
            std::ptr::null_mut()
        } else {
            ptr
        }
    }

    unsafe fn prop(disp: *mut core::ffi::c_void, name: &str) -> Option<VARIANT> {
        if disp.is_null() {
            return None;
        }
        let vtbl = *(disp as *const *const Vtbl);
        let mut wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut name_ptr = wide.as_mut_ptr();
        let mut id = 0i32;
        let hr = ((*vtbl).get_ids)(disp, &GUID_NULL, &mut name_ptr, 1, 0x400, &mut id);
        if hr < 0 {
            return None;
        }
        let params = DISPPARAMS {
            rgvarg: std::ptr::null_mut(),
            rgdispidNamedArgs: std::ptr::null_mut(),
            cArgs: 0,
            cNamedArgs: 0,
        };
        let mut result: VARIANT = std::mem::zeroed();
        let hr = ((*vtbl).invoke)(
            disp,
            id,
            &GUID_NULL,
            0x400,
            DISPATCH_PROPERTYGET,
            &params,
            &mut result,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        if hr < 0 {
            return None;
        }
        Some(result)
    }

    unsafe fn prop_dispatch(disp: *mut core::ffi::c_void, name: &str) -> Option<*mut core::ffi::c_void> {
        let mut value = prop(disp, name)?;
        let ptr = if value.Anonymous.Anonymous.vt == VT_DISPATCH {
            let ptr = value.Anonymous.Anonymous.Anonymous.pdispVal;
            if !ptr.is_null() {
                let vtbl = *(ptr as *const *const Vtbl);
                ((*vtbl).add_ref)(ptr);
            }
            ptr
        } else {
            std::ptr::null_mut()
        };
        let _ = VariantClear(&mut value);
        if ptr.is_null() {
            None
        } else {
            Some(ptr)
        }
    }

    unsafe fn bstr_value(value: &VARIANT) -> Option<String> {
        if value.Anonymous.Anonymous.vt != VT_BSTR {
            return None;
        }
        let bstr = value.Anonymous.Anonymous.Anonymous.bstrVal;
        if bstr.is_null() {
            return None;
        }
        let len = SysStringLen(bstr) as usize;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(bstr, len));
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }

    unsafe fn folder_item_path(disp: *mut core::ffi::c_void) -> Option<PathBuf> {
        let doc = prop_dispatch(disp, "Document")?;
        let folder = prop_dispatch(doc, "Folder");
        release(doc);
        let folder = folder?;
        let item = prop_dispatch(folder, "Self");
        release(folder);
        let item = item?;
        let path_var = prop(item, "Path");
        release(item);
        let mut path_var = path_var?;
        let text = bstr_value(&path_var);
        let _ = VariantClear(&mut path_var);
        let path = PathBuf::from(text?.trim());
        if path.as_os_str().is_empty() {
            None
        } else {
            Some(path)
        }
    }

    unsafe fn hwnd_value(value: &VARIANT) -> Option<isize> {
        let vt = value.Anonymous.Anonymous.vt;
        // ShellWindows often returns HWND as VT_I4; keep the low 32 bits on x64.
        if vt == VT_I4 {
            Some(value.Anonymous.Anonymous.Anonymous.lVal as u32 as isize)
        } else if vt == 19 {
            Some(value.Anonymous.Anonymous.Anonymous.ulVal as isize)
        } else if vt == 20 || vt == 21 {
            Some(value.Anonymous.Anonymous.Anonymous.llVal as isize)
        } else {
            None
        }
    }

    fn accept_folder(path: PathBuf) -> Option<PathBuf> {
        if path.is_dir() {
            return Some(path);
        }
        let s = path.to_string_lossy();
        if s.len() >= 3 && s.as_bytes().get(1) == Some(&b':') {
            let mut p = PathBuf::from(s.as_ref());
            if p.is_dir() {
                return Some(p);
            }
            // Drive root like "D:" → "D:\"
            if s.len() == 2 {
                p.push("\\");
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
        if s.starts_with("\\\\") && path.exists() {
            return Some(path);
        }
        None
    }

    unsafe fn filesystem_dir(disp: *mut core::ffi::c_void, url: Option<&str>) -> Option<PathBuf> {
        if let Some(path) = active_view_path(disp).and_then(accept_folder) {
            return Some(path);
        }
        if let Some(path) = folder_item_path(disp).and_then(accept_folder) {
            return Some(path);
        }
        if let Some(url) = url {
            if let Some(path) = file_url_to_path(url).and_then(accept_folder) {
                return Some(path);
            }
        }
        None
    }

    unsafe {
        let shell = shell_ptr();
        if shell.is_null() {
            return None;
        }
        let vtbl = *(shell as *const *const Vtbl);
        let mut count = 0i32;
        if ((*vtbl).get_count)(shell, &mut count) < 0 || count <= 0 {
            release(shell);
            return None;
        }
        let want = foreground as isize;
        let mut matched: Option<PathBuf> = None;
        let mut only: Option<PathBuf> = None;
        let mut dirs = 0u32;
        for i in 0..count {
            let mut index: VARIANT = std::mem::zeroed();
            index.Anonymous.Anonymous.vt = VT_I4;
            index.Anonymous.Anonymous.Anonymous.lVal = i;
            let mut disp = std::ptr::null_mut();
            if ((*vtbl).item)(shell, index, &mut disp) < 0 || disp.is_null() {
                continue;
            }
            let hwnd_var = prop(disp, "HWND");
            let url_var = prop(disp, "LocationURL");
            let hwnd = hwnd_var.and_then(|mut v| {
                let value = hwnd_value(&v);
                let _ = VariantClear(&mut v);
                value
            });
            let url = url_var.and_then(|mut v| {
                let text = bstr_value(&v);
                let _ = VariantClear(&mut v);
                text
            });
            let path = filesystem_dir(disp, url.as_deref());
            release(disp);

            if hwnd.map(|h| hwnd_same(h, want)).unwrap_or(false) {
                matched = path;
                break;
            }
            if let Some(path) = path {
                dirs += 1;
                only = Some(path);
            }
        }
        release(shell);
        matched.or_else(|| if dirs == 1 { only } else { None })
    }
}

#[cfg(windows)]
fn file_url_to_path(url: &str) -> Option<PathBuf> {
    let u = url.trim();
    let rest = if let Some(r) = u.strip_prefix("file:///") {
        r
    } else if let Some(r) = u.strip_prefix("file://localhost/") {
        r
    } else if let Some(r) = u.strip_prefix("file://") {
        r
    } else {
        return None;
    };
    let decoded = percent_decode(rest).replace('/', "\\");
    let mut path = decoded;
    if path.len() >= 2 && path.as_bytes()[1] == b':' {
        if path.len() == 2 {
            path.push('\\');
        }
        Some(PathBuf::from(path))
    } else if path.starts_with("\\\\") {
        Some(PathBuf::from(path))
    } else {
        None
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(
                std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""),
                16,
            ) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
