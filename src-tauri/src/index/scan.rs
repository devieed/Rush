use super::store::{app_roots, classify, SearchIndex};
use std::path::{Path, PathBuf};
use std::time::Instant;
use walkdir::WalkDir;

const MAX_DEPTH: usize = 16;
const BATCH: usize = 1200;

pub fn full_rebuild(index: &SearchIndex, roots: &[PathBuf]) -> Result<usize, String> {
    let started = Instant::now();
    index.clear_entries()?;
    let n = scan_into(index, roots, true)?;
    eprintln!(
        "[rush] full rebuild {} entries in {:.2?}",
        n,
        started.elapsed()
    );
    Ok(n)
}

pub fn incremental_refresh(index: &SearchIndex, roots: &[PathBuf]) -> Result<usize, String> {
    let started = Instant::now();
    let n = scan_into(index, roots, false)?;
    eprintln!(
        "[rush] refresh {n} upserts in {:.2?} (db size {})",
        started.elapsed(),
        index.len()
    );
    Ok(index.len())
}

/// Fast warm-start path: only refresh Start Menu / Applications shortcuts.
pub fn refresh_apps_only(index: &SearchIndex) -> Result<usize, String> {
    let started = Instant::now();
    let mut count = 0usize;
    let mut batch: Vec<(String, String, String, String)> = Vec::with_capacity(BATCH);

    for root in app_roots() {
        count += walk_collect(&root, true, &mut batch, index)?;
    }
    if !batch.is_empty() {
        index.upsert_rows(&batch)?;
        count += batch.len();
        batch.clear();
    }
    eprintln!(
        "[rush] apps refresh ~{count} in {:.2?}",
        started.elapsed()
    );
    Ok(count)
}

fn scan_into(index: &SearchIndex, roots: &[PathBuf], _clear_mode: bool) -> Result<usize, String> {
    let mut count = 0usize;
    let mut batch: Vec<(String, String, String, String)> = Vec::with_capacity(BATCH);

    for root in roots {
        count += walk_collect(root, false, &mut batch, index)?;
    }
    for root in app_roots() {
        count += walk_collect(&root, true, &mut batch, index)?;
    }

    if !batch.is_empty() {
        index.upsert_rows(&batch)?;
        count += batch.len();
    }
    Ok(count)
}

fn walk_collect(
    root: &Path,
    apps_only: bool,
    batch: &mut Vec<(String, String, String, String)>,
    index: &SearchIndex,
) -> Result<usize, String> {
    if !root.exists() {
        return Ok(0);
    }
    let mut flushed = 0usize;
    let depth = if apps_only { 8 } else { MAX_DEPTH };
    let walker = WalkDir::new(root)
        .follow_links(false)
        .max_depth(depth)
        .into_iter()
        .filter_entry(|e| {
            if e.file_type().is_dir() {
                let name = e.file_name().to_string_lossy();
                return !index.should_skip_dir_name(&name);
            }
            true
        });

    for item in walker.flatten() {
        let path = item.path();
        if index.is_ignored_path(path) {
            continue;
        }
        let is_dir = item.file_type().is_dir();
        if apps_only && is_dir {
            continue;
        }
        let Some(path_str) = path.to_str() else {
            continue;
        };
        let raw_name = item.file_name().to_string_lossy().trim().to_string();
        if raw_name.is_empty() {
            continue;
        }

        if apps_only {
            let ext = Path::new(&raw_name)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(ext.as_str(), "lnk" | "exe" | "url" | "desktop") {
                continue;
            }
        }

        let (kind, meta, display) = classify(path, &raw_name, is_dir);
        if apps_only && kind != "app" {
            continue;
        }

        batch.push((path_str.to_string(), display, kind, meta));
        if batch.len() >= BATCH {
            let n = batch.len();
            index.upsert_rows(batch)?;
            batch.clear();
            flushed += n;
        }
    }
    Ok(flushed)
}
