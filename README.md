<p align="center">
  <img src="static/favicon.png" width="96" alt="ShotSense icon">
</p>

<h1 align="center">ShotSense</h1>

<p align="center">A Snipping Tool alternative for Claude Code on Windows: capture, mark up, paste the path into your session.</p>

<p align="center">
  <a href="https://github.com/mrspot-dev/shotsense/releases/latest"><img src="https://img.shields.io/github/v/release/mrspot-dev/shotsense" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/platform-Windows-blue" alt="Platform: Windows">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/mrspot-dev/shotsense" alt="License: MIT"></a>
</p>

<p align="center">
  <img src="docs/images/capture.png" width="820" alt="ShotSense capture overlay with a marked region">
</p>

Pasting images into Claude Code on Windows is unreliable: Windows Terminal takes Ctrl+V for itself, and Alt+V sometimes reports that there is no image on the clipboard. ShotSense avoids the clipboard image entirely. Press the hotkey, drag over the part of the screen you mean, press <kbd>C</kbd>, and paste the file path into Claude Code. Claude reads the file from there.

No API key is needed for this. If you add your own Anthropic key, you can also ask Claude about a screenshot directly, without opening a browser.

## Download

1. Get the `ShotSense-<version>-portable.exe` file from the [latest release](https://github.com/mrspot-dev/shotsense/releases/latest). There is no installer.
2. Start it. ShotSense lives in the system tray.
3. In the setup, choose "Skip: I only use it with Claude Code" if you do not want to add a key.
4. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>S</kbd>, select a region, press <kbd>C</kbd>, then paste into Claude Code.

The executable is not code signed yet, so Windows SmartScreen shows a warning on the first start ("More info", then "Run anyway").

## Features

**Path to Claude Code.** <kbd>C</kbd> saves the selection as a PNG in your temp folder and puts its path on the clipboard. Paste it into any Claude Code session, also in terminals where image paste does not work.

**Mark what you mean.** <kbd>E</kbd> opens the annotation tools: arrow (<kbd>A</kbd>), frame (<kbd>R</kbd>), text (<kbd>T</kbd>) and blur (<kbd>B</kbd>). Marks and blurs are burned into the file before it leaves the overlay, so a blurred password never reaches Claude.

**Frozen screen.** The hotkey freezes the screen first, so menus, tooltips and hover states stay visible while you select. Arrow keys nudge the selection, <kbd>W</kbd> snaps to a window, <kbd>R</kbd> reuses the last region.

**Ask Claude directly (optional, own API key).** <kbd>Enter</kbd> sends the selection to Claude and shows the answer in a small overlay, with follow-up questions in the same conversation. When Claude points at places, the answer shows numbered frames on your screenshot, and "Copy with marks" copies the image with those frames. Each answer shows what it cost.

**Compare and read text.** <kbd>D</kbd> asks Claude what changed since the previous screenshot. <kbd>T</kbd> extracts the text locally with Windows OCR, no API call.

**Watch a region.** <kbd>X</kbd> checks the selected region every few minutes and tells you when it changes, for example a build badge or a long running job.

## Limits

- Windows first. A macOS build exists but is not signed or notarized; build it from source if you want to try it.
- Screenshots only. No video recording, no scrolling capture, no cloud upload or sharing links.
- Questions inside ShotSense need your own Anthropic API key and are billed to your Anthropic account. ShotSense has no server and no account of its own.
- ShotSense is an independent project and is not affiliated with or endorsed by Anthropic.

## Build from source

Requirements: Node.js (current LTS), Rust (stable) and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your platform.

```bash
npm install
npm run tauri dev      # development
npm run tauri build    # release build
npm test               # frontend tests (vitest)
```

The app is built with Tauri 2, Svelte 5 and Rust. History is stored in a local SQLite file, the API key in the operating system's credential store.

## Support

ShotSense is free. If it saves you time, you can support it by buying the packaged version on [Gumroad](https://eliasfoerg.gumroad.com/l/shotsense).

## License

[MIT](LICENSE)
