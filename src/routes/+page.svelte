<script lang="ts">
    import { onMount, onDestroy } from 'svelte';
    import { get } from 'svelte/store';
    import { listen } from '@tauri-apps/api/event';
    import type { UnlistenFn } from '@tauri-apps/api/event';
    import { getCurrentWindow } from '@tauri-apps/api/window';
    import { invoke } from '@tauri-apps/api/core';
    import CaptureOverlay from '$lib/components/CaptureOverlay.svelte';
    import PromptBar from '$lib/components/PromptBar.svelte';
    import ResponseOverlay from '$lib/components/ResponseOverlay.svelte';
    import SettingsPanel from '$lib/components/SettingsPanel.svelte';
    import HistoryPanel from '$lib/components/HistoryPanel.svelte';
    import Wizard from '$lib/components/Wizard.svelte';
    import Toast from '$lib/components/Toast.svelte';
    import LoadingOverlay from '$lib/components/LoadingOverlay.svelte';
    import { captureState, resetCapture } from '$lib/stores/capture';
    import { DEFAULT_HOTKEY } from '$lib/utils/platform';
    import { responseState, resetResponse, sendConversation, failRequest, cancelActiveRequest } from '$lib/stores/response';
    import { lastImage, nextRequestId, type RequestFailure } from '$lib/checkpoint';
    import { fitConversation, resizePng } from '$lib/vision';
    import {
        runWatchRequest,
        keepResult,
        watchStartedNotice,
        watchResultNotice,
        type WatchChange,
        type WatchResult,
    } from '$lib/watch';
    import { COMPARE_PROMPT, COMPARE_LATEST_PROMPT } from '$lib/stores/templates';
    import {
        createUserTurn,
        appendUserTurn,
        appendAssistantTurn,
        serializeConversation,
        restoreConversation,
        firstImage,
        type ConversationMessage,
    } from '$lib/conversation';
    import { parseReceipt } from '$lib/receipt';
    import { splitMarks } from '$lib/marks';
    import { settingsState } from '$lib/stores/settings';
    import { toasts } from '$lib/stores/toast';
    import { reportFault, faultTitle } from '$lib/faults';
    import {
        captureGuard,
        triggerFrom,
        logCaptureTiming,
        timeoutTarget,
        CAPTURE_SLOW_TITLE,
        type CaptureAttempt,
    } from '$lib/captureGuard';

    async function createThumbnail(base64: string, maxWidth = 200): Promise<string> {
        return new Promise((resolve) => {
            const img = new Image();
            img.onload = () => {
                const scale = maxWidth / img.width;
                const canvas = document.createElement('canvas');
                canvas.width = maxWidth;
                canvas.height = img.height * scale;
                const ctx = canvas.getContext('2d')!;
                ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
                resolve(canvas.toDataURL('image/jpeg', 0.7).split(',')[1]);
            };
            img.src = `data:image/png;base64,${base64}`;
        });
    }

    type AppMode = 'idle' | 'capturing' | 'prompting' | 'loading' | 'responding' | 'settings' | 'history' | 'wizard';
    let mode: AppMode = 'idle';
    let currentScreenshot: string | null = null;
    let currentPrompt: string = '';
    // History row id of the active conversation (set once saved / resumed), so
    // follow-up turns update the same entry instead of inserting a new one.
    let currentCaptureId: number | null = null;
    // In-flight initial save_capture promise, resolving to the new row id. A fast
    // follow-up can complete before this resolves (currentCaptureId still null);
    // chaining its persist onto this promise keeps that turn from being dropped.
    let pendingCaptureSave: Promise<number> | null = null;
    // Set when the "+ Screenshot" action in the response overlay starts a capture:
    // the resulting prompt submit appends to the live conversation instead of
    // starting a fresh one.
    let pendingAppend = false;

    // Cleanup tracking
    let unlistenFns: UnlistenFn[] = [];
    let unsubscribeFns: (() => void)[] = [];

    // Watch capture state for screenshot completion
    const unsubCapture = captureState.subscribe(state => {
        if (state.screenshot && mode === 'capturing') {
            currentScreenshot = state.screenshot;
            if (state.compareWith) {
                // D (Diff): no prompt bar, the Compare question goes out directly.
                const append = pendingAppend;
                pendingAppend = false;
                const model = append ? get(responseState).model : get(settingsState).defaultModel;
                const compareWith = state.compareWith;
                mode = 'loading';
                const prompt = append ? COMPARE_LATEST_PROMPT : COMPARE_PROMPT;
                leaveFullscreen().then(() => ask(prompt, model, append, compareWith));
            } else {
                mode = 'prompting';
                showPromptBar();
            }

            // Auto-copy screenshot to clipboard for Ctrl+V / Cmd+V pasting
            invoke('copy_to_clipboard', { screenshotBase64: state.screenshot })
                .then(() => toasts.show('Screenshot copied to clipboard', 'success'))
                .catch((err: unknown) => console.error('Clipboard copy failed:', err));
        }
        if (state.active && mode !== 'capturing') {
            mode = 'capturing';
        }
        // Capture cancelled/failed (Escape, or S/C save-to-disk/clipboard exits in
        // CaptureOverlay). A backed-out "+ Screenshot" append returns to the live
        // conversation; a fresh capture drops to idle.
        if (!state.active && !state.screenshot && mode === 'capturing') {
            // Cancelled before the freeze frame: nothing left to time out.
            const token = captureGuard.currentToken();
            if (token !== null) captureGuard.finish(token);
            if (pendingAppend) {
                returnToConversation();
            } else {
                mode = 'idle';
            }
        }
    });
    unsubscribeFns.push(unsubCapture);

    // Watch response state
    const unsubResponse = responseState.subscribe(state => {
        if (!state.visible && mode === 'responding') {
            mode = 'idle';
            hideWindow();
        }
    });
    unsubscribeFns.push(unsubResponse);

    // Last height the prompt bar reported; the bar mounts only after
    // showPromptBar() ran, so this starts as a guess and is corrected below.
    let promptBarHeight = 120;

    async function handlePromptResize(e: CustomEvent<{ height: number }>) {
        if (!e.detail.height) return;
        promptBarHeight = Math.ceil(e.detail.height);
        if (mode !== 'prompting') return;
        await getCurrentWindow().setSize(new (await import('@tauri-apps/api/dpi')).LogicalSize(700, promptBarHeight));
    }

    async function showPromptBar() {
        const win = getCurrentWindow();
        await win.setSimpleFullscreen(false);
        await win.setAlwaysOnTop(false);
        await win.setSkipTaskbar(false);
        await win.setSize(new (await import('@tauri-apps/api/dpi')).LogicalSize(700, promptBarHeight));
        await win.center();
        await win.show();
        await win.setFocus();
    }

    async function showPanel() {
        const win = getCurrentWindow();
        await win.setSimpleFullscreen(false);
        await win.setAlwaysOnTop(false);
        await win.setSkipTaskbar(false);
        await win.setSize(new (await import('@tauri-apps/api/dpi')).LogicalSize(500, 750));
        await win.center();
        await win.show();
        await win.setFocus();
    }

    // Hidden first, so the frozen fullscreen frame does not flash at the new
    // size; ask() shows the window again as the response overlay.
    async function leaveFullscreen() {
        const win = getCurrentWindow();
        await win.hide();
        await win.setSimpleFullscreen(false);
        await win.setAlwaysOnTop(false);
    }

    async function hideWindow() {
        const win = getCurrentWindow();
        await win.setSkipTaskbar(true);
        await win.hide();
    }

    async function handleSubmit(e: CustomEvent<{ text: string; model: string }>) {
        const { text, model } = e.detail;
        const append = pendingAppend;
        pendingAppend = false;
        await ask(text, model, append, null);
    }

    // Sends `currentScreenshot` with `text`, as a fresh conversation or (append)
    // as the next turn of the live one. `compareWith` is the earlier screenshot
    // of a Diff: it goes first in a fresh conversation; when appending it is
    // already the conversation's own last image.
    async function ask(text: string, model: string, append: boolean, compareWith: string | null) {
        currentPrompt = text;

        // Check API key first
        try {
            const hasKey = await invoke<boolean>('has_api_key');
            if (!hasKey) {
                toasts.show('No API key configured. Opening Settings...', 'error');
                mode = 'settings';
                settingsState.update(s => ({ ...s, visible: true }));
                await showPanel();
                return;
            }
        } catch {
            // Keychain unreadable: send anyway. The request fails with the
            // keychain cause on the checkpoint card, where Retry is one click.
        }

        mode = 'loading';

        // Show response overlay window
        const respState = get(responseState);
        const win = getCurrentWindow();
        await win.setSkipTaskbar(false);
        await win.setSize(
            new (await import('@tauri-apps/api/dpi')).LogicalSize(respState.size.width, respState.size.height)
        );
        if (respState.position.x !== -1) {
            await win.setPosition(
                new (await import('@tauri-apps/api/dpi')).PhysicalPosition(respState.position.x, respState.position.y)
            );
        } else {
            await win.center();
        }
        await win.show();
        // The Diff path comes from a hidden window, not the focused prompt bar.
        await win.setFocus();

        if (append) {
            // Multi-screenshot: append the new capture as a user turn onto the live
            // conversation and continue it. The history-row link (currentCaptureId /
            // pendingCaptureSave) is preserved so response-done updates the same row.
            const messages = appendUserTurn(respState.conversationMessages, text, currentScreenshot);
            responseState.update(s => ({
                ...s,
                visible: true,
                // Keep the Save-screenshot target on the original (first) screenshot,
                // matching the History-resume path (firstImage) for the same conversation.
                screenshot: firstImage(messages),
            }));
            mode = 'responding';
            await sendConversation(messages, model);
            return;
        }

        // Start streaming — seed the conversation with the user turn so the
        // overlay can render it immediately as a bubble. Failures end on the
        // checkpoint card in the overlay (sendConversation / response-error).
        currentCaptureId = null;
        pendingCaptureSave = null;
        responseState.update(s => ({
            ...s,
            visible: true,
            screenshot: currentScreenshot,
        }));
        mode = 'responding';
        const images = compareWith ? [compareWith, currentScreenshot] : currentScreenshot;
        await sendConversation([createUserTurn(text, images)], model);
    }

    async function handleSave() {
        if (!currentScreenshot) return;

        try {
            const settings = get(settingsState);
            const dirPath = settings.screenshotPath || '';
            const savedPath = await invoke<string>('save_screenshot', {
                screenshotBase64: currentScreenshot,
                dirPath,
            });
            const filename = (savedPath as string).split(/[/\\]/).pop();
            toasts.show(`Saved: ${filename}`, 'success');
        } catch (err) {
            toasts.show(`Save failed: ${err}`, 'error');
        }

        const append = pendingAppend;
        resetCapture();
        if (append) {
            // A "+ Screenshot" append saved to disk instead of asking — return to
            // the conversation rather than dropping it.
            await returnToConversation();
            return;
        }
        mode = 'idle';
        await hideWindow();
    }

    async function handleCancel() {
        const append = pendingAppend;
        resetCapture();
        if (append) {
            // Cancelling a "+ Screenshot" append returns to the conversation.
            await returnToConversation();
            return;
        }
        mode = 'idle';
        await hideWindow();
    }

    // Return to the live conversation after a "+ Screenshot" append capture is
    // backed out (Escape / Cancel / S / C) instead of dropping to idle and losing
    // the still-visible response overlay. The captureState watcher issues this
    // fire-and-forget: its first side effect is the awaited dpi import, so the
    // window is re-shown only after CaptureOverlay.cleanupCapture's hide() runs.
    async function returnToConversation() {
        pendingAppend = false;
        mode = 'responding';
        const respState = get(responseState);
        const win = getCurrentWindow();
        const dpi = await import('@tauri-apps/api/dpi');
        await win.setSimpleFullscreen(false);
        await win.setAlwaysOnTop(false);
        await win.setSkipTaskbar(false);
        await win.setSize(new dpi.LogicalSize(respState.size.width, respState.size.height));
        if (respState.position.x !== -1) {
            await win.setPosition(new dpi.PhysicalPosition(respState.position.x, respState.position.y));
        } else {
            await win.center();
        }
        await win.show();
        await win.setFocus();
    }

    function handleClosePanel() {
        mode = 'idle';
        hideWindow();
    }

    function handleWizardFinish() {
        mode = 'idle';
        hideWindow();
    }

    // A history write that fails leaves the conversation on screen but not
    // in History; without this it only reached the console.
    function historySaveFailed(err: unknown) {
        reportFault('history-save', faultTitle('This answer could not be saved to History', err), 'open-history');
    }

    // The main window is hidden while idle, so a toast alone would never be
    // seen: show a small window with the notice for a few seconds.
    async function flashNotice(message: string) {
        toasts.show(message, 'info');
        await showNoticeWindow();
    }

    // Shows the hidden main window briefly so its toast can be seen.
    async function showNoticeWindow() {
        if (mode !== 'idle') return;
        const win = getCurrentWindow();
        const dpi = await import('@tauri-apps/api/dpi');
        await win.setSkipTaskbar(false);
        await win.setSize(new dpi.LogicalSize(420, 80));
        await win.center();
        await win.show();
        setTimeout(async () => {
            // A capture or panel opened meanwhile owns the window now.
            if (mode === 'idle') await hideWindow();
        }, 3000);
    }

    // The capture showed no freeze frame within 8 s (captureGuard). Back to a
    // clean state: the conversation for "+ Screenshot", else idle with the
    // window hidden. The overlay drops whatever the capture still delivers.
    async function captureTimedOut(attempt: CaptureAttempt) {
        logCaptureTiming(attempt, 'timeout');
        const target = timeoutTarget(mode, pendingAppend);
        if (!target) return;
        // Set the mode first so the reset below is not read as a cancel.
        if (target === 'conversation') returnToConversation();
        else mode = 'idle';
        resetCapture();
        if (target === 'idle') {
            await leaveFullscreen().catch(() => {});
            await hideWindow().catch(() => {});
        }
        await reportFault('capture-slow', CAPTURE_SLOW_TITLE, 'capture-again');
        if (target === 'idle') await showNoticeWindow().catch(() => {});
    }

    async function resumeConversation(id: number, model: string) {
        let messages: ConversationMessage[] = [];
        try {
            const json = await invoke<string | null>('get_conversation', { id });
            messages = restoreConversation(json);
        } catch (err) {
            console.error('Failed to load conversation:', err);
        }
        if (messages.length === 0) {
            toasts.show('No saved conversation for this capture', 'error');
            return;
        }

        // Reset per-capture context; follow-ups will update this history row.
        currentCaptureId = id;
        pendingCaptureSave = null;
        currentScreenshot = null;
        currentPrompt = '';

        resetResponse();
        responseState.update(s => ({
            ...s,
            visible: true,
            streaming: false,
            error: null,
            model,
            screenshot: firstImage(messages),
            currentTurnText: '',
            conversationMessages: messages,
        }));
        mode = 'responding';
        await showResponseWindow();
    }

    // Size and show the response window (mirrors handleSubmit).
    async function showResponseWindow() {
        const respState = get(responseState);
        const win = getCurrentWindow();
        const dpi = await import('@tauri-apps/api/dpi');
        await win.setSimpleFullscreen(false);
        await win.setAlwaysOnTop(false);
        await win.setSkipTaskbar(false);
        await win.setSize(new dpi.LogicalSize(respState.size.width, respState.size.height));
        if (respState.position.x !== -1) {
            await win.setPosition(new dpi.PhysicalPosition(respState.position.x, respState.position.y));
        } else {
            await win.center();
        }
        await win.show();
        await win.setFocus();
    }

    // Finished watch requests the tray can still open (watch.ts).
    let watchResults: WatchResult[] = [];

    // A real change in a watched region: ask Claude in the background. The
    // window is not touched; the tray gets the notice (watch_settled). A
    // failure pauses the watch in Rust until Open or Resume in the tray.
    async function askForWatch(change: WatchChange) {
        const result = await runWatchRequest(change, {
            invoke,
            listen,
            fit: (messages) => fitConversation(messages, resizePng),
            thumbnail: (b64) => createThumbnail(b64),
            nextRequestId,
            model: get(settingsState).defaultModel,
        });
        watchResults = keepResult(watchResults, result);
        if (result.saveError) historySaveFailed(result.saveError);
        let announced = false;
        try {
            announced = await invoke<boolean>('watch_settled', {
                watchId: change.watchId,
                outcome: { ok: !result.failure, token: result.token, captureId: result.captureId },
            });
        } catch (err) {
            console.error('Could not report the watch result to the tray:', err);
        }
        if (announced) flashNotice(watchResultNotice(change.watchId, result.failure !== null));
    }

    // "Open" on a tray notice: the conversation, or its checkpoint card with
    // Retry when asking Claude failed.
    async function openWatchResult(token: number, captureId: number | null) {
        if (mode === 'capturing' || mode === 'prompting' || mode === 'loading') {
            toasts.show(captureId !== null ? 'Finish this capture first. The watch answer is in History.' : 'Finish this capture first.', 'error');
            return;
        }
        const entry = watchResults.find(r => r.token === token);
        if (!entry) {
            if (captureId !== null) await resumeConversation(captureId, get(settingsState).defaultModel);
            else toasts.show('This watch result is no longer available', 'error');
            return;
        }
        cancelActiveRequest();
        // A retried failure ends like a fresh capture: response-done saves it.
        currentCaptureId = entry.captureId;
        pendingCaptureSave = null;
        currentScreenshot = entry.after;
        currentPrompt = entry.prompt;
        resetResponse();
        responseState.update(s => ({
            ...s,
            visible: true,
            streaming: false,
            error: entry.failure,
            model: entry.model,
            screenshot: firstImage(entry.messages),
            currentTurnText: '',
            conversationMessages: entry.messages,
        }));
        mode = 'responding';
        await showResponseWindow();
    }

    onMount(async () => {
        // Re-apply persisted custom hotkey — the Rust side always registers
        // the platform default at startup and knows nothing about settings.
        // A taken combination is reported to the tray by update_hotkey itself.
        const persistedHotkey = get(settingsState).hotkey;
        if (persistedHotkey && persistedHotkey !== DEFAULT_HOTKEY) {
            invoke('update_hotkey', { shortcutStr: persistedHotkey }).catch(console.error);
        }

        // A second start exits and hands over to this instance.
        unlistenFns.push(await listen('already-running', () => {
            flashNotice('ShotSense is already running in the tray.');
        }));

        // Check for first-run (no API key). Show the onboarding wizard the first
        // time. Once the wizard is completed, a missing key is a valid choice
        // (keyless use with Claude Code via C): stay in the tray, and only a
        // question sent with Enter opens Settings (see ask()).
        try {
            const hasKey = await invoke<boolean>('has_api_key');
            if (!hasKey && !get(settingsState).wizardCompleted) {
                mode = 'wizard';
                settingsState.update(s => ({ ...s, visible: true, hasApiKey: false }));
                await showPanel();
            }
        } catch {}

        // Capture trigger — CaptureOverlay handles its own window management
        unlistenFns.push(await listen('trigger-capture', async (event) => {
            if (mode !== 'idle') {
                // A capture stuck without its freeze frame must not swallow
                // the hotkey: reset now. Any other mode ignores it as before.
                if (mode === 'capturing') captureGuard.expireIfStuck();
                return;
            }

            resetCapture();
            resetResponse();
            currentCaptureId = null;
            pendingCaptureSave = null;
            pendingAppend = false;
            captureGuard.start(triggerFrom(event.payload), captureTimedOut);
            captureState.update(s => ({ ...s, active: true }));
            mode = 'capturing';
        }));

        // "+ Screenshot" from the response overlay: start a capture that appends
        // to the running conversation. Unlike trigger-capture this keeps the
        // conversation state and history-row link intact; only handleSubmit differs.
        unlistenFns.push(await listen('trigger-capture-append', async () => {
            if (mode !== 'responding') return;
            if (get(responseState).streaming) return;
            pendingAppend = true;
            // Hide the overlay window before capturing so it is not in its own shot.
            await hideWindow();
            resetCapture();
            captureGuard.start('append', captureTimedOut);
            // D in this capture compares with the conversation's own latest shot.
            const compareBase = lastImage(get(responseState).conversationMessages);
            captureState.update(s => ({ ...s, active: true, compareBase }));
            mode = 'capturing';
        }));

        // Response streaming events
        // Every stream event carries the request id; events of a closed,
        // cancelled or superseded request are dropped.
        unlistenFns.push(await listen<{ requestId: number; text: string }>('response-chunk', (event) => {
            // Only process chunks when actively streaming
            if (mode !== 'loading' && mode !== 'responding') return;
            const { requestId, text } = event.payload;
            responseState.update(s => s.requestId !== requestId ? s : {
                ...s,
                currentTurnText: s.currentTurnText + text,
            });
        }));

        // Rust sends response-done only after message_stop, so the buffer
        // holds a complete answer here. The receipt (answering model, tokens,
        // estimated cost) is stored on the turn and shown under it.
        unlistenFns.push(await listen<{ requestId: number; receipt?: unknown }>('response-done', (event) => {
            const resp = get(responseState);
            if (mode !== 'responding' || resp.requestId !== event.payload.requestId) return;
            // The turn keeps the clean answer; the places Claude pointed at
            // (its ```marks block) are stored beside it, like the receipt.
            const { text: assistantText, marks } = splitMarks(resp.currentTurnText);

            // Flush the streaming buffer into a completed assistant turn.
            const messages = appendAssistantTurn(
                resp.conversationMessages,
                assistantText,
                parseReceipt(event.payload.receipt),
                marks,
            );
            responseState.update(s => ({
                ...s,
                requestId: null,
                streaming: false,
                currentTurnText: '',
                conversationMessages: messages,
            }));

            const conversationJson = serializeConversation(messages);

            if (currentCaptureId === null && currentScreenshot && currentPrompt && assistantText && messages.length === 2) {
                // First exchange — insert a new history row carrying the full
                // conversation JSON and remember its id for follow-up updates.
                pendingCaptureSave = createThumbnail(currentScreenshot).then(thumb => {
                    return invoke<number>('save_capture', {
                        screenshotThumb: thumb,
                        prompt: currentPrompt,
                        response: assistantText,
                        // The model that answered: "Retry with Fast" may have switched it.
                        model: resp.model,
                        conversation: conversationJson,
                    });
                }).then((id) => {
                    currentCaptureId = id;
                    toasts.show('Capture saved to history', 'success');
                    return id;
                });
                pendingCaptureSave.catch(historySaveFailed);

                // Auto-save screenshot to disk if enabled
                const settings = get(settingsState);
                if (settings.autoSaveScreenshots && settings.screenshotPath) {
                    invoke('save_screenshot', {
                        screenshotBase64: currentScreenshot,
                        dirPath: settings.screenshotPath,
                    }).then((path: unknown) => {
                        const filename = (path as string).split(/[/\\]/).pop();
                        toasts.show(`Screenshot saved: ${filename}`, 'success');
                    }).catch(console.error);
                }
            } else if (assistantText) {
                // Follow-up turn (live or resumed) — persist the grown conversation.
                if (currentCaptureId !== null) {
                    invoke('update_capture_conversation', {
                        id: currentCaptureId,
                        conversation: conversationJson,
                    }).catch(historySaveFailed);
                } else if (pendingCaptureSave) {
                    // A fast follow-up finished before the initial save resolved;
                    // wait for the row id so this turn isn't dropped from history.
                    pendingCaptureSave.then((id) =>
                        invoke('update_capture_conversation', {
                            id,
                            conversation: conversationJson,
                        })
                    ).catch(historySaveFailed);
                }
            }
        }));

        // Shown as the checkpoint card in the response overlay (no toast:
        // the card already says why and offers Retry).
        unlistenFns.push(await listen<{ requestId: number } & RequestFailure>('response-error', (event) => {
            const { requestId, code, message } = event.payload;
            failRequest(requestId, { code, message });
        }));

        // Tray menu events
        unlistenFns.push(await listen('open-settings', async () => {
            mode = 'settings';
            settingsState.update(s => ({ ...s, visible: true }));
            await showPanel();
        }));

        unlistenFns.push(await listen('open-history', async () => {
            mode = 'history';
            await showPanel();
        }));

        // Resume a stored conversation from the history panel. The panel emits
        // only the record id + model; the full conversation is fetched from the
        // backend here (kept out of the event payload since it may be large).
        unlistenFns.push(await listen<{ id: number; model: string }>('resume-conversation', (event) =>
            resumeConversation(event.payload.id, event.payload.model)
        ));

        // Watch (X in the overlay): the pair arrives only after a real change.
        unlistenFns.push(await listen<{ id: number; intervalMinutes: number }>('watch-started', (event) => {
            flashNotice(watchStartedNotice(event.payload.intervalMinutes));
        }));
        unlistenFns.push(await listen<WatchChange>('watch-changed', (event) => {
            askForWatch(event.payload);
        }));
        unlistenFns.push(await listen<{ token: number; captureId: number | null }>('watch-open', (event) => {
            openWatchResult(event.payload.token, event.payload.captureId);
        }));
    });

    onDestroy(() => {
        unlistenFns.forEach(fn => fn());
        unsubscribeFns.forEach(fn => fn());
    });
</script>

{#if mode === 'capturing'}
    <CaptureOverlay />
{:else if mode === 'prompting'}
    <PromptBar on:submit={handleSubmit} on:save={handleSave} on:cancel={handleCancel} on:resize={handlePromptResize} />
{:else if mode === 'loading'}
    <LoadingOverlay />
{:else if mode === 'responding'}
    <ResponseOverlay />
{:else if mode === 'settings'}
    <SettingsPanel on:close={handleClosePanel} />
{:else if mode === 'history'}
    <HistoryPanel on:close={handleClosePanel} />
{:else if mode === 'wizard'}
    <Wizard on:finish={handleWizardFinish} />
{/if}

<!-- Toast notifications always visible -->
<Toast />
