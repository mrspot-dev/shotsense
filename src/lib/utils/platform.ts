// Platform detection for default-hotkey + hint-text branching.
// Uses navigator.userAgent which is supported on all Tauri WebViews
// (WKWebView on macOS, WebView2 on Windows, WebKitGTK on Linux).

const ua = typeof navigator !== 'undefined' ? navigator.userAgent : '';

export const IS_MAC = /Macintosh|Mac OS X/i.test(ua);

export const DEFAULT_HOTKEY = IS_MAC ? 'Cmd+Shift+S' : 'Ctrl+Shift+S';
