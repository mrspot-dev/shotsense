use crate::faults::{self, FaultAction};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

/// What switching hotkeys needs from the OS; a fake in the tests.
pub trait Registrar<K> {
    fn register(&mut self, key: &K) -> Result<(), String>;
    fn unregister(&mut self, key: &K) -> Result<(), String>;
}

/// The configured hotkey and whether the OS has it registered right now
/// (it does not while Settings records a new combination).
#[derive(Debug)]
pub struct HotkeySlot<K> {
    current: Option<K>,
    registered: bool,
}

impl<K> Default for HotkeySlot<K> {
    fn default() -> Self {
        Self { current: None, registered: false }
    }
}

impl<K: PartialEq + Clone> HotkeySlot<K> {
    /// Registers `new` before releasing the old hotkey. When `new` cannot be
    /// registered the old one stays (or, after `suspend`, comes back), so a
    /// taken combination never leaves the app without a hotkey.
    pub fn switch(&mut self, reg: &mut impl Registrar<K>, new: K) -> Result<(), String> {
        if self.registered && self.current.as_ref() == Some(&new) {
            return Ok(());
        }
        if let Err(e) = reg.register(&new) {
            if !self.registered {
                if let Some(old) = self.current.clone() {
                    if old != new && reg.register(&old).is_ok() {
                        self.registered = true;
                    }
                }
            }
            return Err(e);
        }
        if self.registered {
            if let Some(old) = self.current.as_ref() {
                if *old != new {
                    // The new one already works; a failed release only means
                    // the old combination keeps triggering too.
                    let _ = reg.unregister(old);
                }
            }
        }
        self.current = Some(new);
        self.registered = true;
        Ok(())
    }

    /// Releases the hotkey so key combinations reach the WebView while
    /// Settings records a new one. The configured hotkey is remembered.
    pub fn suspend(&mut self, reg: &mut impl Registrar<K>) -> Result<(), String> {
        if self.registered {
            if let Some(k) = self.current.as_ref() {
                reg.unregister(k)?;
            }
            self.registered = false;
        }
        Ok(())
    }

    /// The hotkey that triggers a capture right now, if any.
    pub fn active(&self) -> Option<&K> {
        self.current.as_ref().filter(|_| self.registered)
    }
}

/// A shortcut with the text the user sees ("Ctrl+Shift+S").
#[derive(Debug, Clone)]
pub struct Hotkey {
    shortcut: Shortcut,
    label: String,
}

impl PartialEq for Hotkey {
    fn eq(&self, other: &Self) -> bool {
        self.shortcut == other.shortcut
    }
}

#[derive(Default)]
pub struct HotkeyState(Mutex<HotkeySlot<Hotkey>>);

impl HotkeyState {
    fn lock(&self) -> std::sync::MutexGuard<'_, HotkeySlot<Hotkey>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

struct OsRegistrar<'a, R: Runtime>(&'a AppHandle<R>);

impl<R: Runtime> Registrar<Hotkey> for OsRegistrar<'_, R> {
    fn register(&mut self, key: &Hotkey) -> Result<(), String> {
        self.0
            .global_shortcut()
            .on_shortcut(key.shortcut, |app_handle, _shortcut, event| {
                if event.state == ShortcutState::Pressed {
                    let _ = app_handle.emit("trigger-capture", "hotkey");
                }
            })
            .map_err(|e| e.to_string())
    }

    fn unregister(&mut self, key: &Hotkey) -> Result<(), String> {
        self.0.global_shortcut().unregister(key.shortcut).map_err(|e| e.to_string())
    }
}

/// The sentence for a hotkey the OS refused. Windows refuses a combination
/// another app holds. macOS may accept one that another app also uses, so
/// there a clash can go unreported.
fn taken_message(new: &str, still_active: Option<&str>) -> String {
    match still_active {
        Some(old) if old != new => {
            format!("Hotkey {new} is in use by another app. {old} still works.")
        }
        _ => format!("Hotkey {new} is in use by another app."),
    }
}

