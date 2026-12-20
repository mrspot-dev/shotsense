use arboard::{Clipboard, ImageData};
use base64::Engine;
use screenshots::image::{imageops, ImageFormat, RgbaImage};
use screenshots::Screen;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Temp PNGs from clipboard-only mode are kept for a day — the clipboard holds
/// their path, so they cannot be deleted right after writing.
pub const TEMP_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

pub fn temp_capture_dir() -> PathBuf {
    std::env::temp_dir().join("shotsense")
}

/// Delete leftover clipboard-only captures older than `max_age`.
/// Best-effort: a missing directory or an undeletable file is not an error.
/// Returns how many files were removed.
pub fn cleanup_temp_captures(dir: &Path, max_age: Duration) -> usize {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return 0,
    };
    let now = SystemTime::now();
    let mut removed = 0;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("png") {
            continue;
        }
        let age = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| now.duration_since(m).ok());
        if let Some(age) = age {
            if age > max_age && std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

/// Diagnose capture pipeline — returns detailed info about screens and capture ability
#[tauri::command]
pub async fn diagnose_capture() -> Result<String, String> {
    let mut report = String::new();

    // Step 1: enumerate screens
    match Screen::all() {
        Ok(screens) => {
            report.push_str(&format!("Screens found: {}\n", screens.len()));
            for (i, s) in screens.iter().enumerate() {
                let info = s.display_info;
                report.push_str(&format!(
                    "  [{}] {}x{} @ ({},{}) scale={:.1} primary={}\n",
                    i, info.width, info.height, info.x, info.y, info.scale_factor, info.is_primary
                ));
            }

            // Step 2: try capturing each screen
            for (i, s) in screens.iter().enumerate() {
                report.push_str(&format!("\nCapture test screen [{}]: ", i));
                match s.capture() {
                    Ok(img) => {
                        let (w, h) = (img.width(), img.height());
                        let mut png_bytes: Vec<u8> = Vec::new();
                        match img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png) {
                            Ok(_) => report.push_str(&format!(
                                "OK ({}x{}, {} bytes PNG)", w, h, png_bytes.len()
                            )),
                            Err(e) => report.push_str(&format!("PNG encode FAILED: {}", e)),
                        }
                    }
                    Err(e) => report.push_str(&format!("FAILED: {}", e)),
                }
            }
        }
        Err(e) => {
            report.push_str(&format!("Screen::all() FAILED: {}", e));
        }
    }

    Ok(report)
}

/// The captured monitor in physical virtual-desktop pixels. The frontend
/// places the overlay on it and converts every coordinate relative to it.
#[derive(serde::Serialize, Clone, Copy, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FullscreenCapture {
    pub image: String,
    pub monitor: MonitorInfo,
    /// Time of the throwaway warm-up capture, for the capture timing log.
    pub warmup_ms: u64,
    /// Time of the whole command (warm-up, attempts, PNG encode).
    pub rust_ms: u64,
}

/// Bounds of one screen in physical virtual-desktop pixels.
#[derive(Clone, Copy, Debug)]
pub struct ScreenBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
}

impl ScreenBounds {
    fn contains(&self, x: i32, y: i32) -> bool {
        let (x, y) = (x as i64, y as i64);
        x >= self.x as i64
            && y >= self.y as i64
            && x < self.x as i64 + self.width as i64
            && y < self.y as i64 + self.height as i64
    }
}

/// Which screen to capture: the one under the cursor, else the primary, else
/// the first one. `None` only when there are no screens at all.
pub fn pick_screen(screens: &[ScreenBounds], cursor: Option<(i32, i32)>) -> Option<usize> {
    cursor
        .and_then(|(x, y)| screens.iter().position(|s| s.contains(x, y)))
        .or_else(|| screens.iter().position(|s| s.is_primary))
        .or_else(|| (!screens.is_empty()).then_some(0))
}

/// Scale factor of the monitor whose origin is `(x, y)`, read from the
/// windowing layer (real per-monitor DPI). display-info's value is a fallback.
fn scale_factor_at(app: &tauri::AppHandle, x: i32, y: i32, fallback: f32) -> f64 {
    app.available_monitors()
        .ok()
        .and_then(|ms| ms.into_iter().find(|m| m.position().x == x && m.position().y == y))
        .map(|m| m.scale_factor())
        .unwrap_or(fallback as f64)
}

