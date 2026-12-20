//! Failure triggers for hand tests in debug builds: start the app with
//! `SHOTSENSE_SIMULATE=<value>[,<value>...]`. Each value fires once, at the
//! next place it applies. The module is compiled only with
//! `debug_assertions`, so release builds neither read the variable nor carry
//! the code.

use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Simulation {
    /// The start hotkey counts as taken by another app.
    HotkeyTaken,
    /// The next request ends like HTTP 529.
    Overloaded,
    /// The next answer stops after a few chunks, without `message_stop`.
    StreamBreak,
    /// The next read or write of the API key fails.
    Keychain,
    /// The next watch check counts as a change. A watch started while this
    /// is armed takes that check 5 s after its baseline instead of after
    /// the interval.
    WatchChange,
    /// The next screen capture hangs 10 s (the overlay gives up after 8 s).
    CaptureSlow,
}

impl Simulation {
    fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "hotkey-taken" => Some(Self::HotkeyTaken),
            "overloaded" => Some(Self::Overloaded),
            "stream-break" => Some(Self::StreamBreak),
            "keychain" => Some(Self::Keychain),
            "watch-change" => Some(Self::WatchChange),
            "capture-slow" => Some(Self::CaptureSlow),
            _ => None,
        }
    }
}

/// Parses the variable's value. Unknown names are returned separately so the
/// caller can warn about a typo instead of silently testing nothing.
fn parse_list(value: &str) -> (Vec<Simulation>, Vec<String>) {
    let mut known = Vec::new();
    let mut unknown = Vec::new();
    for part in value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        match Simulation::parse(part) {
            Some(s) => known.push(s),
            None => unknown.push(part.to_string()),
        }
    }
    (known, unknown)
}

/// Removes `kind` from the pending list. True when it was pending.
fn take_from(pending: &mut Vec<Simulation>, kind: Simulation) -> bool {
    match pending.iter().position(|&s| s == kind) {
        Some(i) => {
            pending.remove(i);
            true
        }
        None => false,
    }
}

fn pending() -> &'static Mutex<Vec<Simulation>> {
    static PENDING: OnceLock<Mutex<Vec<Simulation>>> = OnceLock::new();
    PENDING.get_or_init(|| {
        let value = std::env::var("SHOTSENSE_SIMULATE").unwrap_or_default();
        let (known, unknown) = parse_list(&value);
        for name in unknown {
            eprintln!(
                "SHOTSENSE_SIMULATE: unknown value {name:?} \
                 (use hotkey-taken, overloaded, stream-break, keychain, watch-change or capture-slow)"
            );
        }
        if !known.is_empty() {
            eprintln!("SHOTSENSE_SIMULATE: armed {known:?}");
        }
        Mutex::new(known)
    })
}

/// True exactly once per armed value: the caller then fakes that failure.
pub fn take(kind: Simulation) -> bool {
    let mut list = pending().lock().unwrap_or_else(|e| e.into_inner());
    let fired = take_from(&mut list, kind);
    if fired {
        eprintln!("SHOTSENSE_SIMULATE: firing {kind:?}");
    }
    fired
}

/// True while `kind` is armed and has not fired yet. Does not consume it.
pub fn is_armed(kind: Simulation) -> bool {
    pending().lock().unwrap_or_else(|e| e.into_inner()).contains(&kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_documented_value_and_reports_typos() {
        let (known, unknown) =
            parse_list("hotkey-taken, overloaded,stream-break,keychain,watch-change,capture-slow,overload");
        assert_eq!(
            known,
            vec![
                Simulation::HotkeyTaken,
                Simulation::Overloaded,
                Simulation::StreamBreak,
                Simulation::Keychain,
                Simulation::WatchChange,
                Simulation::CaptureSlow
            ]
        );
        assert_eq!(unknown, vec!["overload".to_string()]);
        assert_eq!(parse_list(""), (vec![], vec![]));
    }

    #[test]
    fn each_value_fires_once() {
        let mut pending = vec![Simulation::Overloaded, Simulation::Keychain];
        assert!(!take_from(&mut pending, Simulation::StreamBreak));
        assert!(take_from(&mut pending, Simulation::Overloaded));
        assert!(!take_from(&mut pending, Simulation::Overloaded));
        assert!(take_from(&mut pending, Simulation::Keychain));
        assert!(pending.is_empty());
    }
}
