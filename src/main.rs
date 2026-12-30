//! BatteryHub add-on: Google Antigravity Quota monitor.
//!
//! Communicates with BatteryHub over newline-delimited JSON on stdin/stdout (`docs/ADDONS.md`).
//! Uses `kind: "draw"` with `readings` for native taskbar rendering, plus a custom-drawn hover
//! card (view 2) and vector icon (views 3 & 4) transferred via Windows named shared memory.
#![windows_subsystem = "windows"]

mod card;
mod draw;
mod lang;
mod quota;
mod settings;

use quota::Snapshot;
use serde_json::json;
use std::io::{self, BufRead, BufWriter, Write};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

struct SharedState {
    snapshot: Snapshot,
    refresh_requested: bool,
    look_gen: u64,
    last_reading: String,
    stop: bool,
}

type Out = Arc<Mutex<BufWriter<io::Stdout>>>;

fn say(out: &Out, value: &serde_json::Value) {
    if let Ok(mut w) = out.lock() {
        let _ = writeln!(w, "{value}");
        let _ = w.flush();
    }
}

fn log_msg(out: &Out, msg: &str) {
    say(out, &json!({ "log": msg }));
}

fn emit_reading(out: &Out, state: &mut SharedState, force: bool) {
    let mode = settings::display_mode();
    let low_at = settings::low_threshold();
    let red = settings::red_when_low();
    let (text, fill, is_low, room) = state.snapshot.taskbar_reading(mode, low_at);
    let payload = json!({
        "readings": [{
            "widget": "quota",
            "text": text,
            "fill": fill,
            "hot": is_low && red,
            "room": [room],
            "click": "refresh"
        }]
    })
    .to_string();

    if force || payload != state.last_reading {
        state.last_reading = payload.clone();
        if let Ok(mut w) = out.lock() {
            let _ = writeln!(w, "{payload}");
            let _ = w.flush();
        }
    }
}

fn parse_colors(raw: &str) -> Vec<u32> {
    raw.split(',')
        .filter(|s| !s.is_empty())
        .filter_map(|s| {
            let hex = s.trim().trim_start_matches("0x").trim_start_matches("0X");
            u32::from_str_radix(hex, 16).ok()
        })
        .collect()
}

fn handle_draw(out: &Out, shared: &Arc<(Mutex<SharedState>, Condvar)>, rest: &str) {
    let parts: Vec<&str> = rest.splitn(9, ' ').collect();
    if parts.len() < 8 {
        return;
    }
    let key = parts[0];
    let view: u32 = parts[1].parse().unwrap_or(99);
    let h: i32 = parts[2].parse().unwrap_or(0);
    let scale: f32 = parts[3].parse::<f32>().unwrap_or(1.0).clamp(0.5, 4.0);
    let light = parts[4] != "0";
    let memory = parts[6];
    let colors_raw = parts[7];
    let name = parts.get(8).copied().unwrap_or("Antigravity Quota");

    match view {
        2 => {
            let (snap, look_gen, should_wake) = {
                let mut guard = shared.0.lock().unwrap_or_else(|e| e.into_inner());
                // If user opens hover card and data is stale (> 5s) and not already syncing, trigger a live refresh.
                let stale = guard
                    .snapshot
                    .fetched_at
                    .is_some_and(|t| t.elapsed() >= Duration::from_secs(5));
                let wake = stale && !guard.snapshot.loading && !guard.refresh_requested;
                if wake {
                    guard.refresh_requested = true;
                }
                (guard.snapshot.clone(), guard.look_gen, wake)
            };
            if should_wake {
                shared.1.notify_all();
            }
            let parsed = parse_colors(colors_raw);
            let look = card::Look::new(&parsed, light, scale)
                .unwrap_or_else(|| card::Look::fallback(light, scale));
            let c = card::card(name, &snap, settings::low_threshold(), &look);
            if draw::write_shared_memory(memory, &c.px) {
                say(
                    out,
                    &json!({
                        "drawn": key,
                        "w": c.w,
                        "h": c.h,
                        "next": 1000,
                        "look": look_gen,
                        "areas": c.areas,
                        "backed": false
                    }),
                );
            } else {
                say(out, &json!({ "drawn": key }));
            }
        }
        3 | 4 if (1..=256).contains(&h) => {
            let px: Vec<u32> = card::icon(h)
                .a
                .iter()
                .map(|&a| a as u32 * 0x0101_0101)
                .collect();
            if draw::write_shared_memory(memory, &px) {
                say(
                    out,
                    &json!({
                        "drawn": key,
                        "w": h,
                        "h": h,
                        "next": 0,
                        "look": 0,
                        "areas": [],
                        "backed": false
                    }),
                );
            } else {
                say(out, &json!({ "drawn": key }));
            }
        }
        _ => {
            say(out, &json!({ "drawn": key }));
        }
    }
}

