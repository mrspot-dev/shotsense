//! Watches: X in the capture overlay keeps an eye on one region. Every few
//! minutes the region is captured again in silence (`capture::capture_area`)
//! and compared locally with the last frame. Only a real change sends the
//! pair (before, after) to Claude, through the frontend's normal send path
//! (`watch-changed` event, `src/lib/watch.ts`), so Claude costs nothing while
//! the region stays the same. The answer lands in History and as a notice in
//! the tray ("Watch 1: something changed · Open"). Watches live in memory and
//! end with the app; at most three run at once.
//!
//! Cost guard: a region that changes all the time (chat, video, terminal)
//! pauses its watch after a few requests, and so does a failed request. A
//! paused watch captures nothing and asks Claude nothing until the user picks
//! "Resume" in the tray (or opens the failed request). Areas blurred with E
//! before X stay blurred in every capture, before comparing and sending.

use crate::capture::{self, AreaRegion};
use crate::faults::{self, FaultAction};
use screenshots::image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Runtime};

pub const MAX_WATCHES: usize = 3;
pub const MIN_INTERVAL_MIN: u32 = 1;
pub const MAX_INTERVAL_MIN: u32 = 60;
/// A pixel counts as changed when one colour channel moved by more than this,
/// so anti-aliasing and colour noise stay out.
pub const PIXEL_TOLERANCE: u8 = 40;
/// A real change has at least this many changed pixels, however big the
/// region is: one changed word of 10 pt text (about 500 px) counts, while a
/// blinking cursor (about 40 px), "Inbox (3)" turning into "(4)" (65 px) or a
/// clock going from 12:59 to 13:00 (170 px) stays below it.
pub const MIN_CHANGED_PIXELS: usize = 300;
/// In a tiny region a quarter of its pixels is enough, so it can still report.
pub const TINY_REGION_SHARE: f64 = 0.25;
/// Three checks in a row that each found a change: the region changes all
/// the time, so the watch pauses instead of asking Claude every interval.
pub const MAX_REPORTS_IN_A_ROW: u32 = 3;
/// At most this many requests per watch within `REPORT_WINDOW`; the last one
/// pauses the watch. With three watches Claude gets at most 18 requests an
/// hour, and none more until the user resumes.
pub const MAX_REPORTS_PER_HOUR: usize = 6;
pub const REPORT_WINDOW: Duration = Duration::from_secs(60 * 60);
/// Share of same-coloured pixels that makes a frame blank: a locked screen,
/// a screensaver or a display going dark. Such a frame never counts as a change.
const BLANK_SHARE: f64 = 0.995;
/// The ShotSense window covers the region: look again after this.
pub const BLOCKED_RETRY: Duration = Duration::from_secs(20);
/// The overlay just closed and the start notice shows for 3 s: the baseline
/// is taken after both are gone.
const BASELINE_DELAY: Duration = Duration::from_millis(3500);
/// First check after the baseline when SHOTSENSE_SIMULATE=watch-change is armed.
const SIMULATED_FIRST_CHECK: Duration = Duration::from_secs(5);
/// A request the frontend never settled (window reloaded) frees the watch after this.
pub const IN_FLIGHT_LIMIT: Duration = Duration::from_secs(10 * 60);
const MAX_NOTICES: usize = 3;

pub fn clamp_interval(minutes: u32) -> u32 {
    minutes.clamp(MIN_INTERVAL_MIN, MAX_INTERVAL_MIN)
}

fn differs(a: &[u8], b: &[u8]) -> bool {
    a.iter().zip(b).take(3).any(|(x, y)| x.abs_diff(*y) > PIXEL_TOLERANCE)
}

/// How many pixels differ beyond the tolerance. None when the sizes differ
/// (the screen resolution changed), which cannot be compared.
pub fn changed_pixels(before: &RgbaImage, after: &RgbaImage) -> Option<usize> {
    if before.dimensions() != after.dimensions() {
        return None;
    }
    let pairs = before.as_raw().chunks_exact(4).zip(after.as_raw().chunks_exact(4));
    Some(pairs.filter(|(a, b)| differs(a, b)).count())
}

/// The threshold: a fixed number of changed pixels, so text changes count in
/// big regions too; only a tiny region needs fewer (a quarter of it).
pub fn is_real_change(changed: usize, total: usize) -> bool {
    changed > 0 && changed as f64 >= (MIN_CHANGED_PIXELS as f64).min(total as f64 * TINY_REGION_SHARE)
}

/// An area blurred with E before X: image pixels relative to the region, with
/// the pixelation cell of the overlay's own blur.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlurRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub cell: u32,
}

/// Pixelates `area` of the frame like the overlay's blur: every cell becomes
/// its average colour, so the detail beneath is gone before the frame is
/// compared or sent. Parts outside the frame are ignored.
pub fn pixelate(frame: &mut RgbaImage, area: &BlurRect) {
    let (fw, fh) = frame.dimensions();
    if area.x >= fw || area.y >= fh {
        return;
    }
    let w = area.width.min(fw - area.x);
    let h = area.height.min(fh - area.y);
    if w == 0 || h == 0 {
        return;
    }
    let cell = area.cell.max(1) as f64;
    let cols = ((w as f64 / cell).round() as u32).max(1);
    let rows = ((h as f64 / cell).round() as u32).max(1);
    for row in 0..rows {
        let (y0, y1) = (area.y + row * h / rows, area.y + (row + 1) * h / rows);
        for col in 0..cols {
            let (x0, x1) = (area.x + col * w / cols, area.x + (col + 1) * w / cols);
            let mut sum = [0u64; 4];
            let mut n = 0u64;
            for y in y0..y1 {
                for x in x0..x1 {
                    for (s, v) in sum.iter_mut().zip(frame.get_pixel(x, y).0) {
                        *s += v as u64;
                    }
                    n += 1;
                }
            }
            if n == 0 {
                continue;
            }
            let average = Rgba(sum.map(|s| (s / n) as u8));
            for y in y0..y1 {
                for x in x0..x1 {
                    frame.put_pixel(x, y, average);
                }
            }
        }
    }
}

