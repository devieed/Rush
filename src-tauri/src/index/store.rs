use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
const SKIP_DIR_NAMES: &[&str] = &[
    ".git",
    ".svn",
    ".hg",
    "node_modules",
    "target",
    "dist",
    "build",
    ".cache",
    ".npm",
    ".cargo",
    "__pycache__",
    ".venv",
    "venv",
    "AppData",
    "Application Data",
    "$Recycle.Bin",
    "System Volume Information",
    "Recovery",
    "Windows",
    "Program Files",
    "Program Files (x86)",
    "ProgramData",
];

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub meta: String,
    pub score: i32,
    pub section: String,
}

#[derive(Debug, Clone, Default)]
pub struct RuntimeRules {
    pub ignore_paths: Vec<String>,
    pub ignore_names: Vec<String>,
    pub enable_type_filters: bool,
}

pub struct SearchIndex {
    conn: Mutex<Connection>,
    scanning: AtomicBool,
    rules: Mutex<RuntimeRules>,
}

impl SearchIndex {
    pub fn open() -> Result<Self, String> {
        let path = db_path().ok_or_else(|| "cannot resolve db path".to_string())?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let conn = Connection::open(&path).map_err(|e| e.to_string())?;
        conn.execute_batch(
            r#"
            PRAGMA journal_mode=WAL;
            PRAGMA synchronous=NORMAL;
            PRAGMA temp_store=MEMORY;
            PRAGMA mmap_size=268435456;

            CREATE TABLE IF NOT EXISTS entries (
              path TEXT PRIMARY KEY NOT NULL,
              name TEXT NOT NULL,
              name_lower TEXT NOT NULL,
              kind TEXT NOT NULL,
              meta TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_entries_name_lower ON entries(name_lower);
            CREATE INDEX IF NOT EXISTS idx_entries_kind ON entries(kind);

            CREATE TABLE IF NOT EXISTS recent (
              path TEXT PRIMARY KEY NOT NULL,
              ts INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS meta (
              key TEXT PRIMARY KEY NOT NULL,
              value TEXT NOT NULL
            );
            "#,
        )
        .map_err(|e| e.to_string())?;

        Ok(Self {
            conn: Mutex::new(conn),
            scanning: AtomicBool::new(false),
            rules: Mutex::new(RuntimeRules {
                enable_type_filters: true,
                ..Default::default()
            }),
        })
    }

    pub fn set_rules(&self, rules: RuntimeRules) {
        *self.rules.lock() = rules;
    }

    pub fn is_ignored_path(&self, path: &Path) -> bool {
        let rules = self.rules.lock();
        is_ignored(path, &rules.ignore_paths, &rules.ignore_names)
    }

    pub fn should_skip_dir_name(&self, name: &str) -> bool {
        if should_skip_dir(name) {
            return true;
        }
        let rules = self.rules.lock();
        rules
            .ignore_names
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n))
    }

    pub fn is_scanning(&self) -> bool {
        self.scanning.load(Ordering::SeqCst)
    }

    pub fn set_scanning(&self, v: bool) {
        self.scanning.store(v, Ordering::SeqCst);
    }

