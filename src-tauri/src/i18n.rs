//! Minimal tray / window-title strings. Full UI strings live in the frontend.

pub fn resolve_locale(configured: &str) -> &'static str {
    let raw = configured.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("system") || raw.eq_ignore_ascii_case("auto") {
        return system_locale();
    }
    match normalize(raw) {
        "zh-CN" | "zh-TW" | "en" | "es" | "de" | "ja" | "ko" => normalize(raw),
        other if other.starts_with("zh") => {
            if other.contains("TW") || other.contains("HK") || other.contains("MO") || other.contains("Hant") {
                "zh-TW"
            } else {
                "zh-CN"
            }
        }
        other if other.starts_with("es") => "es",
        other if other.starts_with("de") => "de",
        other if other.starts_with("ja") => "ja",
        other if other.starts_with("ko") => "ko",
        _ => "en",
    }
}

fn normalize(s: &str) -> &'static str {
    let lower = s.replace('_', "-");
    let lower = lower.to_ascii_lowercase();
    if lower == "zh-cn" || lower == "zh" || lower == "zh-hans" {
        return "zh-CN";
    }
    if lower == "zh-tw" || lower == "zh-hk" || lower == "zh-mo" || lower == "zh-hant" {
        return "zh-TW";
    }
    if lower.starts_with("en") {
        return "en";
    }
    if lower.starts_with("es") {
        return "es";
    }
    if lower.starts_with("de") {
        return "de";
    }
    if lower.starts_with("ja") {
        return "ja";
    }
    if lower.starts_with("ko") {
        return "ko";
    }
    "en"
}

fn system_locale() -> &'static str {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
        unsafe {
            let mut buf = [0u16; 85];
            let n = GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32);
            if n > 1 {
                let s = String::from_utf16_lossy(&buf[..(n as usize - 1)]);
                return normalize(&s);
            }
        }
    }
    "en"
}

pub fn tray_labels(locale: &str) -> [&'static str; 4] {
    match resolve_locale(locale) {
        "zh-CN" => ["显示 Rush", "设置", "重建索引", "退出"],
        "zh-TW" => ["顯示 Rush", "設定", "重建索引", "結束"],
        "es" => ["Mostrar Rush", "Ajustes", "Reconstruir índice", "Salir"],
        "de" => ["Rush anzeigen", "Einstellungen", "Index neu aufbauen", "Beenden"],
        "ja" => ["Rush を表示", "設定", "インデックス再構築", "終了"],
        "ko" => ["Rush 표시", "설정", "인덱스 재구축", "종료"],
        _ => ["Show Rush", "Settings", "Rebuild index", "Quit"],
    }
}

pub fn settings_window_title(locale: &str) -> &'static str {
    match resolve_locale(locale) {
        "zh-CN" => "Rush 设置",
        "zh-TW" => "Rush 設定",
        "es" => "Ajustes de Rush",
        "de" => "Rush-Einstellungen",
        "ja" | "ko" => "Rush 設定",
        _ => "Rush Settings",
    }
}
