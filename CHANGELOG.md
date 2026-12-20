# Changelog

All notable changes to ShotSense will be documented in this file.

## [1.3.0] - 2026-12-20

### Added
- Use without an API key: the setup has a "Skip: I only use it with Claude Code" link. Select a region, press C, and paste the file path into Claude Code. Questions with Enter still need a key and open Settings without one

### Changed
- A missing API key no longer opens Settings on every start once the setup is finished
- The first setup screen mentions the Claude Code path (C)

## [1.2.1] - 2026-11-05

### Security
- HTML inside an answer is now shown as text. Text on a screenshot can steer what Claude writes, and real HTML in the answer could have built a fake code block whose Copy button puts hidden text on the clipboard. Line breaks inside table cells still work. This affects 1.1.0 and 1.2.0; please update
- Link text in answers is rendered as markdown and link targets are escaped, so a link can no longer carry HTML of its own

## [1.2.0] - 2026-11-05

### Added
- Price tag on the selection: while you drag, the size label shows the image's tokens and its price with Fast and Deep ("1920×1080 · 2.7k tokens · Fast 0.5¢ · Deep 1.3¢"). Without a selection a small pill shows the same for the whole screen. The label stays on screen at every edge of the monitor
- Question suggestion in the prompt bar: the bar shows a thumbnail of the capture, reads its text with the local Windows OCR and offers one suggestion such as "Fix this error", "Translate to English" or "Summarize". Typing replaces it, 1-6 keep their templates. Escape or Save while Enter waits for the suggestion sends nothing
- Claude points at places: when an answer refers to spots in the screenshot, Claude numbers them in the text and the answer window shows the screenshot with numbered frames. Hovering a number lights its frame. "Copy with marks" copies the screenshot with the frames drawn in
- Watch (X): select a region, press X, and ShotSense captures it again every 2 minutes (1-60 in Settings) and asks Claude only when it really changes. A blinking cursor, a ticking clock or an unread counter never sends anything, a changed line of text does. The answer goes to History and to a "Watch 1: something changed · Open" line in the tray. Up to 3 watches, in memory until you quit
- Watch cost guard: three reports in consecutive checks or six within an hour pause the watch ("Watch 1 paused: changes too often · Resume" in the tray), and a failed request pauses it until Resume. Areas blurred with E before X stay blurred in every capture that is compared or sent
- Prompt caching for follow-ups: from the second follow-up on, the earlier screenshots of a conversation are read from Anthropic's prompt cache at a tenth of the input price. The receipt shows the cached share and the saving ("3.6k in (3.3k cached) / 300 out · < $0.01 · −56%"). The cache lasts 5 minutes; after a longer pause the next follow-up stores the screenshots again

### Changed
- Enter on an empty prompt bar now sends the suggested question. It used to do nothing; to send your own question, type it first. Enter waits at most 1.5 s for the OCR, then sends "What do you see?"
- Screenshots larger than Claude reads in full (2576 px long edge, 4784 image tokens) are scaled down to exactly what Claude sees before they are sent, so the upload carries no pixels the API would discard and Claude's coordinates refer to the image it was sent. The label says so ("3840×2160 → Claude sees 2576×1449"). Saved, copied and stored screenshots keep the full resolution
- The first follow-up of a conversation stores its prompt in the cache, which bills that part at 1.25× once. A single question without follow-ups writes no cache and costs what it did
- Images sent to Claude are always labelled "Image 1:", "Image 2:" and so on, also a single one, so the earlier turns of a conversation stay identical from one follow-up to the next
- The price and size label at the selection is larger and easier to read
- The prompt bar has a close button (×) that works like Escape
- "Copy with marks" confirms the copy ("Copied") or reports a failure

### Fixed
- The answer window can be scrolled up again while and after an answer streams. It used to jump back to the bottom on every frame; now it follows only while you are at the bottom, also through code blocks, tables and lists
- A capture that hangs longer than 8 seconds no longer leaves ShotSense deaf to the hotkey: it resets, says "Capture took too long – press the hotkey again" and lists the problem in the tray. Each capture writes its timings to capture-timings.log in the app data folder (newest 200 lines, timings only, never uploaded)

## [1.1.0] - 2026-11-04

