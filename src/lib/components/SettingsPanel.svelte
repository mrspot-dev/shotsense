<script lang="ts">
    import { settingsState } from '$lib/stores/settings';
    import { toasts } from '$lib/stores/toast';
    import { faults, watchFaults, hotkeyFault, reportFault, faultTitle } from '$lib/faults';
    import { DEFAULT_HOTKEY, IS_MAC } from '$lib/utils/platform';
    import { clampWatchMinutes, WATCH_DEFAULT_MINUTES, WATCH_MAX_MINUTES, WATCH_MIN_MINUTES } from '$lib/watch';
    import { invoke } from '@tauri-apps/api/core';
    import { getVersion } from '@tauri-apps/api/app';
    import { getCurrentWindow } from '@tauri-apps/api/window';
    import { open } from '@tauri-apps/plugin-dialog';
    import { enable, disable, isEnabled } from '@tauri-apps/plugin-autostart';
    import { createEventDispatcher, onMount, onDestroy } from 'svelte';

    const dispatch = createEventDispatcher();

    let apiKeyInput = '';
    let hasKey = false;
    let keyStatus: 'none' | 'saved' | 'testing' | 'valid' | 'invalid' = 'none';
    let hotkey = DEFAULT_HOTKEY;
    let defaultModel: 'sonnet' | 'opus' = 'sonnet';
    let screenshotPath = '';
    let autoSaveScreenshots = false;
    let watchMinutes = WATCH_DEFAULT_MINUTES;
    // Mirrors the OS registration, never a stored preference.
    let startWithOS = false;
    // Read at runtime from the bundle. A hardcoded string is the one place no
    // build step checks, so it silently drifts away from the manifests.
    let appVersion = '';
    let recording = false;
    let recordedKeys: string[] = [];
    const unsubSettings = settingsState.subscribe(state => {
        hotkey = state.hotkey;
        defaultModel = state.defaultModel;
        hasKey = state.hasApiKey;
        screenshotPath = state.screenshotPath;
        autoSaveScreenshots = state.autoSaveScreenshots;
        watchMinutes = state.watchMinutes;
    });

    onDestroy(unsubSettings);

    // A hotkey the OS refused (at start or on change) is explained here, the
    // place its tray entry sends the user to.
    $: hotkeyProblem = hotkeyFault($faults);
    const unwatchFaults = watchFaults();
    onDestroy(() => unwatchFaults.then((unlisten) => unlisten()));

    onMount(async () => {
        try {
            appVersion = await getVersion();
        } catch {
            // Show no number at all rather than one that might be wrong.
        }

        try {
            hasKey = await invoke<boolean>('has_api_key');
            keyStatus = hasKey ? 'saved' : 'none';
            settingsState.update(s => ({ ...s, hasApiKey: hasKey }));
        } catch {}

        try {
            startWithOS = await isEnabled();
        } catch {}
    });

    async function saveKey() {
        if (!apiKeyInput.trim()) return;
        try {
            await invoke('set_api_key', { key: apiKeyInput.trim() });
            hasKey = true;
            keyStatus = 'saved';
            apiKeyInput = '';
            settingsState.update(s => ({ ...s, hasApiKey: true }));
        } catch (err) {
            reportFault('key-save', faultTitle('The API key could not be saved to the system keychain', err), 'open-settings');
        }
    }

    async function deleteKey() {
        try {
            await invoke('delete_api_key');
            hasKey = false;
            keyStatus = 'none';
            settingsState.update(s => ({ ...s, hasApiKey: false }));
        } catch (err) {
            reportFault('key-delete', faultTitle('The API key could not be removed from the system keychain', err), 'open-settings');
        }
    }

    async function testKey() {
        keyStatus = 'testing';
        try {
            const valid = await invoke<boolean>('test_api_key');
            keyStatus = valid ? 'valid' : 'invalid';
        } catch (err) {
            // Not an auth verdict — API/network problem. Don't call the key invalid.
            keyStatus = hasKey ? 'saved' : 'none';
            toasts.show(typeof err === 'string' ? err : 'Key test failed', 'error');
        }
    }

    function updateModel(m: 'sonnet' | 'opus') {
        defaultModel = m;
        settingsState.update(s => ({ ...s, defaultModel: m }));
    }

    let activeModifiers = '';

    async function startRecording() {
        // Unregister global shortcuts so key combos reach the WebView
        await invoke('unregister_hotkeys').catch(() => {});
        recording = true;
        recordedKeys = [];
        activeModifiers = '';
    }

    function cancelRecording() {
        recording = false;
        activeModifiers = '';
        // Re-register the current hotkey
        invoke('update_hotkey', { shortcutStr: hotkey }).catch(console.error);
    }

    function resetHotkey() {
        const oldHotkey = hotkey;
        hotkey = DEFAULT_HOTKEY;
        settingsState.update(s => ({ ...s, hotkey: DEFAULT_HOTKEY }));
        invoke('update_hotkey', { shortcutStr: DEFAULT_HOTKEY }).catch((err) => {
            const msg = typeof err === 'string' ? err : err?.message || 'Failed to reset hotkey';
            toasts.show(msg, 'error');
            hotkey = oldHotkey;
            settingsState.update(s => ({ ...s, hotkey: oldHotkey }));
        });
    }

    function getModifierParts(e: KeyboardEvent): string[] {
        const parts: string[] = [];
        if (e.ctrlKey) parts.push('Ctrl');
        if (e.shiftKey) parts.push('Shift');
        if (e.altKey) parts.push('Alt');
        if (e.metaKey) parts.push(IS_MAC ? 'Cmd' : 'Meta');
        return parts;
    }

    function onKeyDown(e: KeyboardEvent) {
        if (!recording) {
            if (e.key === 'Escape') dispatch('close');
            return;
        }
        e.preventDefault();

        // Escape cancels recording
        if (e.key === 'Escape') {
            cancelRecording();
            return;
        }

        const modParts = getModifierParts(e);

        // Show live modifier feedback
        if (['Control', 'Shift', 'Alt', 'Meta'].includes(e.key)) {
            activeModifiers = modParts.join('+') + '+...';
            return;
        }

        // Need at least one modifier for a valid hotkey
        if (modParts.length === 0) {
            toasts.show(`Hotkey needs at least one modifier (${IS_MAC ? 'Cmd, ' : ''}Ctrl, Shift, Alt)`, 'error');
            cancelRecording();
            return;
        }

        const keyName = e.key === ' ' ? 'Space' : (e.key.length === 1 ? e.key.toUpperCase() : e.key);
        modParts.push(keyName);
        const combo = modParts.join('+');
        const oldHotkey = hotkey;
        hotkey = combo;
        recording = false;
        activeModifiers = '';
        settingsState.update(s => ({ ...s, hotkey: combo }));
        invoke('update_hotkey', { shortcutStr: combo }).catch((err) => {
            console.error('Failed to update hotkey:', err);
            const msg = typeof err === 'string' ? err : err?.message || 'Failed to update hotkey';
            toasts.show(msg, 'error');
            hotkey = oldHotkey;
            settingsState.update(s => ({ ...s, hotkey: oldHotkey }));
        });
    }

    function onKeyUp(e: KeyboardEvent) {
        if (!recording) return;
        const modParts = getModifierParts(e);
        activeModifiers = modParts.length > 0 ? modParts.join('+') + '+...' : '';
    }

    async function chooseScreenshotPath() {
        const selected = await open({ directory: true, title: 'Choose screenshot folder' });
        if (selected && typeof selected === 'string') {
            screenshotPath = selected;
            settingsState.update(s => ({ ...s, screenshotPath: selected }));
        }
    }

    // Applies to watches started from now on; running ones keep their interval.
    function updateWatchMinutes(e: Event) {
        const box = e.currentTarget as HTMLInputElement;
        watchMinutes = clampWatchMinutes(box.value);
        box.value = String(watchMinutes);
        settingsState.update(s => ({ ...s, watchMinutes }));
    }

    function toggleAutoSave() {
        autoSaveScreenshots = !autoSaveScreenshots;
        settingsState.update(s => ({ ...s, autoSaveScreenshots }));
    }

    // Re-read the registration after every change so the toggle shows what
    // the OS will actually do at the next login, even when a change failed.
    async function toggleAutostart(e: Event) {
        const box = e.currentTarget as HTMLInputElement;
        try {
            if (startWithOS) await disable();
            else await enable();
        } catch (err) {
            toasts.show(typeof err === 'string' ? err : 'Could not change the startup setting', 'error');
        }
        try {
            startWithOS = await isEnabled();
        } catch {}
        box.checked = startWithOS;
    }

    function clearScreenshotPath() {
        screenshotPath = '';
        autoSaveScreenshots = false;
        settingsState.update(s => ({ ...s, screenshotPath: '', autoSaveScreenshots: false }));
    }

    // startRecording unregisters the global shortcuts so key combos reach the
    // WebView. Leaving the panel mid-recording would strip the app of its hotkey,
    // and the panel can go away without close() ever running (the tray can switch
    // straight to History), so re-register on unmount.
    onDestroy(() => {
        if (recording) cancelRecording();
    });

    function close() {
        dispatch('close');
    }
