//! Persistent settings stored in `settings.ini` inside the add-on's working directory.
//! BatteryHub reads `settings.ini` to display current values and sends `set <key> <value>` on stdin
//! whenever the user changes a setting.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

static SETTINGS: Mutex<Option<BTreeMap<String, String>>> = Mutex::new(None);

fn file_path() -> PathBuf {
    PathBuf::from("settings.ini")
}

/// Loads `settings.ini` from the current working directory.
pub fn load() {
    let path = file_path();
    let map: BTreeMap<String, String> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim_end_matches('\r').to_owned()))
        .filter(|(k, _)| !k.is_empty())
        .collect();
    *SETTINGS.lock().unwrap_or_else(|e| e.into_inner()) = Some(map);
}

fn save_locked(map: &BTreeMap<String, String>) {
    let text: String = map.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    let path = file_path();
    let tmp = path.with_extension("ini.new");
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Updates `key` in `settings.ini` (empty value removes the key).
pub fn set(key: &str, value: &str) {
    if key.is_empty() || key.contains(['=', '\n', '\r']) || value.contains(['\n', '\r']) {
        return;
    }
    let mut guard = SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(BTreeMap::new);
    if value.is_empty() {
        map.remove(key);
    } else {
        map.insert(key.to_owned(), value.to_owned());
    }
    save_locked(map);
}

pub fn get_str(key: &str) -> String {
    SETTINGS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(key).cloned())
        .unwrap_or_default()
}

pub fn get_u32(key: &str, default: u32) -> u32 {
    get_str(key).trim().parse().unwrap_or(default)
}

pub fn get_bool(key: &str, default: bool) -> bool {
    get_str(key).trim().parse::<u32>().map_or(default, |v| v != 0)
}

/// Taskbar display mode configured by `Display`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    /// Minimum remaining percentage across all quota buckets.
    Lowest,
    /// Gemini 5-hour bucket.
    Gemini5h,
    /// Gemini weekly bucket.
    GeminiWeekly,
    /// Lowest percentage per model group, separated by ` · `.
    EachGroup,
}

pub fn display_mode() -> DisplayMode {
    match get_u32("Display", 0) {
        1 => DisplayMode::Gemini5h,
        2 => DisplayMode::GeminiWeekly,
        3 => DisplayMode::EachGroup,
        _ => DisplayMode::Lowest,
    }
}

/// Polling interval in seconds (`RefreshEverySec`, default 5s realtime, clamped to 3..=3600).
pub fn refresh_every_secs() -> u64 {
    get_u32("RefreshEverySec", 5).clamp(3, 3600) as u64
}

/// Percentage threshold at or below which quota is considered low (`LowAt`).
pub fn low_threshold() -> u32 {
    get_u32("LowAt", 20).clamp(1, 99)
}

/// Whether to highlight the taskbar widget in red when quota is low (`RedWhenLow`).
pub fn red_when_low() -> bool {
    get_bool("RedWhenLow", true)
}