### Added
- A failed answer ends on a checkpoint card with the screenshot, one plain sentence about the cause (overloaded API, rejected key, unreadable keychain, dropped connection) and Retry or Retry with Fast, instead of a spinner or a cut-off answer
- Paste-ready answers: every code block has a Copy chip that copies the code without fences, and every table has Copy for Excel, which pastes into separate cells in Excel, Sheets or Numbers
- D in the capture overlay compares the selection with the previous screenshot in History and asks what changed. During "+ Screenshot" it compares with the conversation's own last shot
- Cost receipt under each finished answer: the model that answered, tokens in and out, and the estimated price. History shows the total for the current month
- Problems in the tray: things that used to fail silently (a taken hotkey, History that could not be saved or loaded, the API key that could not be saved or removed, a screenshot path that could not be copied, a capture that failed) show as "ShotSense: 1 problem" on the tray icon and in a Problems menu with one action each. Dismiss clears it; without a problem the tray looks as before
- Starting ShotSense a second time no longer fails silently: the running instance says "ShotSense is already running in the tray"

### Changed
- A taken hotkey no longer stops ShotSense from starting. The app starts without it and Settings explains what happened
- Changing the hotkey registers the new combination before releasing the old one. If the new one is taken, the old one keeps working
- The copy button above an answer confirms the copy or reports a failure
- The message for a failed capture is in English like the rest of the app (it was the only German string)

### Fixed
- An answer whose connection dropped before the end is no longer saved to History as if it were complete
- Closing the response window stops the running request, so an answer nobody reads is no longer generated and billed
- Late events of a closed or superseded request can no longer leak into the next answer
- History that cannot be loaded says so instead of looking empty

## [1.0.3] - 2026-10-31

### Fixed
- The prompt bar sizes itself to its content. The sixth template (Compare) wraps into a second row of chips, which a fixed window height used to cut off

## [1.0.2] - 2026-09-26

### Changed
- New app icon: a selection frame around a terminal prompt, replacing the default Tauri icon in the taskbar, the tray and the installer

## [1.0.1] - 2026-09-13

### Fixed
- Window mode (W) selects exactly the visible window. It used to include the invisible resize border Windows 10 and 11 keep around every window, so captures carried a thin strip of whatever sat behind it

## [1.0.0] - 2026-09-13

### Added
- Capture follows the mouse: the hotkey captures the monitor the cursor is on and opens the overlay there. This includes monitors left of or above the primary and mixed scaling, for example a 150 % laptop next to a 100 % external screen. Window mode, magnifier, color picker, coordinates and annotations work on that monitor
- Start with Windows: a toggle in Settings and a pre-checked option on the last step of the setup wizard. Off for anyone who closes the wizard early
- Clear message when Claude declines a request ("Claude declined to answer this request.") instead of a cut-off answer that looks finished

### Changed
- Deep uses Claude Opus 5. A request its safety classifiers decline is retried server-side on Anthropic's recommended fallback model
- The last region (R) is remembered per monitor and only reused on the monitor it was taken on
- The coordinate label shows desktop coordinates, so a monitor left of the primary shows negative x

## [0.2.5] - 2026-09-13

### Changed
- Renamed the app to ShotSense (formerly ClaudeShot)
- Bundle identifier changed from `com.claudeshot.app` to `com.shotsense.app`. Settings, history and the stored API key do not carry over from the old name; enter your API key again on first launch

## [0.1.0] - 2026-03-13

### Added
- Global hotkey (Ctrl+Shift+S) triggers screen capture from any application
- Area selection with transparent fullscreen overlay and crosshair cursor
- Prompt bar with 4 preset templates and custom text input
- Model toggle per request: Fast (Sonnet) / Deep (Opus)
- Claude Vision API integration with SSE streaming responses
- Floating response overlay with markdown rendering and syntax highlighting
- Draggable and resizable response overlay that remembers position
- Settings panel with OS Keychain API key storage
- Configurable hotkey with live recording
- Capture history with SQLite (last 20 entries, searchable)
- System tray integration (no main window)
- Dark, minimal design (Raycast-inspired)
- First-run experience: auto-opens Settings if no API key found
- Keyboard-first navigation throughout