</script>

<svelte:window on:keydown={onKeyDown} on:keyup={onKeyUp} />

<div class="settings">
    <div class="header" on:mousedown={(e) => { if (e.target instanceof HTMLButtonElement) return; getCurrentWindow().startDragging(); }}>
        <h2>Settings</h2>
        <div class="header-actions">
            <button class="header-btn" on:click={() => getCurrentWindow().minimize()} title="Minimize">─</button>
            <button class="close-btn" on:click={close} title="Close">✕</button>
        </div>
    </div>

    <div class="sections">
        <!-- API Key -->
        <section>
            <h3>API Key</h3>
            <div class="key-status">
                {#if keyStatus === 'none'}
                    <span class="status-dot red"></span> No key configured
                {:else if keyStatus === 'saved'}
                    <span class="status-dot green"></span> Key stored securely
                {:else if keyStatus === 'testing'}
                    <span class="status-dot yellow"></span> Testing...
                {:else if keyStatus === 'valid'}
                    <span class="status-dot green"></span> Key is valid
                {:else if keyStatus === 'invalid'}
                    <span class="status-dot red"></span> Key is invalid
                {/if}
            </div>
            <div class="key-input-row">
                <input
                    type="password"
                    bind:value={apiKeyInput}
                    placeholder="sk-ant-..."
                    class="input"
                />
                <button class="btn primary" on:click={saveKey} disabled={!apiKeyInput.trim()}>Save</button>
            </div>
            {#if hasKey}
                <div class="key-actions">
                    <button class="btn secondary" on:click={testKey}>Test Key</button>
                    <button class="btn danger" on:click={deleteKey}>Delete Key</button>
                </div>
            {/if}
        </section>

        <!-- Hotkey -->
        <section>
            <h3>Hotkey</h3>
            <div class="hotkey-display">
                <kbd class:recording>{recording ? (activeModifiers || 'Press keys...') : hotkey}</kbd>
                {#if recording}
                    <button class="btn danger" on:click={cancelRecording}>Cancel</button>
                {:else}
                    <button class="btn secondary" on:click={startRecording}>Change</button>
                    {#if hotkey !== DEFAULT_HOTKEY}
                        <button class="btn secondary" on:click={resetHotkey} title="Reset to {DEFAULT_HOTKEY}">Reset</button>
                    {/if}
                {/if}
            </div>
            {#if recording}
                <p class="hotkey-hint">Hold modifiers + press a key. ESC to cancel.</p>
            {:else if hotkeyProblem}
                <p class="hotkey-problem" role="alert">{hotkeyProblem.title} Choose another with Change.</p>
            {/if}
        </section>

        <!-- Default Model -->
        <section>
            <h3>Default Model</h3>
            <div class="model-options">
                <button
                    class="model-option"
                    class:active={defaultModel === 'sonnet'}
                    on:click={() => updateModel('sonnet')}
                >
                    <span class="model-icon fast">
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"><polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/></svg>
                    </span>
                    <div>
                        <div class="model-name">Fast (Sonnet)</div>
                        <div class="model-desc">Quick analysis, lower cost</div>
                    </div>
                </button>
                <button
                    class="model-option"
                    class:active={defaultModel === 'opus'}
                    on:click={() => updateModel('opus')}
                >
                    <span class="model-icon deep">
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/></svg>
                    </span>
                    <div>
                        <div class="model-name">Deep (Opus)</div>
                        <div class="model-desc">Thorough analysis, higher cost</div>
                    </div>
                </button>
            </div>
        </section>

        <!-- Screenshots -->
        <section>
            <h3>Screenshots</h3>
            <div class="screenshot-path">
                <div class="path-display">
                    <span class="path-text">{screenshotPath || 'No folder selected'}</span>
                </div>
                <div class="path-actions">
                    <button class="btn secondary" on:click={chooseScreenshotPath}>Choose Folder</button>
                    {#if screenshotPath}
                        <button class="btn danger" on:click={clearScreenshotPath} title="Clear">✕</button>
                    {/if}
                </div>
            </div>
            {#if screenshotPath}
                <label class="toggle-row">
                    <input type="checkbox" checked={autoSaveScreenshots} on:change={toggleAutoSave} />
                    <span>Auto-save screenshots on capture</span>
                </label>
            {/if}
        </section>

        <!-- Watch -->
        <section>
            <h3>Watch</h3>
            <label class="watch-row">
                <span>Check a watched region every</span>
                <input
                    type="number"
                    class="input watch-minutes"
                    min={WATCH_MIN_MINUTES}
                    max={WATCH_MAX_MINUTES}
                    value={watchMinutes}
                    on:change={updateWatchMinutes}
                />
                <span>min</span>
            </label>
            <p class="watch-hint">Select a region and press <kbd class="inline-kbd">X</kbd>. ShotSense captures it again in the background and asks Claude only when it changes. Running watches are in the tray menu.</p>
        </section>

        <!-- Startup -->
        <section>
            <h3>Startup</h3>
            <label class="toggle-row">
                <input type="checkbox" checked={startWithOS} on:change={toggleAutostart} />
                <span>{IS_MAC ? 'Open at login' : 'Start with Windows'}</span>
            </label>
        </section>

        <!-- About -->
        <section>
            <h3>About</h3>
            <p class="about-text">ShotSense{appVersion ? ` v${appVersion}` : ''}</p>
            <p class="about-text secondary">Ultrafast screenshot-to-Claude tool</p>
        </section>
    </div>
</div>

<style>
    .settings {
        background: var(--bg-primary);
        height: 100vh;
        padding: 0;
        display: flex;
        flex-direction: column;
    }

    .header {
        display: flex;
        justify-content: space-between;
        align-items: center;
        padding: 14px 18px;
        border-bottom: 1px solid var(--border);
        cursor: grab;
        user-select: none;
    }

    .header:active { cursor: grabbing; }

    .header h2 {
        font-size: 15px;
        font-weight: 600;
        margin: 0;
        letter-spacing: -0.02em;
    }

    .header-actions { display: flex; gap: 2px; }

    .header-btn, .close-btn {
        background: none;
        border: none;
        color: var(--text-muted);
        font-size: 16px;
        cursor: pointer;
        width: 28px;
        height: 28px;
        display: flex;
        align-items: center;
        justify-content: center;
        border-radius: var(--radius-sm);
        transition: all 0.15s;
    }

    .header-btn:hover { background: var(--bg-secondary); color: var(--text-primary); }
    .close-btn:hover { color: var(--error); }

    .sections {
        padding: 18px;
        display: flex;
        flex-direction: column;
        gap: 22px;
        overflow-y: auto;
        scrollbar-gutter: stable;
        flex: 1;
    }

    .sections::-webkit-scrollbar { width: 6px; }
    .sections::-webkit-scrollbar-track { background: transparent; }
    .sections::-webkit-scrollbar-thumb { background: rgba(255,255,255,0.1); border-radius: 3px; }

    section h3 {
        font-size: 11px;
        font-weight: 600;
        margin: 0 0 10px;
        color: var(--text-muted);
        text-transform: uppercase;
        letter-spacing: 0.06em;
    }

    .key-status {
        display: flex;
        align-items: center;
        gap: 8px;
        margin-bottom: 8px;
        font-size: 13px;
        color: var(--text-secondary);
    }

    .status-dot {
        width: 7px;
        height: 7px;
        border-radius: 50%;
        display: inline-block;
        flex-shrink: 0;
    }

    .status-dot.green { background: var(--success); box-shadow: 0 0 6px rgba(34, 197, 94, 0.4); }
    .status-dot.red { background: var(--error); }
    .status-dot.yellow { background: var(--warning); }

    .key-input-row { display: flex; gap: 8px; }

    .input {
        flex: 1;
        background: var(--bg-secondary);
        border: 1px solid var(--border);
        border-radius: var(--radius-sm);
        padding: 8px 12px;
        color: var(--text-primary);
        font-size: 13px;
        font-family: var(--font-mono);
        outline: none;
        transition: border-color var(--transition);
    }

    .input:focus { border-color: var(--accent-border); }

    .key-actions { display: flex; gap: 8px; margin-top: 8px; }

    .btn {
        padding: 7px 14px;
        border-radius: var(--radius-sm);
        font-family: var(--font);
        font-size: 13px;
        font-weight: 500;
        cursor: pointer;
        border: none;
        transition: all var(--transition);
    }

    .btn:active { transform: scale(0.97); }

    .btn.primary { background: var(--accent); color: white; }
    .btn.primary:hover { background: var(--accent-hover); }
    .btn.primary:disabled { opacity: 0.3; cursor: not-allowed; }

    .btn.secondary {
        background: transparent;
        color: var(--text-secondary);
        border: 1px solid var(--border);
    }

    .btn.secondary:hover { border-color: var(--border-hover); color: var(--text-primary); }

    .btn.danger {
        background: transparent;
        color: var(--error);
        border: 1px solid rgba(239, 68, 68, 0.2);
    }

    .btn.danger:hover { background: rgba(239, 68, 68, 0.08); }

    .hotkey-display { display: flex; align-items: center; gap: 12px; }

    kbd {
        background: var(--bg-secondary);
        border: 1px solid var(--border);
        border-radius: var(--radius-sm);
        padding: 7px 16px;
        font-family: var(--font-mono);
        font-size: 14px;
        font-weight: 500;
        color: var(--text-primary);
        min-width: 140px;
        text-align: center;
        transition: all var(--transition);
        letter-spacing: 0.02em;
    }

    kbd.recording {
        border-color: var(--accent-border);
        color: var(--accent);
        animation: pulse 1.5s ease-in-out infinite;
    }

    @keyframes pulse {
        0%, 100% { box-shadow: 0 0 0 0 rgba(59, 130, 246, 0.3); }
        50% { box-shadow: 0 0 0 4px rgba(59, 130, 246, 0); }
    }

    .hotkey-hint { font-size: 12px; color: var(--text-muted); margin: 8px 0 0; }
    .hotkey-problem { font-size: 12px; color: var(--error); margin: 8px 0 0; line-height: 1.4; }

    .model-options { display: flex; gap: 8px; }

    .model-option {
        flex: 1;
        display: flex;
        align-items: center;
        gap: 10px;
        padding: 12px 14px;
        background: var(--bg-secondary);
        border: 1px solid var(--border);
        border-radius: var(--radius);
        cursor: pointer;
        text-align: left;
        color: var(--text-primary);
        font-family: var(--font);
        transition: all var(--transition);
    }

    .model-option:hover { border-color: var(--border-hover); }

    .model-option.active {
        border-color: var(--accent-border);
        background: var(--accent-muted);
    }

    .model-icon {
        width: 32px;
        height: 32px;
        border-radius: 8px;
        display: flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
    }

    .model-icon :global(svg) { width: 16px; height: 16px; }

    .model-icon.fast { background: rgba(245, 158, 11, 0.12); color: var(--warning); }
    .model-icon.deep { background: var(--accent-muted); color: var(--accent); }

    .model-name { font-weight: 600; font-size: 13px; }
    .model-desc { font-size: 11px; color: var(--text-muted); margin-top: 1px; }

    .screenshot-path { display: flex; flex-direction: column; gap: 8px; }

    .path-display {
        background: var(--bg-secondary);
        border: 1px solid var(--border);
        border-radius: var(--radius-sm);
        padding: 8px 12px;
        font-size: 13px;
        font-family: var(--font-mono);
    }

    .path-text { color: var(--text-muted); word-break: break-all; }

    .path-actions { display: flex; gap: 8px; }

    .toggle-row {
        display: flex;
        align-items: center;
        gap: 10px;
        margin-top: 10px;
        font-size: 13px;
        cursor: pointer;
        color: var(--text-primary);
    }

    .toggle-row input[type="checkbox"] {
        accent-color: var(--accent);
        width: 16px;
        height: 16px;
        cursor: pointer;
    }

    .watch-row {
        display: flex;
        align-items: center;
        gap: 8px;
        font-size: 13px;
        color: var(--text-primary);
    }

    .input.watch-minutes {
        flex: none;
        width: 64px;
        padding: 6px 8px;
        text-align: center;
    }

    .watch-hint { font-size: 12px; color: var(--text-muted); margin: 8px 0 0; line-height: 1.45; }

    kbd.inline-kbd {
        min-width: 0;
        padding: 0 5px;
        font-size: 11px;
    }

    .about-text { font-size: 13px; margin: 4px 0; color: var(--text-secondary); }
    .about-text.secondary { color: var(--text-muted); font-size: 12px; }
</style>
