//! Fetches and parses Google Antigravity model quotas via the official Antigravity CLI (`agy`).
use crate::lang::{tr, trf};
use crate::settings::DisplayMode;
use serde::Deserialize;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Deserialize)]
struct CliEnvelope {
    status: Option<String>,
    command: Option<CliCommand>,
}

#[derive(Debug, Clone, Deserialize)]
struct CliCommand {
    data: Option<UsageData>,
}

#[derive(Debug, Clone, Deserialize)]
struct UsageData {
    #[serde(default)]
    groups: Vec<RawGroup>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawGroup {
    name: String,
    #[serde(default)]
    buckets: Vec<RawBucket>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawBucket {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    window: String,
    remaining_fraction: f64,
    #[serde(default)]
    reset_time: String,
}

/// Normalized quota bucket for display.
#[derive(Debug, Clone, PartialEq)]
pub struct Bucket {
    pub id: String,
    pub window: String,
    pub label: String,
    /// Remaining percentage (0..=100).
    pub remaining_pct: u32,
    /// Remaining fraction (0.0..=1.0).
    pub remaining_fraction: f64,
    /// UTC epoch seconds of the next reset, if known and > 0.
    pub reset_epoch: Option<u64>,
}

/// Normalized model group (e.g. "Gemini Models", "Claude and GPT models").
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub name: String,
    pub buckets: Vec<Bucket>,
}

impl Group {
    pub fn lowest_pct(&self) -> Option<u32> {
        self.buckets.iter().map(|b| b.remaining_pct).min()
    }
}

/// Snapshot of the latest quota fetch.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub groups: Vec<Group>,
    pub fetched_at: Option<Instant>,
    pub loading: bool,
    pub error: Option<String>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            groups: Vec::new(),
            fetched_at: None,
            loading: true,
            error: None,
        }
    }
}

impl Snapshot {
    pub fn lowest_pct(&self) -> Option<u32> {
        self.groups.iter().filter_map(Group::lowest_pct).min()
    }

    pub fn bucket_by_id(&self, id: &str) -> Option<&Bucket> {
        self.groups
            .iter()
            .flat_map(|g| g.buckets.iter())
            .find(|b| b.id.eq_ignore_ascii_case(id))
    }

    /// Computes `(text, fill, is_low, room)` for BatteryHub's taskbar `readings` protocol.
    pub fn taskbar_reading(&self, mode: DisplayMode, low_at: u32) -> (String, u32, bool, String) {
        if self.groups.is_empty() {
            if self.loading {
                return ("\u{2026}".into(), 0, false, "100%".into());
            }
            return ("\u{2014}".into(), 0, true, "100%".into());
        }

        match mode {
            DisplayMode::Lowest => {
                let pct = self.lowest_pct().unwrap_or(0);
                (format!("{pct}%"), pct, pct <= low_at, "100%".into())
            }
            DisplayMode::Gemini5h => {
                let pct = self
                    .bucket_by_id("gemini-5h")
                    .or_else(|| self.first_window("5h"))
                    .map(|b| b.remaining_pct)
                    .or_else(|| self.lowest_pct())
                    .unwrap_or(0);
                (format!("{pct}%"), pct, pct <= low_at, "100%".into())
            }
            DisplayMode::GeminiWeekly => {
                let pct = self
                    .bucket_by_id("gemini-weekly")
                    .or_else(|| self.first_window("weekly"))
                    .map(|b| b.remaining_pct)
                    .or_else(|| self.lowest_pct())
                    .unwrap_or(0);
                (format!("{pct}%"), pct, pct <= low_at, "100%".into())
            }
            DisplayMode::EachGroup => {
                let pcts: Vec<u32> = self.groups.iter().filter_map(Group::lowest_pct).collect();
                if pcts.is_empty() {
                    return ("\u{2014}".into(), 0, true, "100%".into());
                }
                let text = pcts
                    .iter()
                    .map(|p| format!("{p}%"))
                    .collect::<Vec<_>>()
                    .join(" \u{00b7} ");
                let room = vec!["100%"; pcts.len()].join(" \u{00b7} ");
                let min_pct = pcts.into_iter().min().unwrap_or(0);
                (text, min_pct, min_pct <= low_at, room)
            }
        }
    }

