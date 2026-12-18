mod scan;
mod store;
mod watch;

#[cfg(windows)]
mod usn;

pub use store::{default_roots, RuntimeRules, SearchHit, SearchIndex};

use notify::EventKind;
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use watch::WatchCmd;

pub struct IndexService {
    pub index: Arc<SearchIndex>,
    watch_tx: Mutex<Option<mpsc::Sender<WatchCmd>>>,
    running: AtomicBool,
    interval_stop: Arc<Mutex<Arc<AtomicBool>>>,
}

impl IndexService {
    pub fn new() -> Result<Self, String> {
        let index = Arc::new(SearchIndex::open()?);
        Ok(Self {
            index,
            watch_tx: Mutex::new(None),
            running: AtomicBool::new(false),
            interval_stop: Arc::new(Mutex::new(Arc::new(AtomicBool::new(true)))),
        })
    }

    pub fn start(&self, app: AppHandle, roots: Vec<PathBuf>, rescan_mode: &str, interval_mins: u32) {
        if self
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }

        let index = Arc::clone(&self.index);
        let (tx, rx) = mpsc::channel::<WatchCmd>();
        *self.watch_tx.lock() = Some(tx.clone());

        let watch_index = Arc::clone(&index);
        let watch_app = app.clone();
        std::thread::spawn(move || {
            if let Err(e) = watch::run_watcher(watch_index, watch_app, rx) {
                eprintln!("[rush] watcher stopped: {e}");
            }
        });

        let scan_index = Arc::clone(&index);
        let scan_app = app.clone();
        let scan_roots = roots.clone();
        let mode = rescan_mode.to_string();
        let mins = interval_mins;
        let watch_tx = tx;
        let service_stop = Arc::clone(&self.interval_stop);

        std::thread::spawn(move || {
            scan_index.set_scanning(true);
            let _ = scan_app.emit("index-updated", ());

            let empty = scan_index.len() == 0;
            let result = if empty {
                eprintln!("[rush] cold start: full scan into sqlite…");
                scan::full_rebuild(&scan_index, &scan_roots)
            } else {
                eprintln!(
                    "[rush] warm start: {} entries from sqlite (apps refresh only)",
                    scan_index.len()
                );
                scan::refresh_apps_only(&scan_index).map(|_| scan_index.len())
            };

            match result {
                Ok(n) => eprintln!("[rush] index ready: {n} entries"),
                Err(e) => eprintln!("[rush] index error: {e}"),
            }

            scan_index.set_scanning(false);
            let _ = scan_app.emit("index-updated", ());

            apply_watch_policy(
                &watch_tx,
                &scan_index,
                &scan_app,
                &scan_roots,
                &mode,
                mins,
                service_stop.as_ref(),
            );

            #[cfg(windows)]
            {
                if mode == "auto" {
                    if let Err(e) = usn::spawn_usn_watchers(
                        Arc::clone(&scan_index),
                        scan_app.clone(),
                        scan_roots.clone(),
                    ) {
                        eprintln!("[rush] USN unavailable (fallback to notify): {e}");
                    }
                }
            }
        });
    }

    pub fn set_roots(&self, roots: Vec<PathBuf>) {
        if let Some(tx) = self.watch_tx.lock().as_ref() {
            let _ = tx.send(WatchCmd::SetRoots(roots));
        }
    }

    pub fn apply_rescan_policy(
        &self,
        app: AppHandle,
        roots: Vec<PathBuf>,
        mode: &str,
        interval_mins: u32,
    ) {
        let Some(tx) = self.watch_tx.lock().clone() else {
            return;
        };
        apply_watch_policy(
            &tx,
            &self.index,
            &app,
            &roots,
            mode,
            interval_mins,
            self.interval_stop.as_ref(),
        );
    }

    pub fn rebuild(&self, app: AppHandle, roots: Vec<PathBuf>, rescan_mode: &str) {
        let index = Arc::clone(&self.index);
        let watch_tx = self.watch_tx.lock().clone();
        let mode = rescan_mode.to_string();
        std::thread::spawn(move || {
            index.set_scanning(true);
            let _ = app.emit("index-updated", ());
            match scan::full_rebuild(&index, &roots) {
                Ok(n) => eprintln!("[rush] rebuild done: {n}"),
                Err(e) => eprintln!("[rush] rebuild failed: {e}"),
            }
            index.set_scanning(false);
            let _ = app.emit("index-updated", ());
            if let Some(tx) = watch_tx {
                if mode == "auto" {
                    let _ = tx.send(WatchCmd::SetRoots(roots));
                } else {
                    let _ = tx.send(WatchCmd::SetRoots(Vec::new()));
                }
            }
        });
    }

    pub fn apply_fs_event(index: &SearchIndex, path: &Path, kind: EventKind) {
        match kind {
            EventKind::Remove(_) => {
                let _ = index.remove_path(path);
                if path.is_dir() || !path.exists() {
                    let _ = index.remove_under(path);
                }
            }
            EventKind::Create(_) | EventKind::Modify(_) | EventKind::Any => {
                if path.exists() {
                    let _ = index.upsert_path(path);
                } else {
                    let _ = index.remove_path(path);
                }
            }
            _ => {}
        }
    }
}

fn apply_watch_policy(
    watch_tx: &mpsc::Sender<WatchCmd>,
    index: &Arc<SearchIndex>,
    app: &AppHandle,
    roots: &[PathBuf],
    mode: &str,
    interval_mins: u32,
    interval_stop_slot: &Mutex<Arc<AtomicBool>>,
) {
    // Stop previous interval loop
    {
        let prev = interval_stop_slot.lock();
        prev.store(true, Ordering::SeqCst);
    }
    let stop = Arc::new(AtomicBool::new(false));
    *interval_stop_slot.lock() = Arc::clone(&stop);

    match mode {
        "never" => {
            eprintln!("[rush] rescan=never (no watch / no schedule)");
            let _ = watch_tx.send(WatchCmd::SetRoots(Vec::new()));
        }
        "interval" => {
            eprintln!("[rush] rescan=interval every {interval_mins}m");
            let _ = watch_tx.send(WatchCmd::SetRoots(Vec::new()));
            let index = Arc::clone(index);
            let app = app.clone();
            let roots = roots.to_vec();
            let mins = interval_mins.max(5);
            std::thread::spawn(move || {
                loop {
                    for _ in 0..(mins * 60) {
                        if stop.load(Ordering::SeqCst) {
                            return;
                        }
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    eprintln!("[rush] scheduled refresh…");
                    let _ = scan::incremental_refresh(&index, &roots);
                    let _ = app.emit("index-updated", ());
                }
            });
        }
        _ => {
            eprintln!("[rush] rescan=auto (notify watch)");
            let _ = watch_tx.send(WatchCmd::SetRoots(roots.to_vec()));
        }
    }
}
