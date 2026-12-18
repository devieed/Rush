//! Windows NTFS USN journal follower (best-effort).
//! Opening `\\.\X:` usually needs elevation. Without admin, notify remains primary.
//! On journal activity we refresh only configured roots under that volume (debounced),
//! not a blind full-disk walk.

use super::scan;
use super::store::SearchIndex;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

pub fn spawn_usn_watchers(
    index: Arc<SearchIndex>,
    app: AppHandle,
    watched_roots: Vec<PathBuf>,
) -> Result<(), String> {
    let volumes = detect_ntfs_volumes(&watched_roots);
    if volumes.is_empty() {
        return Err("no NTFS volumes detected".into());
    }

    std::thread::spawn(move || {
        let mut states = Vec::new();
        for vol in volumes {
            match UsnVolume::open(&vol) {
                Ok(v) => {
                    eprintln!("[rush] USN watching volume {vol}");
                    states.push(v);
                }
                Err(e) => {
                    eprintln!("[rush] USN open {vol} failed: {e}");
                }
            }
        }
        if states.is_empty() {
            eprintln!("[rush] USN: no volumes opened (admin may be required; using notify)");
            return;
        }

        let mut dirty: HashSet<String> = HashSet::new();
        let mut last_refresh = Instant::now() - Duration::from_secs(30);

        loop {
            std::thread::sleep(Duration::from_secs(3));
            for state in &mut states {
                match state.poll_changes() {
                    Ok(true) => {
                        dirty.insert(state.letter.clone());
                    }
                    Ok(false) => {}
                    Err(e) => {
                        eprintln!("[rush] USN poll {}: {e}", state.letter);
                    }
                }
            }

            if dirty.is_empty() || last_refresh.elapsed() < Duration::from_secs(12) {
                continue;
            }

            let letters: HashSet<String> = dirty.drain().collect();
            let roots: Vec<PathBuf> = watched_roots
                .iter()
                .filter(|r| {
                    volume_letter(r)
                        .map(|l| letters.contains(&l))
                        .unwrap_or(false)
                })
                .cloned()
                .collect();

            if roots.is_empty() {
                continue;
            }

            eprintln!("[rush] USN change → soft refresh {:?}", roots);
            last_refresh = Instant::now();
            // Silent refresh — don't flip scanning flag (avoids UI thrash).
            let _ = scan::incremental_refresh(&index, &roots);
            let _ = app.emit("index-updated", ());
        }
    });

    Ok(())
}

fn volume_letter(path: &Path) -> Option<String> {
    let s = path.to_string_lossy();
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        return Some((bytes[0] as char).to_ascii_uppercase().to_string());
    }
    None
}

fn detect_ntfs_volumes(roots: &[PathBuf]) -> Vec<String> {
    let mut letters = HashSet::new();
    for root in roots {
        if let Some(l) = volume_letter(root) {
            letters.insert(l);
        }
    }
    // Always probe common system/data volumes if present
    for letter in ["C", "D"] {
        let root = PathBuf::from(format!("{letter}:\\"));
        if root.exists() {
            letters.insert(letter.to_string());
        }
    }
    let mut out: Vec<String> = letters.into_iter().collect();
    out.sort();
    out
}

struct UsnVolume {
    letter: String,
    handle: *mut core::ffi::c_void,
    journal_id: u64,
    next_usn: i64,
}

// SAFETY: handle used only on the USN thread.
unsafe impl Send for UsnVolume {}

impl UsnVolume {
    fn open(letter: &str) -> Result<Self, String> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };
        use windows_sys::Win32::System::IO::DeviceIoControl;

        let path = format!("\\\\.\\{letter}:");
        let wide: Vec<u16> = std::ffi::OsStr::new(&path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        unsafe {
            // GENERIC_READ — volume USN typically needs elevation
            const GENERIC_READ: u32 = 0x8000_0000;
            let handle = CreateFileW(
                wide.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                return Err("CreateFile volume failed (admin may be required)".into());
            }

            const FSCTL_QUERY_USN_JOURNAL: u32 = 0x000900f4;
            #[repr(C)]
            struct UsnJournalData {
                usn_journal_id: u64,
                first_usn: i64,
                next_usn: i64,
                lowest_valid_usn: i64,
                max_usn: i64,
                maximum_size: u64,
                allocation_delta: u64,
            }
            let mut data = UsnJournalData {
                usn_journal_id: 0,
                first_usn: 0,
                next_usn: 0,
                lowest_valid_usn: 0,
                max_usn: 0,
                maximum_size: 0,
                allocation_delta: 0,
            };
            let mut returned = 0u32;
            let ok = DeviceIoControl(
                handle,
                FSCTL_QUERY_USN_JOURNAL,
                std::ptr::null(),
                0,
                &mut data as *mut _ as *mut _,
                std::mem::size_of::<UsnJournalData>() as u32,
                &mut returned,
                std::ptr::null_mut(),
            );
            if ok == 0 {
                CloseHandle(handle);
                return Err("FSCTL_QUERY_USN_JOURNAL failed".into());
            }

            Ok(Self {
                letter: letter.to_string(),
                handle,
                journal_id: data.usn_journal_id,
                next_usn: data.next_usn,
            })
        }
    }

    fn poll_changes(&mut self) -> Result<bool, String> {
        use windows_sys::Win32::System::IO::DeviceIoControl;

        const FSCTL_READ_USN_JOURNAL: u32 = 0x000900bb;
        #[repr(C)]
        struct ReadUsnJournalDataV0 {
            start_usn: i64,
            reason_mask: u32,
            return_only_on_close: u32,
            timeout: u64,
            bytes_to_wait_for: u64,
            usn_journal_id: u64,
        }

        let mut req = ReadUsnJournalDataV0 {
            start_usn: self.next_usn,
            reason_mask: 0xFFFFFFFF,
            return_only_on_close: 0,
            timeout: 0,
            bytes_to_wait_for: 0,
            usn_journal_id: self.journal_id,
        };

        let mut buf = vec![0u8; 64 * 1024];
        let mut returned = 0u32;
        unsafe {
            let ok = DeviceIoControl(
                self.handle,
                FSCTL_READ_USN_JOURNAL,
                &mut req as *mut _ as *mut _,
                std::mem::size_of::<ReadUsnJournalDataV0>() as u32,
                buf.as_mut_ptr() as *mut _,
                buf.len() as u32,
                &mut returned,
                std::ptr::null_mut(),
            );
            if ok == 0 || returned < 8 {
                return Ok(false);
            }
            let next = i64::from_le_bytes(buf[0..8].try_into().unwrap_or([0; 8]));
            let changed = returned > 8 && next != self.next_usn;
            self.next_usn = next;
            Ok(changed)
        }
    }
}

impl Drop for UsnVolume {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}
