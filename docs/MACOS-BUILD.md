# Building ShotSense on macOS

This guide covers building ShotSense on a Mac (Apple Silicon, macOS 14 Sonoma or
newer). No Apple Developer account required — we use ad-hoc code signing.

## Prerequisites

Install once per machine:

```bash
# 1. Xcode Command Line Tools (compiler, codesign, PlistBuddy)
xcode-select --install

# 2. Rust toolchain (rustup)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
# After install, restart shell so cargo is on PATH

# 3. Node.js (use whichever you prefer — Homebrew or fnm)
brew install node
# or: curl -fsSL https://fnm.vercel.app/install | bash && fnm install --lts
```

Verify versions:

```bash
xcodebuild -version   # any recent Xcode CLT
rustc --version       # 1.77+ recommended
node --version        # 18+ recommended
```

## First-time setup

```bash
# Clone the repo (paths assume you keep it in ~/Code)
mkdir -p ~/Code && cd ~/Code
git clone <your-repo-url> shotsense
cd shotsense

# Install JS dependencies
npm install

# Rust deps download automatically on first build
```

## Development build

```bash
npm run tauri dev
```

On first launch, macOS will prompt for **Screen Recording permission** the first
time you trigger a capture. Grant it in *System Settings -> Privacy & Security ->
Screen Recording*. You need to restart ShotSense once after granting.

> The default hotkey on Mac is **Cmd+Shift+S** (cross-platform branch in
> `hotkey.rs`). It is changeable in Settings.

## Production build

```bash
# Build the .app bundle (release mode, ~3-5 min first time)
npm run tauri build

# Patch Info.plist + ad-hoc sign (one command)
./scripts/macos-postbuild.sh
```

The bundle lands at:

```
src-tauri/target/release/bundle/macos/ShotSense.app
```

Open it:

```bash
open src-tauri/target/release/bundle/macos/ShotSense.app
```

### What the post-build script does

1. Adds `LSUIElement=true` to `Info.plist` so the app runs tray-only without a
   Dock icon (matches the Windows experience).
2. Adds `NSScreenCaptureUsageDescription` so the TCC permission dialog shows a
   useful message instead of the generic system text.
3. Signs the bundle with `$APPLE_SIGNING_IDENTITY` if set (the variable Tauri
   itself reads), otherwise ad-hoc (`-`). Ad-hoc satisfies Gatekeeper enough to
   launch locally, but its identity changes with every build, so macOS asks for
   Screen Recording and Keychain access again after each rebuild. For your own
   builds, sign with your Apple Development identity to keep both grants:

   ```bash
   security find-identity -v -p codesigning   # pick the "Apple Development: …" line
   export APPLE_SIGNING_IDENTITY="Apple Development: you@example.com (TEAMID)"
   npm run tauri build -- --bundles app && ./scripts/macos-postbuild.sh
   ```

## Sharing the build with a friend

Since the app is **not** notarized (no Apple Developer account), your friend
will see a Gatekeeper warning on first launch. They have two ways to bypass it:

### Option A — Right-click "Open"

1. They locate `ShotSense.app` in Finder.
2. Right-click (or Ctrl-click) the app -> *Open*.
3. Click *Open* in the warning dialog.

This adds an explicit trust exception. Subsequent launches work normally.

### Option B — Clear quarantine flag (cleaner)

After they receive the app (download / AirDrop / USB), tell them to run:

```bash
xattr -dr com.apple.quarantine /Applications/ShotSense.app
```

Adjust the path to wherever they put it.

### Packaging for transfer

```bash
# Zip the .app for transfer (preserves bundle structure + signing)
cd src-tauri/target/release/bundle/macos
ditto -c -k --sequesterRsrc --keepParent ShotSense.app ShotSense.zip
```

`ditto` is the macOS-correct way to zip an .app — plain `zip` can corrupt
extended attributes and break the ad-hoc signature.

## Troubleshooting

### "ShotSense.app is damaged and can't be opened"

The ad-hoc signature is missing or invalid. Re-run:

```bash
./scripts/macos-postbuild.sh
```

If that fails, manually re-sign:

```bash
codesign --force --deep --sign - src-tauri/target/release/bundle/macos/ShotSense.app
codesign --verify --verbose src-tauri/target/release/bundle/macos/ShotSense.app
```

### Capture returns a black image / does nothing

Screen Recording permission was not granted, or was granted but ShotSense was
not restarted. Open *System Settings -> Privacy & Security -> Screen & System
Audio Recording*, make sure ShotSense is toggled on, then fully quit and
relaunch the app. Without the grant macOS silently returns only the desktop
wallpaper, which looks like a plain grey or black image.

If the image stays grey although the toggle is on, the grant belongs to an
older ad-hoc build: toggling does not update it. Reset it, relaunch and grant
once more (sign with a stable identity, see above, to stop this recurring):

```bash
tccutil reset ScreenCapture com.shotsense.app
```

### Build fails with `can't find crate for proc_macro_hack` (E0463)

With Xcode 27.1, `strip` leaves a mis-aligned LINKEDIT string pool in dylibs
built for macOS 14.0, and dyld refuses to load the proc-macro dylibs. The
`[profile.release.build-override] strip = false` entry in `src-tauri/Cargo.toml`
avoids it. After removing it, `cargo clean` is needed to rebuild the proc macros.

### App appears in Dock instead of tray-only

`LSUIElement` was not applied. Confirm with:

```bash
/usr/libexec/PlistBuddy -c "Print :LSUIElement" \
  src-tauri/target/release/bundle/macos/ShotSense.app/Contents/Info.plist
```

If it prints `false` or errors, re-run the post-build script.

### Global hotkey does not trigger

macOS sometimes requires **Accessibility** permission for global shortcuts on
older hardware. Add ShotSense in *System Settings -> Privacy & Security ->
Accessibility*. On Apple Silicon + macOS 14, the global-shortcut plugin
typically works without this.

## Cross-machine workflow (Windows -> Mac)

If you edit on Windows and build on Mac:

```bash
# On Windows (after edits):
git add -A && git commit -m "feat: ..."
git push

# On Mac:
git pull
npm install        # only if package.json changed
npm run tauri build
./scripts/macos-postbuild.sh
```

The build output (`src-tauri/target/`) is gitignored — each host builds its own.
