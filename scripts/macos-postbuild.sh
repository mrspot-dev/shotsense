#!/usr/bin/env bash
# macOS post-build script for ShotSense.
#
# Tauri Bundler does not expose a way to inject custom Info.plist keys via
# tauri.conf.json, so we patch them here:
#   - LSUIElement=true       — tray-only app, hide from Dock + cmd-tab
#   - NSScreenCaptureUsageDescription — TCC dialog text for Screen Recording
#
# After patching, the bundle is ad-hoc signed (no Apple Developer account
# required). This is enough to run locally and to share with a friend; the
# recipient just needs to clear the quarantine flag once (see README).
#
# Usage:
#   npm run tauri build
#   ./scripts/macos-postbuild.sh
#
# Optional: pass a custom .app path as $1 (default: target/release/bundle/macos/ShotSense.app)

set -euo pipefail

APP_PATH="${1:-src-tauri/target/release/bundle/macos/ShotSense.app}"
PLIST="$APP_PATH/Contents/Info.plist"

if [[ ! -d "$APP_PATH" ]]; then
    echo "Error: bundle not found at $APP_PATH" >&2
    echo "Hint: run 'npm run tauri build' first." >&2
    exit 1
fi

echo "Patching Info.plist at $PLIST"

# Set or replace LSUIElement
if /usr/libexec/PlistBuddy -c "Print :LSUIElement" "$PLIST" >/dev/null 2>&1; then
    /usr/libexec/PlistBuddy -c "Set :LSUIElement true" "$PLIST"
else
    /usr/libexec/PlistBuddy -c "Add :LSUIElement bool true" "$PLIST"
fi

# Set or replace NSScreenCaptureUsageDescription
DESC="ShotSense needs Screen Recording permission to capture your screen and send it to Claude."
if /usr/libexec/PlistBuddy -c "Print :NSScreenCaptureUsageDescription" "$PLIST" >/dev/null 2>&1; then
    /usr/libexec/PlistBuddy -c "Set :NSScreenCaptureUsageDescription $DESC" "$PLIST"
else
    /usr/libexec/PlistBuddy -c "Add :NSScreenCaptureUsageDescription string $DESC" "$PLIST"
fi

# APPLE_SIGNING_IDENTITY is Tauri's own variable; with it, Tauri signs the
# bundle and we re-sign with the same identity after patching Info.plist.
# A stable identity keeps Screen Recording and Keychain grants across rebuilds;
# ad-hoc ("-") changes with every build, so macOS asks again each time.
SIGN_ID="${APPLE_SIGNING_IDENTITY:--}"
echo "Signing $APP_PATH with: $SIGN_ID"
codesign --force --deep --sign "$SIGN_ID" "$APP_PATH"

echo "Verifying signature"
codesign --verify --verbose "$APP_PATH"

echo ""
echo "Done. App ready at: $APP_PATH"
echo "Open with: open '$APP_PATH'"