/// Capture the monitor under the cursor (primary as fallback) as base64 PNG,
/// together with that monitor's geometry.
#[tauri::command]
pub async fn capture_fullscreen(app: tauri::AppHandle) -> Result<FullscreenCapture, String> {
    let started = std::time::Instant::now();
    simulate_slow_capture();

    // The cursor decides the monitor. Tauri runs per-monitor DPI aware, so the
    // position shares the physical virtual-desktop space of the screen bounds.
    let cursor = app
        .cursor_position()
        .ok()
        .map(|p| (p.x.floor() as i32, p.y.floor() as i32));

    // Pre-flight: warm up WGC API — first call after standby/display-change
    // can fail silently. A throwaway capture prevents stale API state.
    let warmup = std::time::Instant::now();
    if let Ok(screens) = Screen::all() {
        if let Some(s) = screens.first() {
            let _ = s.capture();
        }
    }
    let warmup_ms = warmup.elapsed().as_millis() as u64;

    // Real capture with 3 retries (escalating delays) and screen re-enumeration
    let delays_ms = [0u64, 200, 500];
    let mut last_error = String::from("unknown error");

    for (attempt, &delay) in delays_ms.iter().enumerate() {
        if delay > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay));
        }

        let screens = match Screen::all() {
            Ok(s) => s,
            Err(e) => {
                last_error = format!("Screen::all() failed: {}", e);
                continue;
            }
        };

        let bounds: Vec<ScreenBounds> = screens
            .iter()
            .map(|s| ScreenBounds {
                x: s.display_info.x,
                y: s.display_info.y,
                width: s.display_info.width,
                height: s.display_info.height,
                is_primary: s.display_info.is_primary,
            })
            .collect();

        let screen = match pick_screen(&bounds, cursor) {
            Some(i) => &screens[i],
            None => {
                last_error = "No screen found".to_string();
                continue;
            }
        };

        match screen.capture() {
            Ok(image) => {
                let mut png_bytes: Vec<u8> = Vec::new();
                image
                    .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
                    .map_err(|e| format!("PNG encode failed: {}", e))?;
                let info = screen.display_info;
                return Ok(FullscreenCapture {
                    image: base64::engine::general_purpose::STANDARD.encode(&png_bytes),
                    monitor: MonitorInfo {
                        x: info.x,
                        y: info.y,
                        width: info.width,
                        height: info.height,
                        scale_factor: scale_factor_at(&app, info.x, info.y, info.scale_factor),
                    },
                    warmup_ms,
                    rust_ms: started.elapsed().as_millis() as u64,
                });
            }
            Err(e) => {
                last_error = format!("screen.capture() failed: {}", e);
            }
        }
    }

    Err(format!("Screen capture failed after {} attempts: {}", delays_ms.len(), last_error))
}

/// `SHOTSENSE_SIMULATE=capture-slow` in debug builds: the next capture hangs
/// 10 s, past the overlay's 8 s limit, and its late result must be dropped.
fn simulate_slow_capture() {
    #[cfg(debug_assertions)]
    if crate::simulate::take(crate::simulate::Simulation::CaptureSlow) {
        std::thread::sleep(Duration::from_secs(10));
    }
}

/// A region of one monitor, in pixels of that monitor's screenshot (the image
/// the overlay froze, so on Windows physical desktop pixels relative to the
/// monitor's origin). The monitor is identified by its origin.
#[derive(serde::Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AreaRegion {
    pub monitor_x: i32,
    pub monitor_y: i32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// The part of `region` inside a `image_w` x `image_h` screenshot as
/// (x, y, width, height), or None when nothing of it is left.
pub fn clamp_area(region: &AreaRegion, image_w: u32, image_h: u32) -> Option<(u32, u32, u32, u32)> {
    if region.x >= image_w || region.y >= image_h {
        return None;
    }
    let width = region.width.min(image_w - region.x);
    let height = region.height.min(image_h - region.y);
    (width > 0 && height > 0).then_some((region.x, region.y, width, height))
}

/// Captures one region without overlay or freeze-frame (the watch uses it).
/// It goes through the same full-monitor capture as the overlay and crops
/// that, so the pixels match what the user selected on every platform. A
/// monitor that is gone is an error, never a silent switch to another one.
pub fn capture_area(region: &AreaRegion) -> Result<RgbaImage, String> {
    let screens = Screen::all().map_err(|e| format!("the screens could not be listed ({e})"))?;
    let screen = screens
        .iter()
        .find(|s| s.display_info.x == region.monitor_x && s.display_info.y == region.monitor_y)
        .ok_or_else(|| "the watched screen is no longer connected".to_string())?;
    let image = screen.capture().map_err(|e| format!("the screen could not be captured ({e})"))?;
    let (x, y, width, height) = clamp_area(region, image.width(), image.height())
        .ok_or_else(|| "the watched region is no longer on the screen".to_string())?;
    Ok(imageops::crop_imm(&image, x, y, width, height).to_image())
}

