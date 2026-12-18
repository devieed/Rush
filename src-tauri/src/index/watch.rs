use super::store::SearchIndex;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use notify_debouncer_full::{new_debouncer, DebouncedEvent, Debouncer, FileIdMap};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

pub enum WatchCmd {
    SetRoots(Vec<PathBuf>),
    #[allow(dead_code)]
    Stop,
}

pub fn run_watcher(
    index: Arc<SearchIndex>,
    app: AppHandle,
    cmd_rx: mpsc::Receiver<WatchCmd>,
) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    let mut debouncer: Debouncer<RecommendedWatcher, FileIdMap> =
        new_debouncer(Duration::from_millis(400), None, move |res| {
            let _ = tx.send(res);
        })
        .map_err(|e| e.to_string())?;

    let mut current_roots: Vec<PathBuf> = Vec::new();

    loop {
        // Drain commands with short timeout so we also process FS events.
        match cmd_rx.recv_timeout(Duration::from_millis(200)) {
            Ok(WatchCmd::Stop) => break,
            Ok(WatchCmd::SetRoots(roots)) => {
                for root in &current_roots {
                    let _ = debouncer.watcher().unwatch(root);
                }
                current_roots = roots;
                for root in &current_roots {
                    if root.exists() {
                        if let Err(e) = debouncer.watcher().watch(root, RecursiveMode::Recursive) {
                            eprintln!("[rush] watch {} failed: {e}", root.display());
                        } else {
                            eprintln!("[rush] watching {}", root.display());
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }

        while let Ok(msg) = rx.try_recv() {
            match msg {
                Ok(events) => {
                    let mut changed = false;
                    for ev in events {
                        apply_debounced(&index, &ev);
                        changed = true;
                    }
                    if changed {
                        let _ = app.emit("index-updated", ());
                    }
                }
                Err(errors) => {
                    for e in errors {
                        eprintln!("[rush] notify error: {e}");
                    }
                }
            }
        }
    }
    Ok(())
}

fn apply_debounced(index: &SearchIndex, ev: &DebouncedEvent) {
    let kind = ev.event.kind;
    for path in &ev.event.paths {
        match kind {
            EventKind::Remove(_) => {
                let _ = index.remove_path(path);
                let _ = index.remove_under(path);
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
