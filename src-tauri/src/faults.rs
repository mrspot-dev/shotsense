//! Central fault channel for problems that used to reach only the console.
//! Faults live in memory until the app restarts. They show in the tray (the
//! tooltip counts them, a "Problems (n)" submenu lists them with one action
//! each) and reach the frontend as `faults-changed`. Without a fault none of
//! this is visible.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, Runtime};

/// The one thing a fault offers to do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FaultAction {
    OpenSettings,
    OpenHistory,
    CaptureAgain,
}

impl FaultAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenSettings => "Open Settings",
            Self::OpenHistory => "Open History",
            Self::CaptureAgain => "Capture again",
        }
    }

    /// The app event that performs the action (the same ones the tray uses).
    pub fn event(self) -> &'static str {
        match self {
            Self::OpenSettings => "open-settings",
            Self::OpenHistory => "open-history",
            Self::CaptureAgain => "trigger-capture",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fault {
    pub id: u64,
    /// What failed, e.g. "hotkey" or "history-save". A newer fault of the
    /// same kind replaces the older one.
    pub kind: String,
    /// One plain sentence.
    pub title: String,
    pub action: FaultAction,
}

/// Tray menu line of a fault: the sentence, then its action.
pub fn menu_label(fault: &Fault) -> String {
    format!("{} {}\u{2026}", fault.title, fault.action.label())
}

#[derive(Debug, Default)]
pub struct FaultList {
    next_id: u64,
    faults: Vec<Fault>,
}

impl FaultList {
    /// Adds a fault and returns its id. A repeating failure stays one line:
    /// an open fault of the same kind is replaced.
    pub fn report(&mut self, kind: &str, title: &str, action: FaultAction) -> u64 {
        self.faults.retain(|f| f.kind != kind);
        self.next_id += 1;
        self.faults.push(Fault {
            id: self.next_id,
            kind: kind.to_string(),
            title: title.to_string(),
            action,
        });
        self.next_id
    }

    /// Drops the open fault of `kind` once its cause is gone. True if one was open.
    pub fn resolve(&mut self, kind: &str) -> bool {
        let before = self.faults.len();
        self.faults.retain(|f| f.kind != kind);
        self.faults.len() != before
    }

    /// "Dismiss" in the tray: clears the display. True if anything was open.
    pub fn dismiss(&mut self) -> bool {
        let had = !self.faults.is_empty();
        self.faults.clear();
        had
    }

    pub fn get(&self, id: u64) -> Option<&Fault> {
        self.faults.iter().find(|f| f.id == id)
    }

    pub fn list(&self) -> &[Fault] {
        &self.faults
    }
}

/// Tray tooltip: plain "ShotSense" while nothing is wrong.
pub fn tooltip(faults: &[Fault]) -> String {
    match faults.len() {
        0 => "ShotSense".to_string(),
        1 => "ShotSense: 1 problem".to_string(),
        n => format!("ShotSense: {n} problems"),
    }
}

/// Title of the tray submenu, or None when it must not be shown.
pub fn submenu_title(faults: &[Fault]) -> Option<String> {
    (!faults.is_empty()).then(|| format!("Problems ({})", faults.len()))
}

#[derive(Default)]
pub struct Faults(Mutex<FaultList>);

impl Faults {
    fn lock(&self) -> std::sync::MutexGuard<'_, FaultList> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn snapshot(&self) -> Vec<Fault> {
        self.lock().list().to_vec()
    }

    pub fn get(&self, id: u64) -> Option<Fault> {
        self.lock().get(id).cloned()
    }
}

/// Shows the current list in the tray and tells the frontend.
fn publish<R: Runtime>(app: &AppHandle<R>) {
    let list = app.state::<Faults>().snapshot();
    if let Err(e) = crate::tray::refresh(app) {
        eprintln!("Could not update the tray with the fault list: {e}");
    }
    let _ = app.emit("faults-changed", &list);
}

pub fn report<R: Runtime>(app: &AppHandle<R>, kind: &str, title: &str, action: FaultAction) {
    eprintln!("Fault [{kind}]: {title}");
    app.state::<Faults>().lock().report(kind, title, action);
    publish(app);
}

pub fn resolve<R: Runtime>(app: &AppHandle<R>, kind: &str) {
    let changed = app.state::<Faults>().lock().resolve(kind);
    if changed {
        publish(app);
    }
}