/// Base64 PNG of an image, the format every screenshot travels in.
pub fn png_base64(image: &RgbaImage) -> Result<String, String> {
    let mut png_bytes: Vec<u8> = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(&png_bytes))
}

#[tauri::command]
pub async fn save_screenshot(screenshot_base64: String, dir_path: String) -> Result<String, String> {
    let dir = if dir_path.is_empty() {
        // Default to Pictures/ShotSense when no path configured
        let home_var = if cfg!(target_os = "windows") { "USERPROFILE" } else { "HOME" };
        let home = std::env::var(home_var).unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join("Pictures").join("ShotSense")
    } else {
        PathBuf::from(&dir_path)
    };

    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create directory: {}", e))?;

    let timestamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
    let filename = format!("shotsense_{}.png", timestamp);
    let filepath = dir.join(&filename);

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&screenshot_base64)
        .map_err(|e| format!("Invalid base64: {}", e))?;

    std::fs::write(&filepath, &bytes)
        .map_err(|e| format!("Failed to save: {}", e))?;

    Ok(filepath.to_string_lossy().to_string())
}

#[tauri::command]
pub async fn copy_to_clipboard(screenshot_base64: String) -> Result<(), String> {
    let png_bytes = base64::engine::general_purpose::STANDARD
        .decode(&screenshot_base64)
        .map_err(|e| format!("Invalid base64: {}", e))?;

    // Decode PNG to RGBA pixels using the image crate (re-exported by screenshots)
    let img = screenshots::image::load_from_memory_with_format(&png_bytes, ImageFormat::Png)
        .map_err(|e| format!("Failed to decode PNG: {}", e))?
        .to_rgba8();

    let (width, height) = img.dimensions();
    let pixels = img.into_raw();

    // arboard requires sync access — run on a blocking thread
    tokio::task::spawn_blocking(move || {
        let mut clipboard = Clipboard::new().map_err(|e| format!("Clipboard error: {}", e))?;
        clipboard
            .set_image(ImageData {
                width: width as usize,
                height: height as usize,
                bytes: std::borrow::Cow::Owned(pixels),
            })
            .map_err(|e| format!("Failed to set clipboard image: {}", e))
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

/// Put plain text on the clipboard — used by local text extraction.
#[tauri::command]
pub async fn copy_text_to_clipboard(text: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let mut clipboard = Clipboard::new().map_err(|e| format!("Clipboard error: {}", e))?;
        clipboard
            .set_text(&text)
            .map_err(|e| format!("Failed to set clipboard text: {}", e))?;
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

/// Clipboard-only mode: save screenshot to temp file and put the file path as text in clipboard.
/// This allows pasting the path into terminals (like Claude Code) where image paste isn't supported.
#[tauri::command]
pub async fn copy_path_to_clipboard(screenshot_base64: String) -> Result<String, String> {
    let png_bytes = base64::engine::general_purpose::STANDARD
        .decode(&screenshot_base64)
        .map_err(|e| format!("Invalid base64: {}", e))?;

    // Save to temp dir with timestamp
    let temp_dir = temp_capture_dir();
    std::fs::create_dir_all(&temp_dir)
        .map_err(|e| format!("Failed to create temp dir: {}", e))?;

    let timestamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
    let filepath = temp_dir.join(format!("capture_{}.png", timestamp));

    std::fs::write(&filepath, &png_bytes)
        .map_err(|e| format!("Failed to write temp file: {}", e))?;

    let path_str = filepath.to_string_lossy().to_string();

    // Put file path as text in clipboard
    tokio::task::spawn_blocking(move || {
        let mut clipboard = Clipboard::new().map_err(|e| format!("Clipboard error: {}", e))?;
        clipboard
            .set_text(&path_str)
            .map_err(|e| format!("Failed to set clipboard text: {}", e))?;
        Ok::<String, String>(path_str)
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("shotsense-test-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    #[test]
    fn cleanup_removes_aged_pngs_and_keeps_everything_else() {
        let dir = scratch_dir("cleanup");
        std::fs::write(dir.join("capture_a.png"), b"x").expect("write a");
        std::fs::write(dir.join("capture_b.png"), b"x").expect("write b");
        std::fs::write(dir.join("notes.txt"), b"x").expect("write txt");

        // Give the files a measurable age, then confirm a wide window spares them.
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(cleanup_temp_captures(&dir, Duration::from_secs(3600)), 0);
        assert!(dir.join("capture_a.png").exists());

        // A zero-length window makes every file old enough — only PNGs may go.
        assert_eq!(cleanup_temp_captures(&dir, Duration::ZERO), 2);
        assert!(!dir.join("capture_a.png").exists());
        assert!(!dir.join("capture_b.png").exists());
        assert!(dir.join("notes.txt").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_tolerates_a_missing_directory() {
        let dir = std::env::temp_dir().join("shotsense-test-absent-dir");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(cleanup_temp_captures(&dir, Duration::ZERO), 0);
    }

    fn screen(x: i32, y: i32, width: u32, height: u32, is_primary: bool) -> ScreenBounds {
        ScreenBounds { x, y, width, height, is_primary }
    }

    #[test]
    fn picks_the_screen_under_the_cursor_including_negative_origins() {
        // Physical pixels: 100 % primary, a 150 % laptop (2880 px wide) to its
        // left and a 125 % screen (2560 px wide) above it.
        let screens = [
            screen(0, 0, 1920, 1080, true),
            screen(-2880, 0, 2880, 1800, false),
            screen(0, -1440, 2560, 1440, false),
        ];
        assert_eq!(pick_screen(&screens, Some((-1, 500))), Some(1));
        assert_eq!(pick_screen(&screens, Some((-2880, 1799))), Some(1));
        assert_eq!(pick_screen(&screens, Some((100, -1))), Some(2));
        assert_eq!(pick_screen(&screens, Some((2559, -1440))), Some(2));
        assert_eq!(pick_screen(&screens, Some((0, 0))), Some(0));
        assert_eq!(pick_screen(&screens, Some((1919, 1079))), Some(0));
    }

    #[test]
    fn right_and_bottom_edges_belong_to_the_neighbour() {
        let screens = [screen(0, 0, 1920, 1080, true), screen(1920, 0, 2560, 1440, false)];
        assert_eq!(pick_screen(&screens, Some((1919, 10))), Some(0));
        assert_eq!(pick_screen(&screens, Some((1920, 10))), Some(1));
    }

    #[test]
    fn falls_back_to_primary_then_first() {
        let screens = [screen(-1920, 0, 1920, 1080, false), screen(0, 0, 1920, 1080, true)];
        assert_eq!(pick_screen(&screens, None), Some(1));
        // Cursor in a gap no screen covers (offset layouts leave those).
        assert_eq!(pick_screen(&screens, Some((5000, 5000))), Some(1));

        let no_primary = [screen(-1920, 0, 1920, 1080, false), screen(0, 0, 1920, 1080, false)];
        assert_eq!(pick_screen(&no_primary, None), Some(0));
        assert_eq!(pick_screen(&[], Some((0, 0))), None);
    }

    fn area(x: u32, y: u32, width: u32, height: u32) -> AreaRegion {
        AreaRegion { monitor_x: -2880, monitor_y: 0, x, y, width, height }
    }

    #[test]
    fn a_region_is_clamped_to_the_screenshot() {
        assert_eq!(clamp_area(&area(10, 20, 300, 200), 1920, 1080), Some((10, 20, 300, 200)));
        // Hanging over the right and bottom edge: only the visible part.
        assert_eq!(clamp_area(&area(1800, 1000, 300, 200), 1920, 1080), Some((1800, 1000, 120, 80)));
        // Nothing left: the screen got smaller than the region's origin.
        assert_eq!(clamp_area(&area(1920, 0, 10, 10), 1920, 1080), None);
        assert_eq!(clamp_area(&area(0, 1080, 10, 10), 1920, 1080), None);
        assert_eq!(clamp_area(&area(5, 5, 0, 10), 1920, 1080), None);
    }

    #[test]
    fn area_region_reads_the_shape_the_frontend_sends() {
        let region: AreaRegion = serde_json::from_value(serde_json::json!({
            "monitorX": -2880, "monitorY": 0, "x": 4, "y": 5, "width": 640, "height": 320
        }))
        .expect("deserialize");
        assert_eq!(region, area(4, 5, 640, 320));
    }

    #[test]
    fn monitor_info_serializes_in_the_shape_the_frontend_reads() {
        let json = serde_json::to_value(MonitorInfo {
            x: -2880,
            y: 0,
            width: 2880,
            height: 1800,
            scale_factor: 1.5,
        })
        .expect("serialize");
        assert_eq!(
            json,
            serde_json::json!({ "x": -2880, "y": 0, "width": 2880, "height": 1800, "scaleFactor": 1.5 })
        );
    }
}
