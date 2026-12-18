//! Read Explorer's own context menu and run one of its commands.
//! The palette draws the items itself; this does not open a system popup.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellMenuItem {
    pub label: String,
    pub enabled: bool,
    pub separator: bool,
    pub submenu: bool,
    /// Language-independent command name, when the shell provides one.
    pub verb: String,
    pub index_path: Vec<u32>,
    pub children: Vec<ShellMenuItem>,
}

pub fn list(path: &str, extended: bool) -> Result<Vec<ShellMenuItem>, String> {
    #[cfg(windows)]
    {
        ensure_sta();
        return unsafe {
            with_menu(path, extended, |cm, menu| {
                Ok(trim_seps(walk(cm, menu, &[], 0)))
            })
        };
    }
    #[cfg(not(windows))]
    {
        let _ = (path, extended);
        Ok(Vec::new())
    }
}

pub fn invoke(
    path: &str,
    index_path: Option<Vec<u32>>,
    verb: Option<String>,
    extended: bool,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        ensure_sta();
        return unsafe {
            with_menu(path, extended, |cm, menu| {
                let index_path = index_path.as_deref().unwrap_or(&[]);
                if let Some(verb) = verb.as_deref().filter(|v| !v.is_empty()) {
                    match invoke_verb(cm, verb) {
                        Ok(()) => return Ok(()),
                        Err(err) if index_path.is_empty() => return Err(err),
                        Err(_) => {}
                    }
                }
                let offset = resolve_offset(cm, menu, index_path)?;
                invoke_offset(cm, offset)
            })
        };
    }
    #[cfg(not(windows))]
    {
        let _ = (path, index_path, verb, extended);
        Err("仅 Windows 支持系统快捷菜单".into())
    }
}

#[cfg(windows)]
fn ensure_sta() {
    use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    unsafe {
        let _ = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
    }
}

#[cfg(windows)]
fn trim_seps(items: Vec<ShellMenuItem>) -> Vec<ShellMenuItem> {
    let mut items: Vec<_> = items.into_iter().skip_while(|i| i.separator).collect();
    while items.last().map(|i| i.separator).unwrap_or(false) {
        items.pop();
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if item.separator && out.last().map(|i: &ShellMenuItem| i.separator).unwrap_or(false) {
            continue;
        }
        out.push(item);
    }
    out
}

#[cfg(windows)]
fn clean_label(raw: &str) -> String {
    let raw = raw.split('\t').next().unwrap_or(raw);
    let mut out = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                chars.next();
                out.push('&');
            }
            continue;
        }
        if c == '\u{0}' {
            continue;
        }
        out.push(c);
    }
    out.trim().to_string()
}