    pub fn len(&self) -> usize {
        self.conn
            .lock()
            .query_row("SELECT COUNT(*) FROM entries", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize
    }

    pub fn clear_entries(&self) -> Result<(), String> {
        self.conn
            .lock()
            .execute("DELETE FROM entries", [])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn upsert_row(&self, path: &str, name: &str, kind: &str, meta: &str) -> Result<(), String> {
        self.upsert_rows(&[(path.to_string(), name.to_string(), kind.to_string(), meta.to_string())])
    }

    /// Batch upsert inside one short transaction (keeps search responsive during scans).
    pub fn upsert_rows(&self, rows: &[(String, String, String, String)]) -> Result<(), String> {
        if rows.is_empty() {
            return Ok(());
        }
        let conn = self.conn.lock();
        let tx = conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare(
                    r#"INSERT INTO entries(path, name, name_lower, kind, meta)
                       VALUES(?1,?2,?3,?4,?5)
                       ON CONFLICT(path) DO UPDATE SET
                         name=excluded.name,
                         name_lower=excluded.name_lower,
                         kind=excluded.kind,
                         meta=excluded.meta"#,
                )
                .map_err(|e| e.to_string())?;
            for (path, name, kind, meta) in rows {
                let name_lower = name.to_lowercase();
                stmt.execute(params![path, name, name_lower, kind, meta])
                    .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn upsert_path(&self, path: &Path) -> Result<(), String> {
        if self.is_ignored_path(path) {
            return Ok(());
        }
        let Some(path_str) = path.to_str() else {
            return Ok(());
        };
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return Ok(());
        };
        let is_dir = path.is_dir();
        let (kind, meta, display) = classify(path, name, is_dir);
        self.upsert_row(path_str, &display, &kind, &meta)
    }

    pub fn remove_path(&self, path: &Path) -> Result<(), String> {
        let Some(path_str) = path.to_str() else {
            return Ok(());
        };
        self.conn
            .lock()
            .execute("DELETE FROM entries WHERE path = ?1", params![path_str])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn remove_under(&self, path: &Path) -> Result<(), String> {
        let Some(path_str) = path.to_str() else {
            return Ok(());
        };
        let prefix = if path_str.ends_with(['\\', '/']) {
            path_str.to_string()
        } else {
            format!("{path_str}\\")
        };
        self.conn
            .lock()
            .execute(
                "DELETE FROM entries WHERE path = ?1 OR path LIKE ?2",
                params![path_str, format!("{prefix}%")],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn touch_recent(&self, path: &str) {
        let now = chrono_now();
        let conn = self.conn.lock();
        let _ = conn.execute(
            r#"INSERT INTO recent(path, ts) VALUES(?1,?2)
               ON CONFLICT(path) DO UPDATE SET ts=excluded.ts"#,
            params![path, now],
        );
        let _ = conn.execute(
            "DELETE FROM recent WHERE path NOT IN (SELECT path FROM recent ORDER BY ts DESC LIMIT 30)",
            [],
        );
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let q = query.trim();
        if q.is_empty() {
            return self
                .idle_hits(limit)
                .into_iter()
                .filter(|h| !self.is_ignored_path(Path::new(&h.path)))
                .collect();
        }
        let enable_filters = self.rules.lock().enable_type_filters;
        let parsed = parse_query(q, enable_filters);
        self.query_hits(&parsed, limit)
            .into_iter()
            .filter(|h| !self.is_ignored_path(Path::new(&h.path)))
            .collect()
    }

    /// Current folder (direct children) first, then matches from anywhere else.
    pub fn search_scoped(&self, query: &str, scope: &str, limit: usize) -> Vec<SearchHit> {
        let enable_filters = self.rules.lock().enable_type_filters;
        let parsed = parse_query(query.trim(), enable_filters);
        let q = parsed.text.to_lowercase();
        let browse_all = q.is_empty() && parsed.kind.is_none() && parsed.exts.is_none();

        let mut here = Vec::new();
        if let Ok(rd) = std::fs::read_dir(scope) {
            for ent in rd.flatten().take(4000) {
                let path = ent.path();
                if self.is_ignored_path(&path) {
                    continue;
                }
                let raw_name = ent.file_name().to_string_lossy().trim().to_string();
                if raw_name.is_empty() {
                    continue;
                }
                let is_dir = path.is_dir();
                let (kind, meta, display) = classify(&path, &raw_name, is_dir);
                let name_lower = display.to_lowercase();
                if !parsed.accepts(&kind, &name_lower) {
                    continue;
                }
                let score = if browse_all {
                    100
                } else if q.is_empty() {
                    500
                } else {
                    match score_match(
                        &name_lower,
                        &path.to_string_lossy().to_lowercase(),
                        &q,
                        &kind,
                    ) {
                        Some(s) => s + 2000,
                        None => continue,
                    }
                };
                here.push(SearchHit {
                    name: display,
                    path: path.to_string_lossy().to_string(),
                    kind,
                    meta,
                    score,
                    section: "here".into(),
                });
            }
        }
        here.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        let mut elsewhere = Vec::new();
        if !browse_all {
            let here_paths: std::collections::HashSet<String> =
                here.iter().map(|h| norm_key(&h.path)).collect();
            for mut hit in self.query_hits(&parsed, 80) {
                if self.is_ignored_path(Path::new(&hit.path)) {
                    continue;
                }
                let key = norm_key(&hit.path);
                if here_paths.contains(&key) || is_direct_child(&hit.path, scope) {
                    continue;
                }
                hit.section = "elsewhere".into();
                elsewhere.push(hit);
            }
        }

        let else_slots = if elsewhere.is_empty() {
            0
        } else {
            (limit / 3).clamp(4, 10)
        };
        here.truncate(limit.saturating_sub(else_slots));
        elsewhere.truncate(limit.saturating_sub(here.len()));
        here.append(&mut elsewhere);
        here
    }

    fn idle_hits(&self, limit: usize) -> Vec<SearchHit> {
        let conn = self.conn.lock();
        let mut hits = Vec::new();

        if let Ok(mut stmt) = conn.prepare(
            r#"SELECT e.name, e.path, e.kind, e.meta
               FROM recent r JOIN entries e ON e.path = r.path
               ORDER BY r.ts DESC LIMIT ?1"#,
        ) {
            let recent: Vec<SearchHit> = stmt
                .query_map(params![limit as i64], |row| {
                    Ok(SearchHit {
                        name: row.get(0)?,
                        path: row.get(1)?,
                        kind: row.get(2)?,
                        meta: row.get(3)?,
                        score: 1,
                        section: "recent".into(),
                    })
                })
                .map(|rows| rows.flatten().collect())
                .unwrap_or_default();
            hits.extend(recent);
        }

        let remain = limit.saturating_sub(hits.len()).max(6) as i64;
        if let Ok(mut stmt) = conn.prepare(
            r#"SELECT name, path, kind, meta FROM entries
               WHERE kind = 'app' ORDER BY length(name_lower) ASC LIMIT ?1"#,
        ) {
            let apps: Vec<SearchHit> = stmt
                .query_map(params![remain], |row| {
                    Ok(SearchHit {
                        name: row.get(0)?,
                        path: row.get(1)?,
                        kind: row.get(2)?,
                        meta: row.get(3)?,
                        score: 1,
                        section: "apps".into(),
                    })
                })
                .map(|rows| rows.flatten().collect())
                .unwrap_or_default();
            for row in apps {
                if hits.iter().any(|h| h.path == row.path) {
                    continue;
                }
                hits.push(row);
                if hits.len() >= limit {
                    break;
                }
            }
        }
        hits
    }

    fn query_hits(&self, parsed: &ParsedQuery, limit: usize) -> Vec<SearchHit> {
        let q_lower = parsed.text.to_lowercase();
        let like = if q_lower.is_empty() {
            "%".to_string()
        } else {
            format!("%{}%", escape_like(&q_lower))
        };
        let conn = self.conn.lock();
        let mut scored = Vec::new();
        let mut seen = std::collections::HashSet::new();

        let collect = |stmt: &mut rusqlite::Statement<'_>,
                       pattern: &str,
                       scored: &mut Vec<SearchHit>,
                       seen: &mut std::collections::HashSet<String>,
                       q: &str,
                       filter: &ParsedQuery|
         -> rusqlite::Result<()> {
            let rows = stmt.query_map(params![pattern], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })?;
            for row in rows.flatten() {
                let (name, path, kind, meta, name_lower) = row;
                if !filter.accepts(&kind, &name_lower) {
                    continue;
                }
                if !seen.insert(path.clone()) {
                    continue;
                }
                let score = if q.is_empty() {
                    Some(100)
                } else {
                    score_match(&name_lower, &path.to_lowercase(), q, &kind)
                };
                if let Some(score) = score {
                    scored.push(SearchHit {
                        name,
                        path,
                        kind,
                        meta,
                        score,
                        section: "result".into(),
                    });
                }
            }
            Ok(())
        };

        if let Ok(mut stmt) = conn.prepare(
            r#"SELECT name, path, kind, meta, name_lower FROM entries
               WHERE name_lower LIKE ?1 ESCAPE '\'
               LIMIT 400"#,
        ) {
            let _ = collect(
                &mut stmt,
                &like,
                &mut scored,
                &mut seen,
                &q_lower,
                parsed,
            );
        }

        if scored.len() < limit && !q_lower.is_empty() {
            if let Ok(mut stmt) = conn.prepare(
                r#"SELECT name, path, kind, meta, name_lower FROM entries
                   WHERE path LIKE ?1 ESCAPE '\'
                   LIMIT 200"#,
            ) {
                let _ = collect(
                    &mut stmt,
                    &like,
                    &mut scored,
                    &mut seen,
                    &q_lower,
                    parsed,
                );
            }
        }

        scored.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        scored.truncate(limit);
        scored
    }

    pub fn get_meta(&self, key: &str) -> Option<String> {
        self.conn
            .lock()
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<(), String> {
        self.conn
            .lock()
            .execute(
                r#"INSERT INTO meta(key,value) VALUES(?1,?2)
                   ON CONFLICT(key) DO UPDATE SET value=excluded.value"#,
                params![key, value],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

fn norm_key(p: &str) -> String {
    let mut s = p.replace('/', "\\").to_ascii_lowercase();
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

fn is_direct_child(path: &str, scope: &str) -> bool {
    let p = norm_key(path);
    let s = norm_key(scope);
    let Some(rest) = p.strip_prefix(&s) else {
        return false;
    };
    let rest = rest.trim_start_matches('\\');
    !rest.is_empty() && !rest.contains('\\')
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn is_ignored(path: &Path, prefixes: &[String], names: &[String]) -> bool {
    let s = path.to_string_lossy();
    let s_lower = s.to_ascii_lowercase();
    for p in prefixes {
        let p = p.trim().trim_end_matches(['\\', '/']);
        if p.is_empty() {
            continue;
        }
        let p_lower = p.to_ascii_lowercase();
        if s_lower == p_lower
            || s_lower.starts_with(&format!("{p_lower}\\"))
            || s_lower.starts_with(&format!("{p_lower}/"))
        {
            return true;
        }
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        if names.iter().any(|n| name.eq_ignore_ascii_case(n)) {
            return true;
        }
    }
    false
}

struct ParsedQuery {
    text: String,
    kind: Option<&'static str>,
    exts: Option<&'static [&'static str]>,
}

impl ParsedQuery {
    fn accepts(&self, kind: &str, name_lower: &str) -> bool {
        if let Some(want) = self.kind {
            if kind != want {
                return false;
            }
        }
        if let Some(exts) = self.exts {
            let ext = Path::new(name_lower)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("");
            if !exts.iter().any(|e| *e == ext) {
                return false;
            }
        }
        true
    }
}

fn parse_query(raw: &str, enable_filters: bool) -> ParsedQuery {
    if !enable_filters {
        return ParsedQuery {
            text: raw.trim().to_string(),
            kind: None,
            exts: None,
        };
    }

    const DOC: &[&str] = &[
        "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "md", "rtf", "csv",
    ];
    const PIC: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "svg", "ico", "heic"];
    const VIDEO: &[&str] = &["mp4", "mkv", "avi", "mov", "wmv", "webm", "flv", "m4v"];
    const AUDIO: &[&str] = &["mp3", "wav", "flac", "aac", "m4a", "ogg", "wma"];

    let mut kind = None;
    let mut exts = None;
    let mut text_parts = Vec::new();

    for part in raw.split_whitespace() {
        let (kw, rest) = match part.split_once(':') {
            Some((k, r)) => (k.to_ascii_lowercase(), r),
            None => {
                text_parts.push(part.to_string());
                continue;
            }
        };
        let matched = match kw.as_str() {
            "folder" | "dir" => {
                kind = Some("folder");
                true
            }
            "file" => {
                kind = Some("file");
                true
            }
            "app" => {
                kind = Some("app");
                true
            }
            "doc" | "docs" => {
                exts = Some(DOC);
                true
            }
            "pic" | "img" | "image" => {
                exts = Some(PIC);
                true
            }
            "video" | "vid" => {
                exts = Some(VIDEO);
                true
            }
            "audio" | "music" => {
                exts = Some(AUDIO);
                true
            }
            _ => false,
        };
        if matched {
            if !rest.is_empty() {
                text_parts.push(rest.to_string());
            }
        } else {
            text_parts.push(part.to_string());
        }
    }

    ParsedQuery {
        text: text_parts.join(" "),
        kind,
        exts,
    }
}

fn score_match(name_lower: &str, path_lower: &str, q: &str, kind: &str) -> Option<i32> {
    let mut score = None;
    if name_lower.starts_with(q) {
        score = Some(1000 - q.len() as i32);
    } else if let Some(idx) = name_lower.find(q) {
        score = Some(800 - idx as i32);
    } else if subsequence_match(name_lower, q) {
        score = Some(400);
    } else if path_lower.contains(q) {
        score = Some(200);
    }
    score.map(|base| if kind == "app" { base + 50 } else { base })
}

fn subsequence_match(name: &str, q: &str) -> bool {
    let mut it = name.chars();
    for qc in q.chars() {
        loop {
            match it.next() {
                Some(c) if c == qc => break,
                Some(_) => continue,
                None => return false,
            }
        }
    }
    true
}

pub fn should_skip_dir(name: &str) -> bool {
    SKIP_DIR_NAMES
        .iter()
        .any(|skip| name.eq_ignore_ascii_case(skip))
}

pub fn classify(path: &Path, raw_name: &str, is_dir: bool) -> (String, String, String) {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    let is_app = !is_dir
        && (lower.contains(r"\start menu\programs\")
            || lower.ends_with(".lnk")
            || lower.ends_with(".exe")
            || lower.ends_with(".url")
            || lower.ends_with(".desktop")
            || lower.ends_with(".app"));

    if is_app {
        let display = Path::new(raw_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(raw_name)
            .to_string();
        return ("app".into(), "应用".into(), display);
    }
    if is_dir {
        return ("folder".into(), "文件夹".into(), raw_name.to_string());
    }
    let meta = Path::new(raw_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_uppercase())
        .unwrap_or_else(|| "FILE".into());
    ("file".into(), meta, raw_name.to_string())
}

pub fn default_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(dirs) = directories::UserDirs::new() {
        for path in [dirs.document_dir(), dirs.download_dir(), dirs.desktop_dir()]
            .into_iter()
            .flatten()
        {
            push_unique(&mut roots, path.to_path_buf());
        }
    }
    push_unique(&mut roots, PathBuf::from(r"D:\"));
    roots
}

pub fn app_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        push_unique(
            &mut roots,
            PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs"),
        );
    }
    if let Ok(program_data) = std::env::var("ProgramData") {
        push_unique(
            &mut roots,
            PathBuf::from(program_data).join(r"Microsoft\Windows\Start Menu\Programs"),
        );
    }
    #[cfg(target_os = "macos")]
    {
        push_unique(&mut roots, PathBuf::from("/Applications"));
    }
    #[cfg(target_os = "linux")]
    {
        push_unique(&mut roots, PathBuf::from("/usr/share/applications"));
        if let Ok(home) = std::env::var("HOME") {
            push_unique(
                &mut roots,
                PathBuf::from(home).join(".local/share/applications"),
            );
        }
    }
    roots
}

fn push_unique(roots: &mut Vec<PathBuf>, path: PathBuf) {
    if roots.iter().any(|e| e == &path) {
        return;
    }
    roots.push(path);
}

fn db_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("com", "rush", "Rush").map(|d| {
        let dir = d.data_dir();
        let _ = std::fs::create_dir_all(dir);
        dir.join("index.sqlite3")
    })
}

fn chrono_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
