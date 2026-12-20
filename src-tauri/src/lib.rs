use tauri::{Emitter, Manager};
use screenshots;

mod api;
mod capture;
mod capture_log;
mod db;
mod faults;
mod hotkey;
mod keychain;
mod ocr;
#[cfg(debug_assertions)]
mod simulate;
mod tray;
mod watch;
mod windows_enum;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let result = tauri::Builder::default()
        // First plugin on purpose: a second start hands over to the running
        // instance and exits before anything else initializes. The running
        // one says so instead of the second start dying silently.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            let _ = app.emit("already-running", ());
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        // Registers the exe itself without arguments. The main window starts
        // hidden, so a login start lands silently in the tray.
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .setup(|app| {
            app.manage(faults::Faults::default());
            app.manage(hotkey::HotkeyState::default());
            app.manage(watch::Watches::default());
            tray::setup_tray(app)?;
            // A taken hotkey becomes a fault in the tray, never a failed start.
            hotkey::register_hotkeys(app);
            db::init_db(app)?;
            app.manage(api::ApiClient(reqwest::Client::new()));
            app.manage(api::Requests::default());

            // macOS draws the window shadow from the rectangular frame, not from
            // the rounded, transparent card inside, so it shows as a square outline.
            #[cfg(target_os = "macos")]
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.set_shadow(false);
            }

            // Clipboard-only mode writes PNGs to temp that nothing ever deletes.
            // Drop yesterday's leftovers at startup.
            std::thread::spawn(|| {
                capture::cleanup_temp_captures(&capture::temp_capture_dir(), capture::TEMP_MAX_AGE);
            });

            // Warm up Windows Graphics Capture API — first call after standby/display
            // change can fail silently. A throwaway capture at startup prevents this.
            std::thread::spawn(|| {
                if let Ok(screens) = screenshots::Screen::all() {
                    if let Some(s) = screens.first() {
                        let _ = s.capture(); // discard result, just initialize the API
                    }
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            capture::diagnose_capture,
            capture::capture_fullscreen,
            capture_log::log_capture_timing,
            capture::save_screenshot,
            capture::copy_to_clipboard,
            capture::copy_path_to_clipboard,
            capture::copy_text_to_clipboard,
            windows_enum::list_window_rects,
            ocr::extract_text,
            hotkey::update_hotkey,
            hotkey::unregister_hotkeys,
            faults::report_fault,
            faults::get_faults,
            watch::watch_slots,
            watch::start_watch,
            watch::watch_settled,
            api::send_followup,
            api::cancel_request,
            api::image_prices,
            keychain::set_api_key,
            keychain::test_api_key,
            keychain::has_api_key,
            keychain::delete_api_key,
            db::save_capture,
            db::update_capture_conversation,
            db::get_conversation,
            db::get_latest_image,
            db::get_history,
            db::search_history,
            db::delete_capture,
            db::delete_captures,
            db::clear_history,
            db::delete_old_captures,
            db::get_history_stats,
            db::get_month_spend,
            db::export_history,
        ])
        .run(tauri::generate_context!());

    if let Err(e) = result {
        show_start_error(&format!("ShotSense could not start: {e}"));
        std::process::exit(1);
    }
}

/// The release build has no console, so a failed start needs a dialog to be
/// seen at all.
fn show_start_error(text: &str) {
    eprintln!("{text}");
    #[cfg(windows)]
    unsafe {
        use windows::core::HSTRING;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        MessageBoxW(
            HWND::default(),
            &HSTRING::from(text),
            &HSTRING::from("ShotSense"),
            MB_OK | MB_ICONERROR,
        );
    }
}
