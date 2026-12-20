//! Capture timing log: one line per capture in `capture-timings.log` in the
//! app data directory, newest last, at most `MAX_LINES`. Local only, nothing
//! is sent anywhere. Writing is best-effort and never delays the capture.

use std::path::Path;
use std::sync::Mutex;
use tauri::Manager;

pub const FILE_NAME: &str = "capture-timings.log";
pub const MAX_LINES: usize = 200;

/// Field values come from the frontend: no line breaks, bounded length.
fn clean(field: &str, max: usize) -> String {
    field.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// `2026-11-05 14:03:12.345  hotkey  total=2512ms  capture_fullscreen=2301ms ...  ok  debug 1.2.0`
pub fn format_line(stamp: &str, trigger: &str, total_ms: u64, phases: &str, result: &str, build: &str) -> String {
    format!(
        "{stamp}  {}  total={total_ms}ms  {}  {}  {build}",
        clean(trigger, 20),
        clean(phases, 300),
        clean(result, 20),
    )
}

/// The existing log plus `line`, keeping only the newest `max` lines.
pub fn append_trimmed(existing: &str, line: &str, max: usize) -> String {
    let mut lines: Vec<&str> = existing.lines().filter(|l| !l.is_empty()).collect();
    lines.push(line);
    let start = lines.len().saturating_sub(max);
    let mut out = lines[start..].join("\n");
    out.push('\n');
    out
}

fn append(dir: &Path, line: &str) -> std::io::Result<()> {
    // Two captures finishing at once must not drop each other's line.
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::create_dir_all(dir)?;
    let path = dir.join(FILE_NAME);
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    std::fs::write(&path, append_trimmed(&existing, line, MAX_LINES))
}

/// Records one capture. Returns at once; the file is written on its own
/// thread and any error is ignored.
#[tauri::command]
pub fn log_capture_timing(app: tauri::AppHandle, trigger: String, total_ms: u64, phases: String, result: String) {
    let Ok(dir) = app.path().app_data_dir() else { return };
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f").to_string();
    let kind = if cfg!(debug_assertions) { "debug" } else { "release" };
    let build = format!("{kind} {}", app.package_info().version);
    let line = format_line(&stamp, &trigger, total_ms, &phases, &result, &build);
    std::thread::spawn(move || {
        let _ = append(&dir, &line);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_carries_every_field_without_line_breaks() {
        let line = format_line(
            "2026-11-05 14:03:12.345",
            "hotkey",
            2512,
            "capture_fullscreen=2301ms\ndecode_draw=95ms",
            "ok\r\n",
            "debug 1.2.0",
        );
        assert_eq!(
            line,
            "2026-11-05 14:03:12.345  hotkey  total=2512ms  capture_fullscreen=2301msdecode_draw=95ms  ok  debug 1.2.0"
        );
    }

    #[test]
    fn keeps_only_the_newest_lines() {
        let mut log = String::new();
        for i in 0..205 {
            log = append_trimmed(&log, &format!("line {i}"), MAX_LINES);
        }
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), MAX_LINES);
        assert_eq!(lines[0], "line 5");
        assert_eq!(lines[MAX_LINES - 1], "line 204");
        assert!(log.ends_with('\n'));
        assert_eq!(append_trimmed("", "first", MAX_LINES), "first\n");
    }

    #[test]
    fn writes_into_a_missing_directory() {
        let dir = std::env::temp_dir().join(format!("shotsense-capture-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        append(&dir, "a").unwrap();
        append(&dir, "b").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(FILE_NAME)).unwrap(), "a\nb\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
