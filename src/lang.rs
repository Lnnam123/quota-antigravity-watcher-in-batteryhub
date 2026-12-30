//! Lightweight translation lookup from `lang/<code>.txt` (`English text = translation`).
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

static WORDS: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Loads `lang/<code>.txt` if present; falls back to English keys if missing.
pub fn set_language(code: &str) {
    let clean: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let mut map = HashMap::new();
    if !clean.is_empty() {
        let path = format!("lang/{clean}.txt");
        if let Ok(content) = std::fs::read_to_string(&path) {
            for line in content.lines() {
                let line = line.trim_end_matches('\r');
                if line.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = line.split_once(" = ") {
                    if !k.is_empty() && !v.trim().is_empty() {
                        map.insert(k.to_owned(), v.to_owned());
                    }
                }
            }
        }
    }
    *WORDS.lock().unwrap_or_else(|e| e.into_inner()) = map;
}

pub fn tr(key: &str) -> String {
    WORDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(key)
        .cloned()
        .unwrap_or_else(|| key.to_owned())
}

pub fn trf(key: &str, vars: &[(&str, &str)]) -> String {
    let mut out = tr(key);
    for (name, value) in vars {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}