pub fn dismiss<R: Runtime>(app: &AppHandle<R>) {
    let changed = app.state::<Faults>().lock().dismiss();
    if changed {
        publish(app);
    }
}

/// Frontend side of the channel (`reportFault` in `src/lib/faults.ts`).
#[tauri::command]
pub fn report_fault(app: AppHandle, kind: String, title: String, action: FaultAction) {
    report(&app, &kind, &title, action);
}

/// Open faults, for views that mount after a fault was already reported.
#[tauri::command]
pub fn get_faults(faults: tauri::State<'_, Faults>) -> Vec<Fault> {
    faults.snapshot()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_shows_without_a_fault() {
        let list = FaultList::default();
        assert_eq!(tooltip(list.list()), "ShotSense");
        assert_eq!(submenu_title(list.list()), None);
    }

    #[test]
    fn tooltip_and_submenu_count_open_faults() {
        let mut list = FaultList::default();
        list.report("hotkey", "Ctrl+Shift+S is in use by another app.", FaultAction::OpenSettings);
        assert_eq!(tooltip(list.list()), "ShotSense: 1 problem");
        assert_eq!(submenu_title(list.list()).as_deref(), Some("Problems (1)"));
        list.report("history-save", "History could not be saved.", FaultAction::OpenHistory);
        assert_eq!(tooltip(list.list()), "ShotSense: 2 problems");
        assert_eq!(submenu_title(list.list()).as_deref(), Some("Problems (2)"));
    }

    #[test]
    fn same_kind_replaces_instead_of_piling_up() {
        let mut list = FaultList::default();
        let first = list.report("hotkey", "A is in use.", FaultAction::OpenSettings);
        let second = list.report("hotkey", "B is in use.", FaultAction::OpenSettings);
        assert_ne!(first, second);
        assert_eq!(list.list().len(), 1);
        assert_eq!(list.list()[0].title, "B is in use.");
        assert!(list.get(first).is_none());
        assert!(list.get(second).is_some());
    }

    #[test]
    fn resolve_drops_only_its_kind() {
        let mut list = FaultList::default();
        list.report("hotkey", "In use.", FaultAction::OpenSettings);
        list.report("key-save", "Not saved.", FaultAction::OpenSettings);
        assert!(list.resolve("hotkey"));
        assert!(!list.resolve("hotkey"));
        assert_eq!(list.list().len(), 1);
        assert_eq!(list.list()[0].kind, "key-save");
    }

    #[test]
    fn dismiss_clears_the_display() {
        let mut list = FaultList::default();
        assert!(!list.dismiss());
        list.report("hotkey", "In use.", FaultAction::OpenSettings);
        list.report("history-load", "Not loaded.", FaultAction::OpenHistory);
        assert!(list.dismiss());
        assert!(list.list().is_empty());
        assert_eq!(tooltip(list.list()), "ShotSense");
        // Ids keep counting, so a stale menu click never hits a new fault.
        let id = list.report("hotkey", "In use.", FaultAction::OpenSettings);
        assert_eq!(id, 3);
    }

    #[test]
    fn every_fault_offers_exactly_one_action() {
        let mut list = FaultList::default();
        list.report("clipboard-path", "The path could not be copied.", FaultAction::CaptureAgain);
        let label = menu_label(&list.list()[0]);
        assert_eq!(label, "The path could not be copied. Capture again\u{2026}");
        assert_eq!(FaultAction::OpenSettings.event(), "open-settings");
        assert_eq!(FaultAction::OpenHistory.event(), "open-history");
        assert_eq!(FaultAction::CaptureAgain.event(), "trigger-capture");
    }

    #[test]
    fn actions_use_the_names_the_frontend_sends() {
        let a: FaultAction = serde_json::from_str("\"open-settings\"").unwrap();
        assert_eq!(a, FaultAction::OpenSettings);
        let a: FaultAction = serde_json::from_str("\"capture-again\"").unwrap();
        assert_eq!(a, FaultAction::CaptureAgain);
        let json = serde_json::to_value(Fault {
            id: 1,
            kind: "hotkey".into(),
            title: "t".into(),
            action: FaultAction::OpenHistory,
        })
        .unwrap();
        assert_eq!(json["action"], "open-history");
    }
}
