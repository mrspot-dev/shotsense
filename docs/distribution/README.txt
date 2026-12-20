ShotSense 1.2.1
Screenshot to Claude, for Windows.


QUICK START
===========

1. Run ShotSense-portable.exe. There is no installer. The app has no
   main window, it lives in the system tray next to the clock.

2. On first run a short wizard asks for an Anthropic API key. You can
   create one at https://console.anthropic.com/settings/keys
   The key goes into the Windows Credential Manager, never into a file.

3. Press Ctrl+Shift+S anywhere. The screen freezes, you drag a region,
   type a question, and the answer streams back into an overlay.
   With more than one monitor, ShotSense captures the one your mouse
   is on, also when the monitors use different scaling.

4. You do not have to type. The prompt bar reads the text in your
   capture locally and suggests a question, such as "Fix this error"
   or "Translate to English". Enter on the empty bar sends that
   suggestion. Typing replaces it.

To quit, right-click the tray icon and choose Quit.


STARTING WITH WINDOWS
=====================

The last step of the setup wizard offers "Start ShotSense with Windows",
checked by default. You can change it later in Settings under Startup.
When it is on, ShotSense starts quietly in the tray after you log in.

Windows remembers the folder the .exe was in when you switched it on.
If you move ShotSense-portable.exe somewhere else, switch "Start with
Windows" off and on again in Settings, otherwise Windows keeps looking
in the old place.


YOU PAY ANTHROPIC DIRECTLY
==========================

ShotSense has no server, no account and no subscription. It talks to
the Anthropic API with your own key, so every request is billed to your
own Anthropic account. What a request costs depends on the model and on
how long the answer is. Under every answer ShotSense shows a small
receipt with the model, the tokens and the estimated price, and History
shows the total for the current month. The exact bill is at
console.anthropic.com.

While you drag a region, the size label shows what the image costs:
its tokens and the price with Fast and with Deep. A region larger than
Claude reads in full is scaled down to exactly what Claude sees before
it is sent (the label then says "3840x2160 -> Claude sees 2576x1449"),
so the upload is smaller and the price on the label is the price of
the image. Your saved and copied screenshots keep the full resolution.

Follow-up questions are cheaper. ShotSense uses Anthropic's prompt
cache, so a follow-up within 5 minutes of the last one reads the
earlier screenshots at a tenth of the normal price. The first
follow-up stores them, which costs a quarter more for that request;
from the second follow-up on you save. After a pause of more than
5 minutes the cache is gone and the next follow-up stores them
again. The receipt shows it, for example "3.6k in (3.3k cached)
... -56%". A single question without a follow-up costs the same as
before.

Two models are available per request: Fast (Claude Sonnet) is the
default, Deep (Claude Opus) is slower and more expensive. Toggle it in
the prompt bar before sending.


WINDOWS SMARTSCREEN ON FIRST LAUNCH
===================================

The executable is not code-signed, so Windows may greet you with
"Windows protected your PC". Click "More info", then "Run anyway".
A signing certificate is a recurring cost that a tool at this price
cannot carry yet, so for now the warning is expected. If you would
rather verify the file first, upload it to virustotal.com.


KEYS
====

Global
  Ctrl+Shift+S      Start a capture (configurable in Settings)

While selecting a region
  drag              Select
  Shift             Constrain to a square
  Alt               Draw from the center
  R                 Reuse the last region
  W                 Window mode: hover a window, click to take it whole
  arrow keys        Nudge the edge by 1 px, with Shift by 10 px
  Enter             Confirm

After the region is set
  Enter             Ask Claude
  E                 Annotate (arrow, box, text, blur)
  S                 Save the image to disk, no API call
  C                 Write a PNG to temp and put its path on the
                    clipboard, for pasting into a terminal
  T                 Read the text out of the selection and copy it.
                    Runs locally, so it is free and works offline.
  D                 Compare with your previous screenshot and ask
                    Claude what changed (works without a region too)
  X                 Watch the region. ShotSense captures it again
                    every 2 minutes in the background and asks Claude
                    only when it really changes, so an unchanged
                    region costs nothing. The answer lands in History
                    and in the tray menu ("Watch 1: something changed",
                    click to open it). "Watching" in the tray menu
                    stops a watch. Up to 3 at once, they end when you
                    quit; the interval is in Settings under Watch.
                    A watch that changes too often or whose request
                    fails pauses itself until you click Resume in the
                    tray menu. Areas you blurred with E stay blurred.
  Esc               Cancel

In the prompt bar
  Enter             Send your question, or the suggested one when the
                    bar is empty
  Esc               Close the bar without sending anything
  1                 What do you see?
  2                 Find the bug
  3                 Explain this code
  4                 Extract as table
  5                 Image to text
  6                 Compare (needs a second screenshot in the same
                    conversation)

In the annotation mode
  Ctrl+Z            Undo the last shape
  Esc               Done

Blur is destructive on purpose. Once you flatten an annotated capture,
the pixels underneath are gone, so a redacted screenshot stays redacted.


IN THE ANSWER
=============

When Claude points at places in your screenshot, it numbers them in
the text and the answer window shows the screenshot with numbered
frames around those places. Hover a number in the text to light up its
frame. "Copy with marks" puts the screenshot with the frames drawn in
on the clipboard.


WHERE YOUR DATA LIVES
=====================

History database   %APPDATA%\com.shotsense.app\shotsense.db
Capture timings    %APPDATA%\com.shotsense.app\capture-timings.log
                   (how long each capture took, newest 200 lines,
                   no images or text, never uploaded)
API key            Windows Credential Manager, entry
                   anthropic-api-key.com.shotsense.app
Clipboard mode     %TEMP%\shotsense, cleaned out after 24 hours

Screenshots and answers never leave your machine except for the request
to the Anthropic API. To remove ShotSense, switch off "Start with
Windows" in Settings, then delete the .exe, the folder in %APPDATA% and
the Credential Manager entry.


IF SOMETHING GOES WRONG
=======================

The hotkey does nothing
  Another program already owns Ctrl+Shift+S. ShotSense still starts and
  the tray icon says "ShotSense: 1 problem". Right-click it, choose
  Problems and open Settings to record a different combination.

An answer stops halfway or does not come
  The answer window keeps your screenshot and question and says in one
  sentence what went wrong. Press Enter to retry, or F to retry with
  the Fast model.

The capture shows an old or black screen
  The Windows capture API can lock up after standby or a display
  change. Quit ShotSense from the tray and start it again.

The key is rejected
  Settings has a Test button that checks the key against the API. If it
  fails, the key was revoked or has no credit on the Anthropic account.

Nothing starts at all
  ShotSense needs the Microsoft WebView2 runtime. Windows 11 ships it,
  Windows 10 sometimes does not. It is a free download from Microsoft.


REQUIREMENTS
============

Windows 10 or 11, 64-bit, with the WebView2 runtime.
An Anthropic API key with credit on it.
About 18 MB of disk space.
