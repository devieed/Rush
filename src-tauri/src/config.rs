use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use crate::index::default_roots;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SummonGesture {
    /// tap = 连击某个键；shortcut = 传统组合键
    pub mode: String,
    pub enabled: bool,
    /// 显示名 / 存储名，如 "Ctrl"、"Alt"、"Space"
    pub key: String,
    /// 连击次数 1..=5
    pub taps: u32,
    /// 完成连击的时间窗（毫秒）
    pub window_ms: u32,
    /// 传统组合键，如 "Ctrl+Shift+Space"
    pub shortcut: String,
    /// 全屏游戏/应用中禁用唤起（Listary 同款）
    #[serde(default)]
    pub disable_in_fullscreen: bool,
}

impl Default for SummonGesture {
    fn default() -> Self {
        Self {
            mode: "tap".into(),
            enabled: true,
            key: "Ctrl".into(),
            taps: 2,
            window_ms: 400,
            shortcut: "Ctrl+Shift+Space".into(),
            disable_in_fullscreen: true,
        }
    }
}

/// 用第三方文件管理器打开文件夹（对应 Listary「打开文件夹用」）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenFolderWith {
    pub enabled: bool,
    pub path: String,
    /// 参数模板，`%1` 替换为文件夹路径
    pub args: String,
}

impl Default for OpenFolderWith {
    fn default() -> Self {
        Self {
            enabled: false,
            path: String::new(),
            args: "%1".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub roots: Vec<String>,
    #[serde(default)]
    pub summon: SummonGesture,
    #[serde(default)]
    pub launch_at_startup: bool,
    /// 失焦时隐藏启动器
    #[serde(default = "default_true")]
    pub hide_on_blur: bool,
    /// 搜索结果条数上限
    #[serde(default = "default_max_results")]
    pub max_results: u32,
    #[serde(default)]
    pub open_folder: OpenFolderWith,
    /// auto | never | interval
    #[serde(default = "default_rescan_mode")]
    pub rescan_mode: String,
    /// interval 模式下的分钟数
    #[serde(default = "default_rescan_minutes")]
    pub rescan_interval_minutes: u32,
    /// 忽略的路径前缀（不索引、不出现在结果）
    #[serde(default)]
    pub ignore_paths: Vec<String>,
    /// 额外跳过的目录/文件名（大小写不敏感，精确匹配文件名）
    #[serde(default)]
    pub ignore_names: Vec<String>,
    /// 启用内置类型过滤器 folder: / file: / doc: 等
    #[serde(default = "default_true")]
    pub enable_type_filters: bool,
        /// 皮肤 id：midnight | graphite | aurora | paper | ember
    #[serde(default = "default_skin")]
    pub skin: String,
    #[serde(default)]
    pub quick_type: QuickType,
    /// UI language: zh-CN / zh-TW / en / es / de / ja / ko / system
    #[serde(default = "default_locale")]
    pub locale: String,
    /// False only on a brand-new install (Default). Missing field on old configs → true.
    #[serde(default = "default_true")]
    pub first_launch_done: bool,
    /// Whether the “stays in tray” tip was shown.
    #[serde(default = "default_true")]
    pub tray_tip_shown: bool,
}

/// 在资源管理器 / 桌面直接打字拉起的快速筛选
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickType {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub allow_desktop: bool,
    /// 不允许拉起的路径前缀：盘符 `D:\` 或某个目录
    #[serde(default)]
    pub blocked_paths: Vec<String>,
}

impl Default for QuickType {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_desktop: true,
            blocked_paths: Vec::new(),
        }
    }
}

fn default_true() -> bool {
    true
}
fn default_max_results() -> u32 {
    40
}
fn default_rescan_mode() -> String {
    "auto".into()
}
fn default_rescan_minutes() -> u32 {
    60
}
fn default_skin() -> String {
    "midnight".into()
}
fn default_locale() -> String {
    "system".into()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            roots: default_roots()
                .into_iter()
                .filter_map(|p| p.to_str().map(|s| s.to_string()))
                .collect(),
            summon: SummonGesture::default(),
            launch_at_startup: false,
            hide_on_blur: true,
            max_results: 40,
            open_folder: OpenFolderWith::default(),
            rescan_mode: default_rescan_mode(),
            rescan_interval_minutes: default_rescan_minutes(),
            ignore_paths: Vec::new(),
            ignore_names: Vec::new(),
            enable_type_filters: true,
            skin: default_skin(),
            quick_type: QuickType::default(),
            locale: default_locale(),
            first_launch_done: false,
            tray_tip_shown: false,
        }
    }
}

fn config_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("com", "rush", "Rush").map(|dirs| {
        let dir = dirs.config_dir();
        let _ = fs::create_dir_all(dir);
        dir.join("config.json")
    })
}

pub fn normalize_config(mut cfg: AppConfig) -> AppConfig {
    cfg.summon.taps = cfg.summon.taps.clamp(1, 5);
    cfg.summon.window_ms = cfg.summon.window_ms.clamp(150, 2000);
    if cfg.summon.key.trim().is_empty() {
        cfg.summon.key = "Ctrl".into();
    }
    if cfg.summon.shortcut.trim().is_empty() {
        cfg.summon.shortcut = "Ctrl+Shift+Space".into();
    }
    if cfg.summon.mode != "tap" && cfg.summon.mode != "shortcut" {
        cfg.summon.mode = "tap".into();
    }
    cfg.max_results = cfg.max_results.clamp(10, 100);
    if cfg.open_folder.args.trim().is_empty() {
        cfg.open_folder.args = "%1".into();
    }
    match cfg.rescan_mode.as_str() {
        "never" | "interval" | "auto" => {}
        _ => cfg.rescan_mode = "auto".into(),
    }
    cfg.rescan_interval_minutes = cfg.rescan_interval_minutes.clamp(5, 24 * 60);
    cfg.roots = cfg
        .roots
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    cfg.ignore_paths = cfg
        .ignore_paths
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    cfg.ignore_names = cfg
        .ignore_names
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    match cfg.skin.as_str() {
        "midnight" | "graphite" | "aurora" | "paper" | "ember" => {}
        _ => cfg.skin = default_skin(),
    }
    let loc = cfg.locale.trim();
    if loc.is_empty() {
        cfg.locale = default_locale();
    } else {
        cfg.locale = loc.to_string();
    }
    cfg.quick_type.blocked_paths = cfg
        .quick_type
        .blocked_paths
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    cfg
}

pub fn load_config() -> AppConfig {
    let Some(path) = config_path() else {
        return AppConfig::default();
    };

    if !path.exists() {
        let cfg = AppConfig::default();
        let _ = save_config(&cfg);
        return cfg;
    }

    match fs::read_to_string(&path) {
        Ok(raw) => {
            let cfg: AppConfig =
                serde_json::from_str(&raw).unwrap_or_else(|_| AppConfig::default());
            normalize_config(cfg)
        }
        Err(_) => AppConfig::default(),
    }
}

pub fn save_config(cfg: &AppConfig) -> Result<(), String> {
    let path = config_path().ok_or_else(|| "config path unavailable".to_string())?;
    let raw = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    fs::write(path, raw).map_err(|e| e.to_string())
}

pub fn roots_from_config(cfg: &AppConfig) -> Vec<PathBuf> {
    cfg.roots
        .iter()
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .collect()
}

pub fn config_file_path_string() -> String {
    config_path()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}
