//! Window enumeration for window-capture mode.
//!
//! Returns the on-screen rectangles of visible top-level windows in physical
//! virtual-desktop pixels, in Z-order with the topmost window first. The
//! frontend shifts them by the captured monitor's origin, divides by its
//! scale to get overlay coordinates, and clips against the freeze-frame
//! canvas itself rather than against a monitor size guessed here.

#[derive(serde::Serialize, Clone, Debug)]
pub struct WindowRect {
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Windows smaller than this in either axis are ignored — they are almost
/// always invisible helper windows rather than something worth capturing.
const MIN_EDGE: i32 = 40;

#[tauri::command]
pub async fn list_window_rects() -> Result<Vec<WindowRect>, String> {
    Ok(imp::list())
}

#[cfg(windows)]
mod imp {
    use super::{WindowRect, MIN_EDGE};
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, TRUE};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongW, GetWindowRect, GetWindowTextW, IsIconic, IsWindowVisible,
        GWL_EXSTYLE, WS_EX_TOOLWINDOW,
    };

    /// UWP apps keep hidden windows around that are visible by the old API but
    /// cloaked by the compositor. Without this check the list fills up with
    /// phantom rectangles the user cannot see.
    unsafe fn is_cloaked(hwnd: HWND) -> bool {
        let mut cloaked: u32 = 0;
        let ok = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut core::ffi::c_void,
            core::mem::size_of::<u32>() as u32,
        );
        ok.is_ok() && cloaked != 0
    }

    unsafe fn window_title(hwnd: HWND) -> String {
        let mut buf = [0u16; 512];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize])
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let out = &mut *(lparam.0 as *mut Vec<WindowRect>);

        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || is_cloaked(hwnd) {
            return TRUE;
        }

        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex_style & WS_EX_TOOLWINDOW.0 != 0 {
            return TRUE;
        }

        let title = window_title(hwnd);
        if title.is_empty() {
            return TRUE;
        }

        // GetWindowRect includes the invisible resize border Windows 10/11
        // keeps around most windows (about 7 px left, right and bottom). The
        // DWM frame bounds are the visible edges; fall back when DWM has none.
        let mut rect = RECT::default();
        let dwm_ok = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut core::ffi::c_void,
            core::mem::size_of::<RECT>() as u32,
        )
        .is_ok();
        if !dwm_ok && GetWindowRect(hwnd, &mut rect).is_err() {
            return TRUE;
        }

        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width < MIN_EDGE || height < MIN_EDGE {
            return TRUE;
        }

        out.push(WindowRect {
            title,
            x: rect.left,
            y: rect.top,
            width: width as u32,
            height: height as u32,
        });

        TRUE
    }

    /// EnumWindows walks windows in Z-order, topmost first, and we preserve
    /// that order so the frontend can take the first rectangle that contains
    /// the cursor without sorting.
    pub fn list() -> Vec<WindowRect> {
        let mut out: Vec<WindowRect> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(enum_proc), LPARAM(&mut out as *mut _ as isize));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Enumeration talks to the live desktop, so the only stable assertions are
    /// the invariants the filters promise. On a machine without a session the
    /// list is empty and every check below holds trivially — that is intended,
    /// the test guards against malformed entries, not against emptiness.
    #[test]
    fn every_reported_window_satisfies_the_filters() {
        let windows = imp::list();
        println!("enumerated {} windows", windows.len());
        for w in windows.iter().take(10) {
            println!("  {:>5},{:<5} {:>5}x{:<5} {}", w.x, w.y, w.width, w.height, w.title);
        }

        for w in &windows {
            assert!(!w.title.is_empty(), "empty title survived the filter");
            assert!(
                w.width >= MIN_EDGE as u32 && w.height >= MIN_EDGE as u32,
                "undersized window survived the filter: {}x{}",
                w.width,
                w.height
            );
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::WindowRect;

    /// macOS needs CGWindowListCopyWindowInfo and a screen-recording permission
    /// prompt of its own. Until that exists, window mode simply offers nothing
    /// and the overlay falls back to dragging a region by hand.
    pub fn list() -> Vec<WindowRect> {
        Vec::new()
    }
}