pub fn apply_blurs(frame: &mut RgbaImage, blurs: &[BlurRect]) {
    for area in blurs {
        pixelate(frame, area);
    }
}

/// Nearly every pixel has the colour of the first one.
pub fn is_blank(frame: &RgbaImage) -> bool {
    let raw = frame.as_raw();
    let Some(first) = raw.get(0..4) else {
        return true;
    };
    let total = raw.len() / 4;
    let same = raw.chunks_exact(4).filter(|p| !differs(p, first)).count();
    same as f64 >= total as f64 * BLANK_SHARE
}

#[derive(Debug, PartialEq)]
pub enum Step {
    /// The first frame: everything later is compared with it.
    Baseline,
    Unchanged,
    /// The request for an earlier change still runs: never a second one.
    Busy,
    /// Not comparable (blank screen, other size). Nothing is sent.
    Skipped,
    /// A real change: send this pair. `after` is already the new baseline,
    /// so the same change is never sent twice.
    Report { before: RgbaImage, after: RgbaImage },
    /// The watch is paused: nothing is compared or sent.
    Paused,
}

/// Why a watch stopped asking Claude until the user resumes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pause {
    /// The cost guard: changes in too many checks in a row or too many
    /// requests within the hour.
    TooOften,
    /// A request failed (overloaded, no key, ...).
    Failed,
}

/// One watch's memory between checks.
#[derive(Debug, Default)]
pub struct WatchState {
    baseline: Option<RgbaImage>,
    in_flight_since: Option<Instant>,
    paused: Option<Pause>,
    /// Checks in a row that reported a change.
    reports_in_a_row: u32,
    /// When the requests within the last `REPORT_WINDOW` went out.
    recent_reports: VecDeque<Instant>,
    /// The last capture failed; the next failure stays quiet.
    capture_failing: bool,
}

impl WatchState {
    pub fn has_baseline(&self) -> bool {
        self.baseline.is_some()
    }

    pub fn paused(&self) -> Option<Pause> {
        self.paused
    }

    /// "Resume": the watch starts over with a fresh baseline and fresh
    /// counters. False when it was not paused.
    pub fn resume(&mut self) -> bool {
        if self.paused.take().is_none() {
            return false;
        }
        self.baseline = None;
        self.reports_in_a_row = 0;
        self.recent_reports.clear();
        true
    }

    /// Counts a request; the one that reaches a limit pauses the watch.
    fn count_report(&mut self, now: Instant) {
        self.reports_in_a_row += 1;
        while self.recent_reports.front().is_some_and(|t| now.duration_since(*t) >= REPORT_WINDOW) {
            self.recent_reports.pop_front();
        }
        self.recent_reports.push_back(now);
        if self.reports_in_a_row >= MAX_REPORTS_IN_A_ROW || self.recent_reports.len() >= MAX_REPORTS_PER_HOUR {
            self.paused = Some(Pause::TooOften);
        }
    }

    /// Takes the next capture. `force` counts it as a change (debug trigger).
    pub fn on_frame(&mut self, frame: RgbaImage, force: bool, now: Instant) -> Step {
        if self.paused.is_some() {
            return Step::Paused;
        }
        if let Some(since) = self.in_flight_since {
            if now.duration_since(since) < IN_FLIGHT_LIMIT {
                return Step::Busy;
            }
            self.in_flight_since = None;
        }
        let Some(baseline) = self.baseline.as_ref() else {
            self.baseline = Some(frame);
            return Step::Baseline;
        };
        if !force {
            if is_blank(&frame) && !is_blank(baseline) {
                return Step::Skipped;
            }
            match changed_pixels(baseline, &frame) {
                None => {
                    // A new resolution: compare with that from now on.
                    self.baseline = Some(frame);
                    return Step::Skipped;
                }
                Some(n) if !is_real_change(n, frame.width() as usize * frame.height() as usize) => {
                    // Kept: a slow change (a progress bar) adds up until it counts.
                    self.reports_in_a_row = 0;
                    return Step::Unchanged;
                }
                Some(_) => {}
            }
        }
        let before = self.baseline.replace(frame.clone()).unwrap_or_else(|| frame.clone());
        self.in_flight_since = Some(now);
        self.count_report(now);
        Step::Report { before, after: frame }
    }

    /// The frontend finished the request. A failure pauses the watch, so it
    /// is reported once and nothing more is sent until the user reacts.
    pub fn on_settled(&mut self, ok: bool) {
        self.in_flight_since = None;
        if !ok {
            self.paused = Some(Pause::Failed);
        }
    }

    /// A capture failed. True for the first failure in a row (report it once).
    pub fn on_capture_failed(&mut self) -> bool {
        !std::mem::replace(&mut self.capture_failing, true)
    }

    /// A capture worked. True when a capture failure was open (resolve it).
    pub fn on_capture_ok(&mut self) -> bool {
        std::mem::replace(&mut self.capture_failing, false)
    }
}

