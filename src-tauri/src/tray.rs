use crate::faults::{self, Fault, Faults};
use crate::watch::{self, Notice, Pause, WatchInfo, Watches};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, Runtime,
};

const TRAY_ID: &str = "main";
const FAULT_PREFIX: &str = "fault:";
const DISMISS_ID: &str = "dismiss-faults";
const WATCH_OPEN_PREFIX: &str = "watch-open:";
const WATCH_STOP_PREFIX: &str = "watch-stop:";
const WATCH_RESUME_PREFIX: &str = "watch-resume:";
const WATCH_STOP_ALL_ID: &str = "watch-stop-all";

/// One line of the tray menu, decided from the state before it becomes a
/// Tauri item, so every state can be checked in a test.
#[derive(Debug, Clone, PartialEq)]
enum Entry {
    Item { id: String, label: String },
    Separator,
    Submenu { id: &'static str, title: String, items: Vec<Entry> },
}

fn item(id: impl Into<String>, label: impl Into<String>) -> Entry {
    Entry::Item { id: id.into(), label: label.into() }
}

/// The tray menu. Watch notices, paused watches, "Watching (n)" (always with
/// "Stop Watch k" per watch and "Stop all") and "Problems (n)" appear only
/// while there is something in them.
fn menu_entries(
    open: &[Fault],
    watching: &[WatchInfo],
    notices: &[Notice],
    paused: &[(u64, Pause)],
) -> Vec<Entry> {
    let mut entries = vec![item("capture", "Capture"), item("settings", "Settings"), item("history", "History")];

    for notice in notices {
        entries.push(item(format!("{WATCH_OPEN_PREFIX}{}", notice.id), notice.menu_label()));
    }

    for &(watch_id, pause) in paused {
        entries.push(item(format!("{WATCH_RESUME_PREFIX}{watch_id}"), watch::paused_label(watch_id, pause)));
    }

    if let Some(title) = watch::submenu_title(watching) {
        let mut items: Vec<Entry> = watching
            .iter()
            .map(|w| item(format!("{WATCH_STOP_PREFIX}{}", w.id), w.menu_label()))
            .collect();
        items.push(Entry::Separator);
        items.push(item(WATCH_STOP_ALL_ID, "Stop all"));
        entries.push(Entry::Submenu { id: "watching", title, items });
    }

    if let Some(title) = faults::submenu_title(open) {
        let mut items: Vec<Entry> = open
            .iter()
            .map(|fault| item(format!("{FAULT_PREFIX}{}", fault.id), faults::menu_label(fault)))
            .collect();
        items.push(Entry::Separator);
        items.push(item(DISMISS_ID, "Dismiss"));
        entries.push(Entry::Submenu { id: "problems", title, items });
    }

    entries.push(item("quit", "Quit"));
    entries
}

fn build_menu<R: Runtime, M: Manager<R>>(
    app: &M,
    open: &[Fault],
    watching: &[WatchInfo],
    notices: &[Notice],
    paused: &[(u64, Pause)],
) -> tauri::Result<Menu<R>> {
    let menu = Menu::new(app)?;
    for entry in menu_entries(open, watching, notices, paused) {
        match entry {
            Entry::Item { id, label } => menu.append(&MenuItem::with_id(app, id, label, true, None::<&str>)?)?,
            Entry::Separator => menu.append(&PredefinedMenuItem::separator(app)?)?,
            Entry::Submenu { id, title, items } => {
                let sub = Submenu::with_id(app, id, title, true)?;
                for entry in items {
                    match entry {
                        Entry::Item { id, label } => sub.append(&MenuItem::with_id(app, id, label, true, None::<&str>)?)?,
                        Entry::Separator => sub.append(&PredefinedMenuItem::separator(app)?)?,
                        Entry::Submenu { .. } => unreachable!("the tray has no nested submenus"),
                    }
                }
                menu.append(&sub)?;
            }
        }
    }
    Ok(menu)
}

/// Rebuilds menu and tooltip from the open faults and the watches.
pub fn refresh<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return Ok(());
    };
    let open = app.state::<Faults>().snapshot();
    let (watching, notices, paused) = app.state::<Watches>().snapshot();
    tray.set_menu(Some(build_menu(app, &open, &watching, &notices, &paused)?))?;
    let mut tooltip = faults::tooltip(&open);
    if let Some(line) = watch::tooltip_line(watching.len(), paused.len(), &notices) {
        tooltip = format!("{tooltip}
{line}");
    }
    tray.set_tooltip(Some(tooltip))?;
    Ok(())
}