    fn first_window(&self, window: &str) -> Option<&Bucket> {
        self.groups
            .iter()
            .flat_map(|g| g.buckets.iter())
            .find(|b| b.window.eq_ignore_ascii_case(window))
    }
}

/// Locates `agy.exe`, checking standard installation locations before falling back to `PATH`.
fn find_agy() -> PathBuf {
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let base = PathBuf::from(&profile);
        for candidate in [
            base.join(".gemini").join("bin").join("agy.exe"),
            base.join(".gemini").join("antigravity").join("bin").join("agy.exe"),
        ] {
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let candidate = PathBuf::from(local).join("agy").join("bin").join("agy.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    if let Some(roaming) = std::env::var_os("APPDATA") {
        let candidate = PathBuf::from(roaming).join("Antigravity").join("bin").join("agy.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("agy")
}

/// Executes `agy` with `CREATE_NO_WINDOW` so no console window flashes on Windows.
fn run_agy(args: &[&str]) -> Result<String, String> {
    let bin = find_agy();
    let output = Command::new(&bin)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to run {}: {e}", bin.display()))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();

    if !output.status.success() {
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(if detail.is_empty() {
            format!("agy exited with {}", output.status)
        } else {
            detail
        });
    }
    Ok(stdout)
}

/// Queries Antigravity quota using `agy usage --json` (fast direct subcommand in agy 1.5.22+),
/// falling back to `agy -p /usage --output-format json` for older CLI versions.
pub fn fetch() -> Result<Vec<Group>, String> {
    match run_agy(&["usage", "--json"]).and_then(|s| parse_usage_json(&s)) {
        Ok(groups) => Ok(groups),
        Err(first_err) => run_agy(&["-p", "/usage", "--output-format", "json"])
            .and_then(|s| parse_usage_json(&s))
            .map_err(|_| first_err),
    }
}

/// Parses the JSON output of `agy -p "/usage" --output-format json` or `agy usage --json`.
pub fn parse_usage_json(raw: &str) -> Result<Vec<Group>, String> {
    let json_slice = raw
        .find('{')
        .map(|i| &raw[i..])
        .ok_or_else(|| "No JSON object in agy output".to_owned())?;

    let env: CliEnvelope =
        serde_json::from_str(json_slice).map_err(|e| format!("Invalid usage JSON: {e}"))?;

    if let Some(status) = env.status.as_deref() {
        if !status.eq_ignore_ascii_case("SUCCESS") {
            return Err(format!("agy returned status {status}"));
        }
    }

    let data = env
        .command
        .and_then(|c| c.data)
        .ok_or_else(|| "Missing command.data in usage JSON".to_owned())?;

    let groups = data
        .groups
        .into_iter()
        .map(|g| {
            let mut buckets: Vec<Bucket> = g
                .buckets
                .into_iter()
                .map(|b| {
                    let frac = b.remaining_fraction.clamp(0.0, 1.0);
                    let pct = (frac * 100.0).round().clamp(0.0, 100.0) as u32;
                    let label = if !b.name.is_empty() {
                        b.name
                    } else {
                        b.window.clone()
                    };
                    Bucket {
                        id: b.id,
                        window: b.window,
                        label,
                        remaining_pct: pct,
                        remaining_fraction: frac,
                        reset_epoch: parse_iso8601_utc(&b.reset_time).filter(|&ts| ts > 0),
                    }
                })
                .collect();

            buckets.sort_by_key(|b| match b.window.as_str() {
                "5h" => 0,
                "daily" => 1,
                "weekly" => 2,
                _ => 3,
            });

            Group {
                name: g.name,
                buckets,
            }
        })
        .collect();

    Ok(groups)
}

/// Formats a bucket's window label in the active language.
pub fn window_label(bucket: &Bucket) -> String {
    match bucket.window.as_str() {
        "5h" => tr("5-hour"),
        "weekly" => tr("Weekly"),
        _ => bucket.label.clone(),
    }
}

/// Formats a reset countdown like `"Resets in 4h 56m"` or `"Full"`.
pub fn reset_text(bucket: &Bucket) -> String {
    let Some(target) = bucket.reset_epoch else {
        return tr("Full");
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if target <= now {
        return tr("Full");
    }
    let diff = target - now;
    let days = diff / 86_400;
    let hours = (diff % 86_400) / 3_600;
    let mins = (diff % 3_600) / 60;
    let secs = diff % 60;
    let span = if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m {secs:02}s")
    } else {
        format!("{secs}s")
    };
    trf("Resets in {t}", &[("t", &span)])
}

/// Parses an ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`, optional fractional seconds)
/// into Unix epoch seconds without external date/time crates.
pub fn parse_iso8601_utc(s: &str) -> Option<u64> {
    let s = s.trim();
    let s = s.strip_suffix('Z').or_else(|| s.strip_suffix('z'))?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: u32 = d.next()?.parse().ok()?;
    let day: u32 = d.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    let time_main = time.split('.').next()?;
    let mut t = time_main.split(':');
    let hour: u64 = t.next()?.parse().ok()?;
    let min: u64 = t.next()?.parse().ok()?;
    let sec: u64 = t.next()?.parse().ok()?;
    if hour > 23 || min > 59 || sec > 59 {
        return None;
    }

    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400) as u64;
    let m = month as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe as i64 - 719_468;
    if days < 0 {
        return None;
    }
    Some(days as u64 * 86_400 + hour * 3_600 + min * 60 + sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"conversation_id":"","status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":0.9899833,"reset_time":"2027-01-06T09:33:23Z"},{"id":"gemini-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":0.9799333,"reset_time":"2026-12-30T14:33:23Z"}]},{"name":"Claude and GPT models","buckets":[{"id":"3p-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":1,"reset_time":"1970-01-01T00:00:00Z"},{"id":"3p-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":1,"reset_time":"1970-01-01T00:00:00Z"}]}]}}}"#;

    #[test]
    fn parses_real_agy_usage_json() {
        let groups = parse_usage_json(SAMPLE).unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].name, "Gemini Models");
        assert_eq!(groups[0].buckets[0].id, "gemini-5h");
        assert_eq!(groups[0].buckets[0].remaining_pct, 98);
        assert_eq!(groups[0].buckets[1].id, "gemini-weekly");
        assert_eq!(groups[0].buckets[1].remaining_pct, 99);
        assert_eq!(groups[1].buckets[0].reset_epoch, None);
    }

    #[test]
    fn parses_iso8601_utc_timestamps() {
        assert_eq!(parse_iso8601_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso8601_utc("2026-12-30T14:33:23Z"), Some(1_798_641_203));
    }

    #[test]
    fn taskbar_readings_by_mode() {
        let snap = Snapshot {
            groups: parse_usage_json(SAMPLE).unwrap(),
            fetched_at: Some(Instant::now()),
            loading: false,
            error: None,
        };
        assert_eq!(snap.taskbar_reading(DisplayMode::Lowest, 20), ("98%".into(), 98, false, "100%".into()));
        assert_eq!(snap.taskbar_reading(DisplayMode::GeminiWeekly, 20), ("99%".into(), 99, false, "100%".into()));
        assert_eq!(snap.taskbar_reading(DisplayMode::EachGroup, 20), ("98% \u{00b7} 100%".into(), 98, false, "100% \u{00b7} 100%".into()));
    }
}