/// Wait before the next check: the interval, or a short retry when the
/// ShotSense window covered the region. Either way checks stay at least one
/// interval apart, so there is at most one request per interval.
pub fn next_delay(interval: Duration, blocked: bool) -> Duration {
    if blocked {
        BLOCKED_RETRY.min(interval)
    } else {
        interval
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: i64,
    pub y: i64,
    pub width: u32,
    pub height: u32,
}

pub fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.width as i64
        && b.x < a.x + a.width as i64
        && a.y < b.y + b.height as i64
        && b.y < a.y + a.height as i64
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchInfo {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub interval_min: u32,
}

impl WatchInfo {
    pub fn menu_label(&self) -> String {
        format!(
            "Stop Watch {} \u{b7} {}\u{d7}{} px \u{b7} every {} min",
            self.id, self.width, self.height, self.interval_min
        )
    }
}

/// A tray line about a finished watch request.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub id: u64,
    pub watch_id: u64,
    /// Request id: the frontend keeps the conversation under it.
    pub token: u64,
    /// History row, when the answer was saved.
    pub capture_id: Option<i64>,
    pub failed: bool,
}

impl Notice {
    pub fn menu_label(&self) -> String {
        if self.failed {
            format!("Watch {}: asking Claude failed \u{b7} Open", self.watch_id)
        } else {
            format!("Watch {}: something changed \u{b7} Open", self.watch_id)
        }
    }
}

/// The tray line of a paused watch.
pub fn paused_label(watch_id: u64, pause: Pause) -> String {
    match pause {
        Pause::TooOften => format!("Watch {watch_id} paused: changes too often \u{b7} Resume"),
        Pause::Failed => format!("Watch {watch_id} paused after an error \u{b7} Resume"),
    }
}

#[derive(Debug)]
struct Entry {
    info: WatchInfo,
    state: WatchState,
}

#[derive(Debug, Default)]
pub struct Registry {
    last_id: u64,
    last_notice: u64,
    watches: Vec<Entry>,
    /// Newest first.
    notices: Vec<Notice>,
}

impl Registry {
    pub fn free_slots(&self) -> usize {
        MAX_WATCHES.saturating_sub(self.watches.len())
    }

    pub fn add(&mut self, region: AreaRegion, interval_min: u32) -> Result<WatchInfo, String> {
        if self.free_slots() == 0 {
            return Err(full_message());
        }
        self.last_id += 1;
        let info = WatchInfo {
            id: self.last_id,
            width: region.width,
            height: region.height,
            interval_min: clamp_interval(interval_min),
        };
        self.watches.push(Entry { info: info.clone(), state: WatchState::default() });
        Ok(info)
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.watches.len();
        self.watches.retain(|e| e.info.id != id);
        self.watches.len() != before
    }

    /// Stops every watch and returns their ids.
    pub fn clear(&mut self) -> Vec<u64> {
        self.watches.drain(..).map(|e| e.info.id).collect()
    }

    pub fn state_mut(&mut self, id: u64) -> Option<&mut WatchState> {
        self.watches.iter_mut().find(|e| e.info.id == id).map(|e| &mut e.state)
    }

    pub fn watches(&self) -> Vec<WatchInfo> {
        self.watches.iter().map(|e| e.info.clone()).collect()
    }

    /// Paused watches and why, for the tray's "Resume" lines.
    pub fn paused(&self) -> Vec<(u64, Pause)> {
        self.watches.iter().filter_map(|e| e.state.paused().map(|p| (e.info.id, p))).collect()
    }

    /// True when the watch was paused and runs again.
    pub fn resume(&mut self, id: u64) -> bool {
        self.state_mut(id).is_some_and(|s| s.resume())
    }

    /// Adds a notice. One line per watch (the newest replaces its older one),
    /// at most three in all, so the tray never fills up.
    pub fn notify(&mut self, watch_id: u64, token: u64, capture_id: Option<i64>, failed: bool) -> u64 {
        self.notices.retain(|n| n.watch_id != watch_id);
        self.last_notice += 1;
        self.notices.insert(0, Notice { id: self.last_notice, watch_id, token, capture_id, failed });
        self.notices.truncate(MAX_NOTICES);
        self.last_notice
    }

    /// "Open" in the tray: the notice is done once it is opened. Opening a
    /// failed request (its checkpoint card with Retry) also resumes its watch.
    pub fn take_notice(&mut self, id: u64) -> Option<Notice> {
        let i = self.notices.iter().position(|n| n.id == id)?;
        let notice = self.notices.remove(i);
        if notice.failed {
            self.resume(notice.watch_id);
        }
        Some(notice)
    }

    pub fn notices(&self) -> &[Notice] {
        &self.notices
    }
}

pub fn full_message() -> String {
    format!("Already watching {MAX_WATCHES} regions. Stop one in the tray first.")
}

/// Title of the tray submenu, or None while nothing is watched.
pub fn submenu_title(watches: &[WatchInfo]) -> Option<String> {
    (!watches.is_empty()).then(|| format!("Watching ({})", watches.len()))
}

/// Extra tooltip line, or None while there is nothing to say.
pub fn tooltip_line(watching: usize, paused: usize, notices: &[Notice]) -> Option<String> {
    if notices.iter().any(|n| !n.failed) {
        Some("Watch: something changed".to_string())
    } else if !notices.is_empty() {
        Some("Watch: asking Claude failed".to_string())
    } else if paused == 1 {
        Some("1 watch paused".to_string())
    } else if paused > 1 {
        Some(format!("{paused} watches paused"))
    } else if watching == 1 {
        Some("Watching 1 region".to_string())
    } else if watching > 1 {
        Some(format!("Watching {watching} regions"))
    } else {
        None
    }
}

#[derive(Default)]
pub struct Watches {
    registry: Mutex<Registry>,
    tasks: Mutex<HashMap<u64, tauri::async_runtime::JoinHandle<()>>>,
}