pub fn setup_tray(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let menu = build_menu(app, &[], &[], &[], &[])?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(app.default_window_icon()
            .ok_or("No default window icon configured")?
            .clone())
        .menu(&menu)
        .tooltip("ShotSense")
        .on_menu_event(|app_handle, event| match event.id.as_ref() {
            "capture" => {
                let _ = app_handle.emit("trigger-capture", "tray");
            }
            "settings" => {
                let _ = app_handle.emit("open-settings", ());
            }
            "history" => {
                let _ = app_handle.emit("open-history", ());
            }
            "quit" => {
                app_handle.exit(0);
            }
            DISMISS_ID => faults::dismiss(app_handle),
            WATCH_STOP_ALL_ID => watch::stop_all(app_handle),
            id if id.starts_with(WATCH_STOP_PREFIX)
                || id.starts_with(WATCH_OPEN_PREFIX)
                || id.starts_with(WATCH_RESUME_PREFIX) =>
            {
                if let Some(n) = id.strip_prefix(WATCH_STOP_PREFIX).and_then(|n| n.parse().ok()) {
                    watch::stop(app_handle, n);
                } else if let Some(n) = id.strip_prefix(WATCH_OPEN_PREFIX).and_then(|n| n.parse().ok()) {
                    watch::open_notice(app_handle, n);
                } else if let Some(n) = id.strip_prefix(WATCH_RESUME_PREFIX).and_then(|n| n.parse().ok()) {
                    watch::resume(app_handle, n);
                }
            }
            id => {
                let fault = id
                    .strip_prefix(FAULT_PREFIX)
                    .and_then(|n| n.parse::<u64>().ok())
                    .and_then(|n| app_handle.state::<Faults>().get(n));
                if let Some(fault) = fault {
                    // The payload names the source in the capture timing log.
                    let _ = app_handle.emit(fault.action.event(), "problem");
                }
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = tray.app_handle().emit("trigger-capture", "tray");
            }
        })
        .build(app)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::faults::FaultAction;

    fn watch(id: u64) -> WatchInfo {
        WatchInfo { id, width: 300, height: 200, interval_min: 2 }
    }

    fn notice(id: u64, watch_id: u64, failed: bool) -> Notice {
        Notice { id, watch_id, token: id, capture_id: None, failed }
    }

    fn labels(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .map(|e| match e {
                Entry::Item { label, .. } => label.clone(),
                Entry::Separator => "---".to_string(),
                Entry::Submenu { title, .. } => title.clone(),
            })
            .collect()
    }

    fn watching_items(entries: &[Entry]) -> Vec<(String, String)> {
        let sub = entries.iter().find_map(|e| match e {
            Entry::Submenu { id: "watching", items, .. } => Some(items),
            _ => None,
        });
        sub.expect("no Watching submenu")
            .iter()
            .map(|e| match e {
                Entry::Item { id, label } => (id.clone(), label.clone()),
                Entry::Separator => ("".to_string(), "---".to_string()),
                Entry::Submenu { .. } => panic!("nested submenu"),
            })
            .collect()
    }

    fn assert_full_watching(entries: &[Entry], watches: &[u64]) {
        let items = watching_items(entries);
        let mut want: Vec<(String, String)> = watches
            .iter()
            .map(|&id| (format!("watch-stop:{id}"), watch(id).menu_label()))
            .collect();
        want.push(("".to_string(), "---".to_string()));
        want.push(("watch-stop-all".to_string(), "Stop all".to_string()));
        assert_eq!(items, want);
    }

    #[test]
    fn idle_menu_has_no_watch_lines() {
        assert_eq!(labels(&menu_entries(&[], &[], &[], &[])), ["Capture", "Settings", "History", "Quit"]);
    }

    #[test]
    fn watching_always_lists_each_stop_and_stop_all() {
        let fault = Fault { id: 4, kind: "watch-1".into(), title: "Watch 1 could not capture".into(), action: FaultAction::CaptureAgain };
        let one = [watch(1)];
        let states: Vec<(&str, Vec<Notice>, Vec<(u64, Pause)>, Vec<Fault>)> = vec![
            ("no notice", vec![], vec![], vec![]),
            ("notice open", vec![notice(1, 1, false)], vec![], vec![]),
            ("after open", vec![], vec![], vec![]),
            ("paused by the cost guard", vec![notice(2, 1, false)], vec![(1, Pause::TooOften)], vec![]),
            ("failed and paused", vec![notice(3, 1, true)], vec![(1, Pause::Failed)], vec![]),
            ("capture fault", vec![], vec![], vec![fault.clone()]),
            ("everything at once", vec![notice(5, 1, true)], vec![(1, Pause::Failed)], vec![fault]),
        ];
        for (name, notices, paused, faults) in states {
            let entries = menu_entries(&faults, &one, &notices, &paused);
            assert_full_watching(&entries, &[1]);
            let title = labels(&entries).into_iter().find(|l| l.starts_with("Watching")).unwrap();
            assert_eq!(title, "Watching (1)", "{name}");
            assert_eq!(labels(&entries).last().unwrap(), "Quit", "{name}");
        }
    }

    #[test]
    fn notices_and_pauses_sit_above_watching() {
        let entries = menu_entries(&[], &[watch(1), watch(2)], &[notice(7, 2, false)], &[(1, Pause::Failed)]);
        assert_eq!(
            labels(&entries),
            [
                "Capture",
                "Settings",
                "History",
                "Watch 2: something changed \u{b7} Open",
                "Watch 1 paused after an error \u{b7} Resume",
                "Watching (2)",
                "Quit",
            ]
        );
        assert_full_watching(&entries, &[1, 2]);
    }
}