fn spawn_poller(shared: Arc<(Mutex<SharedState>, Condvar)>, out: Out) {
    thread::spawn(move || {
        loop {
            let should_stop = {
                let mut guard = shared.0.lock().unwrap_or_else(|e| e.into_inner());
                if guard.stop {
                    true
                } else {
                    guard.refresh_requested = false;
                    guard.snapshot.loading = true;
                    guard.look_gen = guard.look_gen.wrapping_add(1);
                    false
                }
            };
            if should_stop {
                break;
            }

            let result = quota::fetch();

            {
                let mut guard = shared.0.lock().unwrap_or_else(|e| e.into_inner());
                guard.snapshot.loading = false;
                match result {
                    Ok(groups) => {
                        guard.snapshot.groups = groups;
                        guard.snapshot.fetched_at = Some(Instant::now());
                        guard.snapshot.error = None;
                    }
                    Err(err) => {
                        log_msg(&out, &format!("quota fetch failed: {err}"));
                        guard.snapshot.error = Some(err);
                    }
                }
                guard.look_gen = guard.look_gen.wrapping_add(1);
                emit_reading(&out, &mut guard, false);
            }
            say(&out, &json!({ "redraw": true }));

            let wait_dur = Duration::from_secs(settings::refresh_every_secs());
            let deadline = Instant::now() + wait_dur;
            let mut guard = shared.0.lock().unwrap_or_else(|e| e.into_inner());
            while !guard.stop && !guard.refresh_requested {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                let (g, _) = shared
                    .1
                    .wait_timeout(guard, deadline.saturating_duration_since(now))
                    .unwrap_or_else(|e| e.into_inner());
                guard = g;
            }
            if guard.stop {
                break;
            }
        }
    });
}

fn trigger_refresh(shared: &Arc<(Mutex<SharedState>, Condvar)>, out: &Out) {
    {
        let mut guard = shared.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.refresh_requested = true;
        guard.snapshot.loading = true;
        guard.look_gen = guard.look_gen.wrapping_add(1);
    }
    shared.1.notify_all();
    say(out, &json!({ "redraw": true }));
}

fn main() {
    settings::load();
    let out: Out = Arc::new(Mutex::new(BufWriter::new(io::stdout())));
    let shared = Arc::new((
        Mutex::new(SharedState {
            snapshot: Snapshot::default(),
            refresh_requested: true,
            look_gen: 1,
            last_reading: String::new(),
            stop: false,
        }),
        Condvar::new(),
    ));

    say(
        &out,
        &json!({
            "menu": [{
                "command": "refresh",
                "name": "Refresh quota",
                "glyph": "E72C",
                "on": false
            }]
        }),
    );
    {
        let mut guard = shared.0.lock().unwrap_or_else(|e| e.into_inner());
        emit_reading(&out, &mut guard, true);
    }

    spawn_poller(Arc::clone(&shared), Arc::clone(&out));

    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
        match cmd {
            "set" => {
                let (key, val) = rest.split_once(' ').unwrap_or((rest, ""));
                settings::set(key, val);
                {
                    let mut guard = shared.0.lock().unwrap_or_else(|e| e.into_inner());
                    guard.look_gen = guard.look_gen.wrapping_add(1);
                    emit_reading(&out, &mut guard, false);
                }
                shared.1.notify_all();
                say(&out, &json!({ "redraw": true }));
            }
            "lang" => {
                lang::set_language(rest.trim());
                {
                    let mut guard = shared.0.lock().unwrap_or_else(|e| e.into_inner());
                    guard.look_gen = guard.look_gen.wrapping_add(1);
                }
                say(&out, &json!({ "redraw": true }));
            }
            "refresh" | "click" | "press" => {
                trigger_refresh(&shared, &out);
            }
            "draw" => {
                handle_draw(&out, &shared, rest);
            }
            _ => {}
        }
    }

    {
        let mut guard = shared.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.stop = true;
    }
    shared.1.notify_all();
}