impl Watches {
    fn lock(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tasks(&self) -> std::sync::MutexGuard<'_, HashMap<u64, tauri::async_runtime::JoinHandle<()>>> {
        self.tasks.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What the tray shows: running watches, open notices and paused watches.
    pub fn snapshot(&self) -> (Vec<WatchInfo>, Vec<Notice>, Vec<(u64, Pause)>) {
        let registry = self.lock();
        (registry.watches(), registry.notices().to_vec(), registry.paused())
    }
}

fn refresh_tray<R: Runtime>(app: &AppHandle<R>) {
    if let Err(e) = crate::tray::refresh(app) {
        eprintln!("Could not update the tray with the watches: {e}");
    }
}

fn capture_fault_kind(id: u64) -> String {
    format!("watch-{id}")
}

#[cfg(debug_assertions)]
fn simulated_change(take: bool) -> bool {
    use crate::simulate::{is_armed, take as take_sim, Simulation};
    if take {
        take_sim(Simulation::WatchChange)
    } else {
        is_armed(Simulation::WatchChange)
    }
}

#[cfg(not(debug_assertions))]
fn simulated_change(_take: bool) -> bool {
    false
}

/// True while a visible ShotSense window (overlay, answer, notice) covers the
/// region: it would be in the capture and count as a change.
fn covered_by_own_window<R: Runtime>(app: &AppHandle<R>, region: &AreaRegion) -> bool {
    let Some(win) = app.get_webview_window("main") else {
        return false;
    };
    if !win.is_visible().unwrap_or(false) {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) else {
            return true;
        };
        let window = Rect { x: pos.x as i64, y: pos.y as i64, width: size.width, height: size.height };
        let watched = Rect {
            x: region.monitor_x as i64 + region.x as i64,
            y: region.monitor_y as i64 + region.y as i64,
            width: region.width,
            height: region.height,
        };
        overlaps(window, watched)
    }
    // macOS: window positions and screenshot pixels use different units
    // there, so any visible ShotSense window postpones the check.
    #[cfg(not(target_os = "windows"))]
    {
        let _ = region;
        true
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ChangedPayload {
    watch_id: u64,
    before: String,
    after: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct StartedPayload {
    id: u64,
    interval_minutes: u32,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenPayload {
    token: u64,
    capture_id: Option<i64>,
}

enum Checked {
    Gone,
    Covered,
    Paused,
    Done { baseline: bool },
}

/// One check: capture, blur, compare, and hand a real change to the frontend.
async fn check<R: Runtime>(app: &AppHandle<R>, id: u64, region: AreaRegion, blurs: &[BlurRect]) -> Checked {
    // A paused watch does not even capture.
    match app.state::<Watches>().lock().state_mut(id).map(|s| s.paused().is_some()) {
        None => return Checked::Gone,
        Some(true) => return Checked::Paused,
        Some(false) => {}
    }
    if covered_by_own_window(app, &region) {
        return Checked::Covered;
    }
    let blurs = blurs.to_vec();
    let frame = tauri::async_runtime::spawn_blocking(move || {
        capture::capture_area(&region).map(|mut frame| {
            apply_blurs(&mut frame, &blurs);
            frame
        })
    })
    .await
    .unwrap_or_else(|e| Err(format!("the capture stopped ({e})")));
    // The window may have appeared while the capture ran.
    if frame.is_ok() && covered_by_own_window(app, &region) {
        return Checked::Covered;
    }

    let watches = app.state::<Watches>();
    let (step, fault, now_paused) = {
        let mut registry = watches.lock();
        let Some(state) = registry.state_mut(id) else {
            return Checked::Gone;
        };
        let (step, fault) = match frame {
            Ok(frame) => {
                let resolved = state.on_capture_ok();
                let force = state.has_baseline() && simulated_change(true);
                (Some(state.on_frame(frame, force, Instant::now())), resolved.then_some(None))
            }
            Err(e) => (None, state.on_capture_failed().then_some(Some(e))),
        };
        (step, fault, state.paused().is_some())
    };
    // The cost guard paused the watch with this report: show it in the tray.
    if now_paused && matches!(step, Some(Step::Report { .. })) {
        refresh_tray(app);
    }
    match fault {
        Some(None) => faults::resolve(app, &capture_fault_kind(id)),
        Some(Some(e)) => faults::report(
            app,
            &capture_fault_kind(id),
            &format!("Watch {id} could not capture its region: {e}. It keeps trying."),
            FaultAction::CaptureAgain,
        ),
        None => {}
    }

    match step {
        Some(Step::Baseline) => Checked::Done { baseline: true },
        Some(Step::Report { before, after }) => {
            let encoded = tauri::async_runtime::spawn_blocking(move || {
                Ok::<_, String>((capture::png_base64(&before)?, capture::png_base64(&after)?))
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            match encoded {
                Ok((before, after)) => {
                    let _ = app.emit("watch-changed", ChangedPayload { watch_id: id, before, after });
                }
                Err(e) => {
                    eprintln!("Watch {id}: could not encode the change: {e}");
                    if let Some(state) = watches.lock().state_mut(id) {
                        state.on_settled(false);
                    }
                    refresh_tray(app);
                }
            }
            Checked::Done { baseline: false }
        }
        _ => Checked::Done { baseline: false },
    }
}

async fn run<R: Runtime>(app: AppHandle<R>, id: u64, region: AreaRegion, blurs: Vec<BlurRect>, interval: Duration) {
    let mut delay = BASELINE_DELAY;
    loop {
        tokio::time::sleep(delay).await;
        delay = match check(&app, id, region, &blurs).await {
            Checked::Gone => return,
            Checked::Covered => next_delay(interval, true),
            Checked::Paused => next_delay(interval, false),
            Checked::Done { baseline: true } if simulated_change(false) => SIMULATED_FIRST_CHECK,
            Checked::Done { .. } => next_delay(interval, false),
        };
    }
}

/// Free watch slots, so the overlay can say "full" before it closes.
#[tauri::command]
pub fn watch_slots(watches: tauri::State<'_, Watches>) -> usize {
    watches.lock().free_slots()
}

/// X in the overlay: watch `region` every `interval_minutes` (clamped to 1-60).
/// `blurs` are the areas blurred with E; they stay blurred in every capture.
#[tauri::command]
pub fn start_watch(
    app: AppHandle,
    region: AreaRegion,
    interval_minutes: u32,
    blurs: Vec<BlurRect>,
) -> Result<u64, String> {
    let watches = app.state::<Watches>();
    let info = watches.lock().add(region, interval_minutes)?;
    let interval = Duration::from_secs(info.interval_min as u64 * 60);
    let handle = tauri::async_runtime::spawn(run(app.clone(), info.id, region, blurs, interval));
    watches.tasks().insert(info.id, handle);
    refresh_tray(&app);
    let _ = app.emit(
        "watch-started",
        StartedPayload { id: info.id, interval_minutes: info.interval_min },
    );
    Ok(info.id)
}

/// What the frontend's request for a change ended with.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchOutcome {
    pub ok: bool,
    pub token: u64,
    pub capture_id: Option<i64>,
}

/// The frontend finished the request for `watch_id`: free the watch for the
/// next change and put the notice in the tray. A failure pauses the watch, so
/// every notice is worth announcing; true when one was added.
#[tauri::command]
pub fn watch_settled(app: AppHandle, watch_id: u64, outcome: WatchOutcome) -> bool {
    let watches = app.state::<Watches>();
    {
        let mut registry = watches.lock();
        // A watch stopped meanwhile still gets its answer's notice.
        if let Some(state) = registry.state_mut(watch_id) {
            state.on_settled(outcome.ok);
        }
        registry.notify(watch_id, outcome.token, outcome.capture_id, !outcome.ok);
    }
    refresh_tray(&app);
    true
}

/// "Resume" on a paused watch in the tray.
pub fn resume<R: Runtime>(app: &AppHandle<R>, id: u64) {
    if app.state::<Watches>().lock().resume(id) {
        refresh_tray(app);
    }
}

pub fn stop<R: Runtime>(app: &AppHandle<R>, id: u64) {
    let watches = app.state::<Watches>();
    watches.lock().remove(id);
    if let Some(task) = watches.tasks().remove(&id) {
        task.abort();
    }
    faults::resolve(app, &capture_fault_kind(id));
    refresh_tray(app);
}

pub fn stop_all<R: Runtime>(app: &AppHandle<R>) {
    let watches = app.state::<Watches>();
    let ids = watches.lock().clear();
    for id in ids {
        if let Some(task) = watches.tasks().remove(&id) {
            task.abort();
        }
        faults::resolve(app, &capture_fault_kind(id));
    }
    refresh_tray(app);
}

/// "Open" on a tray notice: the frontend shows that conversation.
pub fn open_notice<R: Runtime>(app: &AppHandle<R>, notice_id: u64) {
    let notice = app.state::<Watches>().lock().take_notice(notice_id);
    if let Some(n) = notice {
        refresh_tray(app);
        let _ = app.emit("watch-open", OpenPayload { token: n.token, capture_id: n.capture_id });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use screenshots::image::Rgba;

    fn frame(w: u32, h: u32, colour: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba(colour))
    }

    /// A light window with some dark "text" so it is not blank.
    fn screen(w: u32, h: u32) -> RgbaImage {
        let mut img = frame(w, h, [240, 240, 240, 255]);
        for y in 10..20 {
            for x in 10..(w - 10) {
                img.put_pixel(x, y, Rgba([20, 20, 20, 255]));
            }
        }
        img
    }

    fn paint(img: &mut RgbaImage, x0: u32, y0: u32, w: u32, h: u32, colour: [u8; 4]) {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                img.put_pixel(x, y, Rgba(colour));
            }
        }
    }

    fn region(width: u32, height: u32) -> AreaRegion {
        AreaRegion { monitor_x: 0, monitor_y: 0, x: 0, y: 0, width, height }
    }

    #[test]
    fn noise_cursor_and_a_clock_digit_are_not_a_change() {
        let before = screen(400, 300);
        // Colour noise below the tolerance on every pixel.
        let mut noisy = before.clone();
        for p in noisy.pixels_mut() {
            p.0[0] = p.0[0].saturating_sub(30);
        }
        assert_eq!(changed_pixels(&before, &noisy), Some(0));
        // A blinking text cursor: 2 x 20 px.
        let mut cursor = before.clone();
        paint(&mut cursor, 100, 100, 2, 20, [0, 0, 0, 255]);
        let n = changed_pixels(&before, &cursor).unwrap();
        assert!(!is_real_change(n, 400 * 300), "cursor counted as change ({n} px)");
        // A clock digit ticking over: about 9 x 14 px.
        let mut clock = before.clone();
        paint(&mut clock, 300, 250, 9, 14, [0, 0, 0, 255]);
        let n = changed_pixels(&before, &clock).unwrap();
        assert!(!is_real_change(n, 400 * 300));
    }

    #[test]
    fn a_status_badge_turning_green_is_a_change() {
        let before = screen(400, 300);
        let mut after = before.clone();
        paint(&mut after, 40, 60, 120, 40, [46, 204, 113, 255]);
        let n = changed_pixels(&before, &after).unwrap();
        assert_eq!(n, 120 * 40);
        assert!(is_real_change(n, 400 * 300));
    }

    #[test]
    fn the_threshold_matches_measured_text_changes() {
        // Segoe UI 10 pt with ClearType, changed pixels as measured.
        assert!(!is_real_change(36, 400 * 120), "cursor");
        assert!(!is_real_change(170, 160 * 40), "clock 12:59 -> 13:00");
        assert!(!is_real_change(65, 300 * 60), "Inbox (3) -> (4)");
        assert!(is_real_change(496, 400 * 120), "status line, small region");
        assert!(is_real_change(496, 1000 * 600), "status line, big region");
        assert!(is_real_change(1464, 1000 * 600), "new error line, big region");
    }

    #[test]
    fn the_threshold_is_a_pixel_count_and_tiny_regions_need_a_quarter() {
        assert!(!is_real_change(150, 5_000));
        assert!(is_real_change(MIN_CHANGED_PIXELS, 5_000));
        assert!(is_real_change(MIN_CHANGED_PIXELS, 10_000_000));
        // 20 x 20 px: a quarter (100 px) is enough.
        assert!(!is_real_change(99, 400));
        assert!(is_real_change(100, 400));
        assert!(!is_real_change(0, 0));
    }

    fn badge(state: &mut WatchState, on: bool, now: Instant) -> Step {
        let mut img = screen(400, 300);
        if on {
            paint(&mut img, 40, 60, 120, 40, [46, 204, 113, 255]);
        }
        state.on_frame(img, false, now)
    }

    #[test]
    fn three_changes_in_a_row_pause_the_watch() {
        let t = Instant::now();
        let min = |n: u64| t + Duration::from_secs(60 * n);
        let mut state = WatchState::default();
        assert_eq!(badge(&mut state, false, t), Step::Baseline);
        // A region that changes on every check (chat, video, terminal).
        for (i, on) in [true, false, true].into_iter().enumerate() {
            assert!(matches!(badge(&mut state, on, min(i as u64 + 1)), Step::Report { .. }));
            assert_eq!(state.paused(), (i == 2).then_some(Pause::TooOften));
            state.on_settled(true);
        }
        // Paused: nothing is compared or sent, however much changes.
        assert_eq!(badge(&mut state, false, min(4)), Step::Paused);
        assert_eq!(badge(&mut state, true, min(5)), Step::Paused);
        // Resume starts over with a fresh baseline.
        assert!(state.resume());
        assert!(!state.resume());
        assert_eq!(badge(&mut state, true, min(6)), Step::Baseline);
        assert_eq!(badge(&mut state, true, min(7)), Step::Unchanged);
    }

    #[test]
    fn an_unchanged_check_breaks_the_row_but_the_hour_still_counts() {
        let t = Instant::now();
        let min = |n: u64| t + Duration::from_secs(60 * n);
        let mut state = WatchState::default();
        badge(&mut state, false, t);
        // Change, change, quiet, ... : never three in a row.
        let mut on = false;
        let mut reports = 0;
        for i in 1..=30u64 {
            if i % 3 == 0 {
                assert_eq!(badge(&mut state, on, min(i)), Step::Unchanged);
                continue;
            }
            on = !on;
            assert!(matches!(badge(&mut state, on, min(i)), Step::Report { .. }));
            state.on_settled(true);
            reports += 1;
            if state.paused().is_some() {
                break;
            }
        }
        assert_eq!(reports, MAX_REPORTS_PER_HOUR);
        assert_eq!(state.paused(), Some(Pause::TooOften));
    }

    #[test]
    fn requests_older_than_an_hour_no_longer_count() {
        let t = Instant::now();
        let mut state = WatchState::default();
        badge(&mut state, false, t);
        let mut on = false;
        // One change every 15 minutes, a quiet check between: four an hour.
        for i in 1..=40u64 {
            let now = t + Duration::from_secs(450 * i);
            if i % 2 == 0 {
                assert_eq!(badge(&mut state, on, now), Step::Unchanged);
            } else {
                on = !on;
                assert!(matches!(badge(&mut state, on, now), Step::Report { .. }));
                state.on_settled(true);
            }
            assert_eq!(state.paused(), None, "check {i}");
        }
    }

    #[test]
    fn a_failed_request_pauses_the_watch_until_resumed() {
        let t = Instant::now();
        let mut state = WatchState::default();
        badge(&mut state, false, t);
        assert!(matches!(badge(&mut state, true, t), Step::Report { .. }));
        state.on_settled(false);
        assert_eq!(state.paused(), Some(Pause::Failed));
        // No further request in the meantime.
        assert_eq!(badge(&mut state, false, t + Duration::from_secs(60)), Step::Paused);
        assert!(matches!(state.on_frame(screen(400, 300), true, t), Step::Paused));
        assert!(state.resume());
        assert_eq!(badge(&mut state, false, t + Duration::from_secs(120)), Step::Baseline);
    }

    #[test]
    fn opening_a_failed_request_resumes_its_watch() {
        let t = Instant::now();
        let mut reg = Registry::default();
        let w = reg.add(region(400, 300), 1).unwrap();
        let state = reg.state_mut(w.id).unwrap();
        badge(state, false, t);
        badge(state, true, t);
        state.on_settled(false);
        let n = reg.notify(w.id, 7, None, true);
        assert_eq!(reg.paused(), vec![(w.id, Pause::Failed)]);
        assert_eq!(paused_label(w.id, Pause::Failed), "Watch 1 paused after an error \u{b7} Resume");
        reg.take_notice(n).unwrap();
        assert!(reg.paused().is_empty());
        assert!(!reg.resume(w.id));
    }

    #[test]
    fn paused_labels_and_resume_in_the_registry() {
        let mut reg = Registry::default();
        let w = reg.add(region(400, 300), 1).unwrap();
        reg.state_mut(w.id).unwrap().paused = Some(Pause::TooOften);
        assert_eq!(
            paused_label(w.id, Pause::TooOften),
            "Watch 1 paused: changes too often \u{b7} Resume"
        );
        // Opening an answer does not lift the cost guard.
        let n = reg.notify(w.id, 3, Some(1), false);
        reg.take_notice(n);
        assert_eq!(reg.paused(), vec![(w.id, Pause::TooOften)]);
        assert!(reg.resume(w.id));
        assert!(reg.paused().is_empty());
        assert!(!reg.resume(99));
    }

    #[test]
    fn blurred_areas_stay_blurred_in_every_capture() {
        let blur = BlurRect { x: 100, y: 100, width: 120, height: 48, cell: 12 };
        // Something private changes inside the blurred area only.
        let mut before = screen(400, 300);
        let mut after = screen(400, 300);
        for i in 0..10 {
            paint(&mut before, 104 + i * 11, 110, 3, 14, [0, 0, 0, 255]);
            paint(&mut after, 106 + i * 11, 110, 3, 14, [0, 0, 0, 255]);
        }
        assert!(is_real_change(changed_pixels(&before, &after).unwrap(), 400 * 300));
        let raw = after.clone();
        apply_blurs(&mut before, &[blur]);
        apply_blurs(&mut after, &[blur]);
        // The detail is gone: every 12 x 12 cell has one colour ...
        for (x, y) in [(100, 100), (112, 108), (208, 136)] {
            let cell_x = x - (x - 100) % 12;
            let cell_y = y - (y - 100) % 12;
            assert_eq!(after.get_pixel(x, y), after.get_pixel(cell_x, cell_y));
        }
        assert_ne!(after, raw);
        // ... the rest of the region is untouched ...
        assert_eq!(after.get_pixel(50, 15), raw.get_pixel(50, 15));
        assert_eq!(after.get_pixel(99, 99), raw.get_pixel(99, 99));
        assert_eq!(after.get_pixel(220, 148), raw.get_pixel(220, 148));
        // ... and the moved letters underneath no longer count as a change.
        assert!(!is_real_change(changed_pixels(&before, &after).unwrap(), 400 * 300));
    }

    #[test]
    fn a_blur_reaching_past_the_frame_is_clipped() {
        let mut img = screen(400, 300);
        pixelate(&mut img, &BlurRect { x: 380, y: 290, width: 100, height: 100, cell: 12 });
        pixelate(&mut img, &BlurRect { x: 500, y: 0, width: 10, height: 10, cell: 12 });
        pixelate(&mut img, &BlurRect { x: 0, y: 0, width: 0, height: 10, cell: 0 });
        assert_eq!(img.dimensions(), (400, 300));
    }

    #[test]
    fn other_sizes_cannot_be_compared() {
        assert_eq!(changed_pixels(&screen(400, 300), &screen(401, 300)), None);
    }

    #[test]
    fn blank_frames_are_recognised() {
        assert!(is_blank(&frame(200, 100, [0, 0, 0, 255])));
        assert!(!is_blank(&screen(200, 100)));
        assert!(is_blank(&frame(0, 0, [0, 0, 0, 255])));
    }

    #[test]
    fn first_frame_is_the_baseline_then_only_real_changes_report() {
        let now = Instant::now();
        let mut state = WatchState::default();
        assert!(!state.has_baseline());
        assert_eq!(state.on_frame(screen(400, 300), false, now), Step::Baseline);
        assert!(state.has_baseline());
        assert_eq!(state.on_frame(screen(400, 300), false, now), Step::Unchanged);

        let mut after = screen(400, 300);
        paint(&mut after, 40, 60, 120, 40, [46, 204, 113, 255]);
        match state.on_frame(after.clone(), false, now) {
            Step::Report { before, after: a } => {
                assert_eq!(before, screen(400, 300));
                assert_eq!(a, after);
            }
            other => panic!("expected a report, got {other:?}"),
        }
    }

    #[test]
    fn the_new_frame_becomes_the_baseline_so_a_change_is_sent_once() {
        let now = Instant::now();
        let mut state = WatchState::default();
        state.on_frame(screen(400, 300), false, now);
        let mut after = screen(400, 300);
        paint(&mut after, 40, 60, 120, 40, [46, 204, 113, 255]);
        assert!(matches!(state.on_frame(after.clone(), false, now), Step::Report { .. }));
        // While the request runs nothing else goes out.
        assert_eq!(state.on_frame(screen(400, 300), false, now), Step::Busy);
        state.on_settled(true);
        // The changed screen is now the baseline: seeing it again is no change.
        assert_eq!(state.on_frame(after, false, now), Step::Unchanged);
    }

    #[test]
    fn a_request_the_frontend_never_settles_frees_the_watch_later() {
        let start = Instant::now();
        let mut state = WatchState::default();
        state.on_frame(screen(400, 300), false, start);
        assert!(matches!(state.on_frame(screen(400, 300), true, start), Step::Report { .. }));
        assert_eq!(state.on_frame(screen(400, 300), true, start + Duration::from_secs(60)), Step::Busy);
        let later = start + IN_FLIGHT_LIMIT + Duration::from_secs(1);
        assert!(matches!(state.on_frame(screen(400, 300), true, later), Step::Report { .. }));
    }

    #[test]
    fn force_counts_an_unchanged_frame_as_a_change() {
        let now = Instant::now();
        let mut state = WatchState::default();
        state.on_frame(screen(400, 300), false, now);
        assert!(matches!(state.on_frame(screen(400, 300), true, now), Step::Report { .. }));
    }

    #[test]
    fn a_locked_screen_or_new_resolution_sends_nothing() {
        let now = Instant::now();
        let mut state = WatchState::default();
        state.on_frame(screen(400, 300), false, now);
        // Locked: black frame. Skipped, baseline kept.
        assert_eq!(state.on_frame(frame(400, 300, [0, 0, 0, 255]), false, now), Step::Skipped);
        assert_eq!(state.on_frame(screen(400, 300), false, now), Step::Unchanged);
        // Resolution changed: the new size becomes the baseline.
        assert_eq!(state.on_frame(screen(500, 300), false, now), Step::Skipped);
        assert_eq!(state.on_frame(screen(500, 300), false, now), Step::Unchanged);
    }

    #[test]
    fn capture_failures_report_once_per_streak() {
        let mut state = WatchState::default();
        assert!(state.on_capture_failed());
        assert!(!state.on_capture_failed());
        assert!(state.on_capture_ok(), "recovery resolves the open fault");
        assert!(!state.on_capture_ok());
    }

    #[test]
    fn checks_stay_an_interval_apart() {
        let two = Duration::from_secs(120);
        assert_eq!(next_delay(two, false), two);
        assert_eq!(next_delay(two, true), BLOCKED_RETRY);
        // A retry never comes sooner than a short interval would.
        assert_eq!(next_delay(Duration::from_secs(10), true), Duration::from_secs(10));
    }

    #[test]
    fn interval_is_clamped_to_sensible_limits() {
        assert_eq!(clamp_interval(0), 1);
        assert_eq!(clamp_interval(2), 2);
        assert_eq!(clamp_interval(500), 60);
    }

    #[test]
    fn overlap_of_window_and_region() {
        let region = Rect { x: 100, y: 100, width: 200, height: 100 };
        assert!(overlaps(Rect { x: 250, y: 150, width: 400, height: 300 }, region));
        assert!(!overlaps(Rect { x: 300, y: 100, width: 50, height: 50 }, region), "touching edge");
        assert!(!overlaps(Rect { x: -32000, y: -32000, width: 160, height: 28 }, region), "minimised");
        assert!(overlaps(Rect { x: -1920, y: 0, width: 5000, height: 2000 }, region));
    }

    #[test]
    fn at_most_three_watches_and_stop_frees_a_slot() {
        let mut reg = Registry::default();
        assert_eq!(reg.free_slots(), 3);
        let a = reg.add(region(640, 320), 2).unwrap();
        let b = reg.add(region(100, 100), 0).unwrap();
        reg.add(region(50, 50), 90).unwrap();
        assert_eq!(reg.free_slots(), 0);
        assert_eq!(reg.add(region(10, 10), 2).unwrap_err(), full_message());
        assert_eq!(b.interval_min, 1);
        assert_eq!(reg.watches()[2].interval_min, 60);
        assert_eq!(a.menu_label(), "Stop Watch 1 \u{b7} 640\u{d7}320 px \u{b7} every 2 min");
        assert_eq!(submenu_title(&reg.watches()).as_deref(), Some("Watching (3)"));

        assert!(reg.remove(b.id));
        assert!(!reg.remove(b.id));
        assert!(reg.state_mut(b.id).is_none());
        assert_eq!(reg.free_slots(), 1);
        // Ids keep counting, so a stale tray click never stops a new watch.
        assert_eq!(reg.add(region(10, 10), 2).unwrap().id, 4);
        assert_eq!(reg.clear(), vec![1, 3, 4]);
        assert_eq!(submenu_title(&reg.watches()), None);
    }

    #[test]
    fn notices_keep_one_line_per_watch_and_three_at_most() {
        let mut reg = Registry::default();
        let first = reg.notify(1, 10, None, true);
        let second = reg.notify(1, 11, Some(7), false);
        assert_eq!(reg.notices().len(), 1);
        assert_eq!(reg.notices()[0].id, second);
        assert!(reg.take_notice(first).is_none());
        assert_eq!(reg.notices()[0].menu_label(), "Watch 1: something changed \u{b7} Open");
        reg.notify(2, 12, None, true);
        reg.notify(3, 13, None, false);
        reg.notify(4, 14, None, false);
        assert_eq!(reg.notices().iter().map(|n| n.watch_id).collect::<Vec<_>>(), vec![4, 3, 2]);
        assert_eq!(reg.notices()[2].menu_label(), "Watch 2: asking Claude failed \u{b7} Open");
        let taken = reg.take_notice(reg.notices()[1].id).unwrap();
        assert_eq!((taken.watch_id, taken.token), (3, 13));
        assert_eq!(reg.notices().len(), 2);
    }

    #[test]
    fn tooltip_says_what_matters_most() {
        assert_eq!(tooltip_line(0, 0, &[]), None);
        assert_eq!(tooltip_line(1, 0, &[]).as_deref(), Some("Watching 1 region"));
        assert_eq!(tooltip_line(3, 0, &[]).as_deref(), Some("Watching 3 regions"));
        assert_eq!(tooltip_line(3, 1, &[]).as_deref(), Some("1 watch paused"));
        assert_eq!(tooltip_line(3, 2, &[]).as_deref(), Some("2 watches paused"));
        let failed = Notice { id: 1, watch_id: 1, token: 1, capture_id: None, failed: true };
        assert_eq!(tooltip_line(2, 1, &[failed.clone()]).as_deref(), Some("Watch: asking Claude failed"));
        let changed = Notice { failed: false, ..failed.clone() };
        assert_eq!(tooltip_line(0, 0, &[failed, changed]).as_deref(), Some("Watch: something changed"));
    }

    #[test]
    fn outcome_reads_the_shape_the_frontend_sends() {
        let o: WatchOutcome =
            serde_json::from_value(serde_json::json!({ "ok": true, "token": 5, "captureId": 9 })).unwrap();
        assert!(o.ok);
        assert_eq!((o.token, o.capture_id), (5, Some(9)));
        let o: WatchOutcome =
            serde_json::from_value(serde_json::json!({ "ok": false, "token": 6, "captureId": null })).unwrap();
        assert_eq!(o.capture_id, None);
    }
}