/// `SHOTSENSE_SIMULATE=hotkey-taken` in debug builds; always false in release.
fn simulated_taken() -> bool {
    #[cfg(debug_assertions)]
    {
        crate::simulate::take(crate::simulate::Simulation::HotkeyTaken)
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

/// Registers the platform default at startup. A taken hotkey no longer stops
/// the app: it starts and the problem shows in the tray.
pub fn register_hotkeys(app: &tauri::App) {
    // On macOS the convention is Cmd (SUPER) instead of Ctrl
    let (primary, name) = if cfg!(target_os = "macos") {
        (Modifiers::SUPER, "Cmd")
    } else {
        (Modifiers::CONTROL, "Ctrl")
    };
    let hotkey = Hotkey {
        shortcut: Shortcut::new(Some(primary | Modifiers::SHIFT), Code::KeyS),
        label: format!("{name}+Shift+S"),
    };

    let handle = app.handle();
    let result = if simulated_taken() {
        Err("simulated by SHOTSENSE_SIMULATE=hotkey-taken".to_string())
    } else {
        app.state::<HotkeyState>().lock().switch(&mut OsRegistrar(handle), hotkey.clone())
    };
    if let Err(e) = result {
        eprintln!("Could not register {}: {e}", hotkey.label);
        faults::report(handle, "hotkey", &taken_message(&hotkey.label, None), FaultAction::OpenSettings);
    }
}

#[tauri::command]
pub async fn unregister_hotkeys(app: AppHandle, state: tauri::State<'_, HotkeyState>) -> Result<(), String> {
    state.lock().suspend(&mut OsRegistrar(&app))
}

#[tauri::command]
pub async fn update_hotkey(
    app: AppHandle,
    state: tauri::State<'_, HotkeyState>,
    shortcut_str: String,
) -> Result<(), String> {
    // Validate first, before touching any registration
    let (modifiers, code) = parse_shortcut(&shortcut_str)?;
    let hotkey = Hotkey {
        shortcut: Shortcut::new(modifiers, code),
        label: shortcut_str,
    };

    let mut slot = state.lock();
    match slot.switch(&mut OsRegistrar(&app), hotkey.clone()) {
        Ok(()) => {
            drop(slot);
            faults::resolve(&app, "hotkey");
            Ok(())
        }
        Err(e) => {
            eprintln!("Could not register {}: {e}", hotkey.label);
            let message = taken_message(&hotkey.label, slot.active().map(|k| k.label.as_str()));
            drop(slot);
            faults::report(&app, "hotkey", &message, FaultAction::OpenSettings);
            Err(message)
        }
    }
}

fn parse_shortcut(s: &str) -> Result<(Option<Modifiers>, Code), String> {
    let parts: Vec<&str> = s.split('+').collect();
    if parts.is_empty() {
        return Err("Empty shortcut string".to_string());
    }

    let mut modifiers = Modifiers::empty();
    let key_str = parts.last().ok_or("No key found")?;

    for part in &parts[..parts.len() - 1] {
        match part.to_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= Modifiers::CONTROL,
            "shift" => modifiers |= Modifiers::SHIFT,
            "alt" => modifiers |= Modifiers::ALT,
            "super" | "meta" | "cmd" => modifiers |= Modifiers::SUPER,
            _ => return Err(format!("Unknown modifier: {}", part)),
        }
    }

    let code = match key_str.to_uppercase().as_str() {
        "A" => Code::KeyA, "B" => Code::KeyB, "C" => Code::KeyC, "D" => Code::KeyD,
        "E" => Code::KeyE, "F" => Code::KeyF, "G" => Code::KeyG, "H" => Code::KeyH,
        "I" => Code::KeyI, "J" => Code::KeyJ, "K" => Code::KeyK, "L" => Code::KeyL,
        "M" => Code::KeyM, "N" => Code::KeyN, "O" => Code::KeyO, "P" => Code::KeyP,
        "Q" => Code::KeyQ, "R" => Code::KeyR, "S" => Code::KeyS, "T" => Code::KeyT,
        "U" => Code::KeyU, "V" => Code::KeyV, "W" => Code::KeyW, "X" => Code::KeyX,
        "Y" => Code::KeyY, "Z" => Code::KeyZ,
        "0" => Code::Digit0, "1" => Code::Digit1, "2" => Code::Digit2,
        "3" => Code::Digit3, "4" => Code::Digit4, "5" => Code::Digit5,
        "6" => Code::Digit6, "7" => Code::Digit7, "8" => Code::Digit8,
        "9" => Code::Digit9,
        "F1" => Code::F1, "F2" => Code::F2, "F3" => Code::F3, "F4" => Code::F4,
        "F5" => Code::F5, "F6" => Code::F6, "F7" => Code::F7, "F8" => Code::F8,
        "F9" => Code::F9, "F10" => Code::F10, "F11" => Code::F11, "F12" => Code::F12,
        "SPACE" => Code::Space, "ENTER" => Code::Enter, "ESCAPE" => Code::Escape,
        "TAB" => Code::Tab,
        _ => return Err(format!("Unknown key: {}", key_str)),
    };

    let mods = if modifiers.is_empty() { None } else { Some(modifiers) };
    Ok((mods, code))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records every call; combinations in `taken` cannot be registered.
    #[derive(Default)]
    struct Fake {
        taken: Vec<&'static str>,
        registered: Vec<&'static str>,
        calls: Vec<String>,
    }

    impl Registrar<&'static str> for Fake {
        fn register(&mut self, key: &&'static str) -> Result<(), String> {
            self.calls.push(format!("register {key}"));
            if self.taken.contains(key) {
                return Err("taken".into());
            }
            self.registered.push(key);
            Ok(())
        }
        fn unregister(&mut self, key: &&'static str) -> Result<(), String> {
            self.calls.push(format!("unregister {key}"));
            self.registered.retain(|k| k != key);
            Ok(())
        }
    }

    #[test]
    fn registers_the_new_hotkey_before_releasing_the_old() {
        let mut os = Fake::default();
        let mut slot = HotkeySlot::default();
        slot.switch(&mut os, "Ctrl+Shift+S").unwrap();
        slot.switch(&mut os, "Ctrl+Alt+X").unwrap();
        assert_eq!(
            os.calls,
            ["register Ctrl+Shift+S", "register Ctrl+Alt+X", "unregister Ctrl+Shift+S"]
        );
        assert_eq!(os.registered, ["Ctrl+Alt+X"]);
        assert_eq!(slot.active(), Some(&"Ctrl+Alt+X"));
    }

    #[test]
    fn a_taken_new_hotkey_keeps_the_old_one_active() {
        let mut os = Fake { taken: vec!["Ctrl+Alt+X"], ..Fake::default() };
        let mut slot = HotkeySlot::default();
        slot.switch(&mut os, "Ctrl+Shift+S").unwrap();
        assert!(slot.switch(&mut os, "Ctrl+Alt+X").is_err());
        assert_eq!(os.registered, ["Ctrl+Shift+S"]);
        assert_eq!(slot.active(), Some(&"Ctrl+Shift+S"));
        assert!(!os.calls.iter().any(|c| c.starts_with("unregister")));
    }

    #[test]
    fn a_taken_hotkey_after_recording_brings_the_old_one_back() {
        let mut os = Fake { taken: vec!["Ctrl+Alt+X"], ..Fake::default() };
        let mut slot = HotkeySlot::default();
        slot.switch(&mut os, "Ctrl+Shift+S").unwrap();
        slot.suspend(&mut os).unwrap();
        assert!(os.registered.is_empty());
        assert_eq!(slot.active(), None);
        assert!(slot.switch(&mut os, "Ctrl+Alt+X").is_err());
        assert_eq!(os.registered, ["Ctrl+Shift+S"]);
        assert_eq!(slot.active(), Some(&"Ctrl+Shift+S"));
    }

    #[test]
    fn cancelling_a_recording_re_registers_the_same_hotkey() {
        let mut os = Fake::default();
        let mut slot = HotkeySlot::default();
        slot.switch(&mut os, "Ctrl+Shift+S").unwrap();
        slot.suspend(&mut os).unwrap();
        slot.switch(&mut os, "Ctrl+Shift+S").unwrap();
        assert_eq!(os.registered, ["Ctrl+Shift+S"]);
        // Asking for the active hotkey again changes nothing.
        let calls = os.calls.len();
        slot.switch(&mut os, "Ctrl+Shift+S").unwrap();
        assert_eq!(os.calls.len(), calls);
    }

    #[test]
    fn a_taken_start_hotkey_leaves_none_and_a_later_switch_works() {
        let mut os = Fake { taken: vec!["Ctrl+Shift+S"], ..Fake::default() };
        let mut slot = HotkeySlot::default();
        assert!(slot.switch(&mut os, "Ctrl+Shift+S").is_err());
        assert_eq!(slot.active(), None);
        slot.switch(&mut os, "Ctrl+Alt+X").unwrap();
        assert_eq!(slot.active(), Some(&"Ctrl+Alt+X"));
        assert_eq!(os.registered, ["Ctrl+Alt+X"]);
    }

    #[test]
    fn the_message_says_which_hotkey_still_works() {
        assert_eq!(
            taken_message("Ctrl+Alt+X", Some("Ctrl+Shift+S")),
            "Hotkey Ctrl+Alt+X is in use by another app. Ctrl+Shift+S still works."
        );
        assert_eq!(taken_message("Ctrl+Shift+S", None), "Hotkey Ctrl+Shift+S is in use by another app.");
        assert_eq!(
            taken_message("Ctrl+Shift+S", Some("Ctrl+Shift+S")),
            "Hotkey Ctrl+Shift+S is in use by another app."
        );
    }

    #[test]
    fn parses_recorded_combinations() {
        assert_eq!(
            parse_shortcut("Ctrl+Shift+S").unwrap(),
            (Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyS)
        );
        assert!(parse_shortcut("Ctrl+Hyper+S").is_err());
        assert!(parse_shortcut("Ctrl+ß").is_err());
    }
}