#[cfg(windows)]
mod win {
    use super::{clean_label, ShellMenuItem};
    use std::ptr::null_mut;
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows_sys::Win32::UI::Shell::{ILFree, SHBindToParent, SHParseDisplayName};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, GetDesktopWindow, GetMenuItemCount, GetMenuItemID,
        GetMenuState, GetMenuStringW, GetSubMenu, MF_BYPOSITION, MF_DISABLED, MF_GRAYED,
        MF_SEPARATOR, SW_SHOWNORMAL, WM_INITMENUPOPUP, HMENU,
    };

    const IID_ISHELLFOLDER: GUID = GUID::from_u128(0x000214E6_0000_0000_C000_000000000046);
    const IID_ICONTEXTMENU: GUID = GUID::from_u128(0x000214E4_0000_0000_C000_000000000046);
    const IID_ICONTEXTMENU2: GUID = GUID::from_u128(0x000214F4_0000_0000_C000_000000000046);
    const ID_CMD_FIRST: u32 = 1;
    const ID_CMD_LAST: u32 = 0x7FFF;
    const CMF_EXPLORE: u32 = 0x4;
    const CMF_CANRENAME: u32 = 0x10;
    const CMF_EXTENDEDVERBS: u32 = 0x100;
    const CMF_SYNCCASCADEMENU: u32 = 0x1000;

    type QiFn = unsafe extern "system" fn(*mut core::ffi::c_void, *const GUID, *mut *mut core::ffi::c_void) -> i32;
    type AddFn = unsafe extern "system" fn(*mut core::ffi::c_void) -> u32;
    type RelFn = unsafe extern "system" fn(*mut core::ffi::c_void) -> u32;

    #[repr(C)]
    struct ContextMenuVtbl {
        qi: QiFn,
        add_ref: AddFn,
        release: RelFn,
        query_context_menu: unsafe extern "system" fn(*mut core::ffi::c_void, HMENU, u32, u32, u32, u32) -> i32,
        invoke_command: unsafe extern "system" fn(*mut core::ffi::c_void, *const Cmi) -> i32,
        get_command_string:
            unsafe extern "system" fn(*mut core::ffi::c_void, usize, u32, *mut u32, *mut u8, u32) -> i32,
    }

    #[repr(C)]
    struct ContextMenu2Vtbl {
        base: ContextMenuVtbl,
        handle_menu_msg: unsafe extern "system" fn(*mut core::ffi::c_void, u32, usize, isize) -> i32,
    }

    #[repr(C)]
    struct ShellFolderVtbl {
        qi: QiFn,
        add_ref: AddFn,
        release: RelFn,
        _rest: [usize; 7],
        get_ui_object_of: unsafe extern "system" fn(
            *mut core::ffi::c_void,
            HWND,
            u32,
            *const *mut ITEMIDLIST,
            *const GUID,
            *mut u32,
            *mut *mut core::ffi::c_void,
        ) -> i32,
    }

    #[repr(C)]
    struct Cmi {
        cb_size: u32,
        f_mask: u32,
        hwnd: HWND,
        lp_verb: *const i8,
        lp_parameters: *const i8,
        lp_directory: *const i8,
        n_show: i32,
        dw_hot_key: u32,
        h_icon: *mut core::ffi::c_void,
    }

    struct Releaser(*mut core::ffi::c_void);
    impl Drop for Releaser {
        fn drop(&mut self) {
            unsafe { com_release(self.0) }
        }
    }

    struct MenuGuard(HMENU);
    impl Drop for MenuGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = DestroyMenu(self.0);
                }
            }
        }
    }

    struct PidlGuard(*mut ITEMIDLIST);
    impl Drop for PidlGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { ILFree(self.0) }
            }
        }
    }

    pub unsafe fn com_release(p: *mut core::ffi::c_void) {
        if p.is_null() {
            return;
        }
        let vtbl = *(p as *const *const ContextMenuVtbl);
        ((*vtbl).release)(p);
    }

    unsafe fn com_qi(p: *mut core::ffi::c_void, iid: &GUID) -> *mut core::ffi::c_void {
        if p.is_null() {
            return null_mut();
        }
        let vtbl = *(p as *const *const ContextMenuVtbl);
        let mut out = null_mut();
        if ((*vtbl).qi)(p, iid, &mut out) < 0 {
            null_mut()
        } else {
            out
        }
    }

    pub unsafe fn with_menu<T>(
        path: &str,
        extended: bool,
        f: impl FnOnce(*mut core::ffi::c_void, HMENU) -> Result<T, String>,
    ) -> Result<T, String> {
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut pidl = null_mut();
        let hr = SHParseDisplayName(wide.as_ptr(), null_mut(), &mut pidl, 0, null_mut());
        if hr < 0 || pidl.is_null() {
            return Err("没有找到这个文件".into());
        }
        let _pidl = PidlGuard(pidl);

        let mut folder = null_mut();
        let mut child = null_mut();
        let hr = SHBindToParent(pidl, &IID_ISHELLFOLDER, &mut folder, &mut child);
        if hr < 0 || folder.is_null() || child.is_null() {
            return Err("无法读取这个文件的菜单".into());
        }
        let _folder = Releaser(folder);

        let vtbl = *(folder as *const *const ShellFolderVtbl);
        let mut cm = null_mut();
        let hr = ((*vtbl).get_ui_object_of)(
            folder,
            GetDesktopWindow(),
            1,
            &child,
            &IID_ICONTEXTMENU,
            null_mut(),
            &mut cm,
        );
        if hr < 0 || cm.is_null() {
            return Err("这个文件没有系统快捷菜单".into());
        }
        let _cm = Releaser(cm);

        let menu = CreatePopupMenu();
        if menu.is_null() {
            return Err("无法创建菜单".into());
        }
        let _menu = MenuGuard(menu);

        let mut flags = CMF_EXPLORE | CMF_CANRENAME | CMF_SYNCCASCADEMENU;
        if extended {
            flags |= CMF_EXTENDEDVERBS;
        }
        let cm_vt = *(cm as *const *const ContextMenuVtbl);
        let hr = ((*cm_vt).query_context_menu)(cm, menu, 0, ID_CMD_FIRST, ID_CMD_LAST, flags);
        if hr < 0 {
            return Err(format!("读取快捷菜单失败（{hr:#x}）"));
        }
        f(cm, menu)
    }

    unsafe fn pump_submenu(cm: *mut core::ffi::c_void, submenu: HMENU, index: u32) {
        let cm2 = com_qi(cm, &IID_ICONTEXTMENU2);
        if cm2.is_null() {
            return;
        }
        let vtbl = *(cm2 as *const *const ContextMenu2Vtbl);
        let _ = ((*vtbl).handle_menu_msg)(cm2, WM_INITMENUPOPUP, submenu as usize, index as isize);
        com_release(cm2);
    }

    unsafe fn menu_text(menu: HMENU, pos: u32) -> String {
        let mut buf = [0u16; 512];
        let n = GetMenuStringW(menu, pos, buf.as_mut_ptr(), buf.len() as i32, MF_BYPOSITION);
        if n <= 0 {
            return String::new();
        }
        clean_label(&String::from_utf16_lossy(&buf[..n as usize]))
    }

    unsafe fn command_verb(cm: *mut core::ffi::c_void, id: u32) -> String {
        if id < ID_CMD_FIRST || id == u32::MAX {
            return String::new();
        }
        let offset = (id - ID_CMD_FIRST) as usize;
        let vtbl = *(cm as *const *const ContextMenuVtbl);
        let mut buf = [0u8; 128];
        let hr = ((*vtbl).get_command_string)(cm, offset, 0, null_mut(), buf.as_mut_ptr(), buf.len() as u32);
        if hr < 0 {
            return String::new();
        }
        let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        let text = String::from_utf8_lossy(&buf[..n]).trim().to_string();
        if text.is_empty()
            || text.len() > 64
            || !text.bytes().all(|b| b.is_ascii_graphic())
        {
            String::new()
        } else {
            text
        }
    }

    unsafe fn help_text(cm: *mut core::ffi::c_void, id: u32) -> String {
        if id == 0 || id == u32::MAX {
            return String::new();
        }
        let offset = id.wrapping_sub(ID_CMD_FIRST) as usize;
        let vtbl = *(cm as *const *const ContextMenuVtbl);
        let mut buf = [0u16; 256];
        let hr = ((*vtbl).get_command_string)(
            cm,
            offset,
            5,
            null_mut(),
            buf.as_mut_ptr() as *mut u8,
            buf.len() as u32,
        );
        if hr < 0 {
            return String::new();
        }
        let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        let text = clean_label(&String::from_utf16_lossy(&buf[..n]));
        if text.chars().count() > 80 {
            String::new()
        } else {
            text
        }
    }

    pub unsafe fn walk(
        cm: *mut core::ffi::c_void,
        menu: HMENU,
        prefix: &[u32],
        depth: u32,
    ) -> Vec<ShellMenuItem> {
        if depth > 4 || menu.is_null() {
            return Vec::new();
        }
        let count = GetMenuItemCount(menu);
        if count <= 0 {
            return Vec::new();
        }
        let mut items = Vec::new();
        let limit = count.min(80);
        for pos in 0..limit {
            let state = GetMenuState(menu, pos as u32, MF_BYPOSITION);
            if state == u32::MAX {
                continue;
            }
            let sub = GetSubMenu(menu, pos);
            let popup = !sub.is_null();
            let flags = if popup { state & 0xFF } else { state };
            let index_path = {
                let mut p = prefix.to_vec();
                p.push(pos as u32);
                p
            };
            if !popup && (flags & MF_SEPARATOR) != 0 {
                items.push(ShellMenuItem {
                    label: String::new(),
                    enabled: false,
                    separator: true,
                    submenu: false,
                    verb: String::new(),
                    index_path,
                    children: Vec::new(),
                });
                continue;
            }
            let mut label = menu_text(menu, pos as u32);
            if label.is_empty() && !popup {
                label = help_text(cm, GetMenuItemID(menu, pos));
            }
            if popup {
                pump_submenu(cm, sub, pos as u32);
                if label.is_empty() {
                    label = "更多操作".into();
                }
                let children = walk(cm, sub, &index_path, depth + 1);
                items.push(ShellMenuItem {
                    label,
                    enabled: (flags & (MF_DISABLED | MF_GRAYED)) == 0,
                    separator: false,
                    submenu: true,
                    verb: String::new(),
                    index_path,
                    children,
                });
                continue;
            }
            if label.is_empty() {
                continue;
            }
            let id = GetMenuItemID(menu, pos);
            items.push(ShellMenuItem {
                label,
                enabled: (flags & (MF_DISABLED | MF_GRAYED)) == 0,
                separator: false,
                submenu: false,
                verb: command_verb(cm, id),
                index_path,
                children: Vec::new(),
            });
        }
        items
    }

    pub unsafe fn resolve_offset(
        cm: *mut core::ffi::c_void,
        menu: HMENU,
        path: &[u32],
    ) -> Result<u32, String> {
        if path.is_empty() {
            return Err("没有可执行的菜单项".into());
        }
        let mut menu = menu;
        for (i, &pos) in path.iter().enumerate() {
            let count = GetMenuItemCount(menu);
            if count < 0 || pos as i32 >= count {
                return Err("菜单已变化，请返回后重新右键".into());
            }
            let sub = GetSubMenu(menu, pos as i32);
            let last = i + 1 == path.len();
            if last {
                if !sub.is_null() {
                    return Err("这是子菜单".into());
                }
                let id = GetMenuItemID(menu, pos as i32);
                if id == 0 || id == u32::MAX || id < ID_CMD_FIRST {
                    return Err("这项不能执行".into());
                }
                return Ok(id - ID_CMD_FIRST);
            }
            if sub.is_null() {
                return Err("子菜单不存在".into());
            }
            pump_submenu(cm, sub, pos);
            menu = sub;
        }
        Err("没有可执行的菜单项".into())
    }

    unsafe fn invoke_raw(cm: *mut core::ffi::c_void, verb: *const i8) -> Result<(), String> {
        let info = Cmi {
            cb_size: std::mem::size_of::<Cmi>() as u32,
            f_mask: 0,
            hwnd: GetDesktopWindow(),
            lp_verb: verb,
            lp_parameters: std::ptr::null(),
            lp_directory: std::ptr::null(),
            n_show: SW_SHOWNORMAL,
            dw_hot_key: 0,
            h_icon: null_mut(),
        };
        let vtbl = *(cm as *const *const ContextMenuVtbl);
        let hr = ((*vtbl).invoke_command)(cm, &info);
        if hr < 0 {
            Err(format!("执行失败（{hr:#x}）"))
        } else {
            Ok(())
        }
    }

    pub unsafe fn invoke_offset(cm: *mut core::ffi::c_void, offset: u32) -> Result<(), String> {
        invoke_raw(cm, offset as usize as *const i8)
    }

    pub unsafe fn invoke_verb(cm: *mut core::ffi::c_void, verb: &str) -> Result<(), String> {
        if !verb.bytes().all(|b| b.is_ascii() && b != 0) {
            return Err("无法执行这个动作".into());
        }
        let bytes: Vec<u8> = verb.bytes().chain(std::iter::once(0)).collect();
        invoke_raw(cm, bytes.as_ptr() as *const i8)
    }
}

#[cfg(windows)]
use win::{invoke_offset, invoke_verb, resolve_offset, walk, with_menu};
