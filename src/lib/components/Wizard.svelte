<script lang="ts">
    import { settingsState } from '$lib/stores/settings';
    import { toasts } from '$lib/stores/toast';
    import { IS_MAC } from '$lib/utils/platform';
    import { invoke } from '@tauri-apps/api/core';
    import { getCurrentWindow } from '@tauri-apps/api/window';
    import { openUrl } from '@tauri-apps/plugin-opener';
    import { enable } from '@tauri-apps/plugin-autostart';
    import { createEventDispatcher, onDestroy } from 'svelte';
    import {
        initialWizardState,
        canAdvance,
        nextStep,
        prevStep,
        markKeyValidated,
        markKeySkipped,
        markHotkeyConfirmed,
        WIZARD_STEPS,
        type WizardState,
    } from '$lib/wizard';

    const dispatch = createEventDispatcher();
    const CONSOLE_URL = 'https://console.anthropic.com/settings/keys';

    let state: WizardState = initialWizardState();

    // Live hotkey display from settings (Rust default or persisted custom).
    let hotkey = '';
    const unsubSettings = settingsState.subscribe(s => { hotkey = s.hotkey; });
    onDestroy(unsubSettings);

    // --- API key step ---
    let apiKeyInput = '';
    let keyStatus: 'idle' | 'saving' | 'testing' | 'valid' | 'invalid' = 'idle';

    async function saveAndTestKey() {
        if (!apiKeyInput.trim()) return;
        keyStatus = 'saving';
        try {
            await invoke('set_api_key', { key: apiKeyInput.trim() });
        } catch (err) {
            // A save failure is a keychain/store error, not a verdict on the key's
            // content — fall back to idle ("No key added yet") and surface the real
            // cause via the toast instead of claiming the key itself is invalid.
            keyStatus = 'idle';
            toasts.show(typeof err === 'string' ? err : 'Failed to save key', 'error');
            return;
        }
        // A new key is now stored, superseding any previously validated key. Until
        // the test below confirms it, treat it as unverified so a failed or aborted
        // test can't leave a stale keyValidated=true from an earlier key in place.
        state = markKeyValidated(state, false);
        keyStatus = 'testing';
        try {
            const valid = await invoke<boolean>('test_api_key');
            if (valid) {
                keyStatus = 'valid';
                apiKeyInput = '';
                state = markKeyValidated(state, true);
                settingsState.update(s => ({ ...s, hasApiKey: true }));
            } else {
                keyStatus = 'invalid';
                state = markKeyValidated(state, false);
            }
        } catch (err) {
            // API/network error — not an auth verdict, so don't mark the key invalid.
            keyStatus = 'idle';
            toasts.show(typeof err === 'string' ? err : 'Key test failed', 'error');
        }
    }

    // --- Hotkey step (live press test) ---
    // While on this step the global shortcut is unregistered so the key combo
    // reaches the WebView; pressing the current hotkey confirms it works. The
    // shortcut is re-registered on confirm, on leaving the step, and on destroy.
    let hotkeyListening = false;

    function getModifierParts(e: KeyboardEvent): string[] {
        const parts: string[] = [];
        if (e.ctrlKey) parts.push('Ctrl');
        if (e.shiftKey) parts.push('Shift');
        if (e.altKey) parts.push('Alt');
        if (e.metaKey) parts.push(IS_MAC ? 'Cmd' : 'Meta');
        return parts;
    }

    function onKeyDown(e: KeyboardEvent) {
        // Supported escape hatch: a first-run user without a key (or offline) can
        // always dismiss the wizard back to the tray instead of being stuck.
        if (e.key === 'Escape') { finish(); return; }
        if (!hotkeyListening) return;
        if (['Control', 'Shift', 'Alt', 'Meta'].includes(e.key)) return;
        const modParts = getModifierParts(e);
        if (modParts.length === 0) return;
        const keyName = e.key === ' ' ? 'Space' : (e.key.length === 1 ? e.key.toUpperCase() : e.key);
        modParts.push(keyName);
        if (modParts.join('+') === hotkey) {
            e.preventDefault();
            confirmHotkey();
        }
    }

    function confirmHotkey() {
        state = markHotkeyConfirmed(state, true);
        if (hotkeyListening) {
            hotkeyListening = false;
            invoke('update_hotkey', { shortcutStr: hotkey }).catch(() => {});
        }
    }

    async function enterStep(step: WizardState['step']) {
        if (step === 'hotkey' && !state.hotkeyConfirmed) {
            await invoke('unregister_hotkeys').catch(() => {});
            hotkeyListening = true;
        }
    }

    async function leaveStep(step: WizardState['step']) {
        if (step === 'hotkey' && hotkeyListening) {
            hotkeyListening = false;
            await invoke('update_hotkey', { shortcutStr: hotkey }).catch(() => {});
        }
    }

    // --- Autostart (final step) ---
    // Only Finish registers it. Closing the wizard early leaves autostart off,
    // which is also the default for anyone who never completes the wizard.
    let startWithOS = true;

    async function applyAutostart() {
        try {
            await enable();
        } catch (err) {
            toasts.show(typeof err === 'string' ? err : 'Could not enable start with Windows', 'error');
        }
    }

    async function goNext() {
        const from = state.step;
        const to = nextStep(state);
        if (to.step === from) return; // guard blocked the transition
        await leaveStep(from);
        await enterStep(to.step);
        state = to;
        if (to.step === 'done') {
            if (startWithOS) await applyAutostart();
            finish();
        }
    }

    async function goBack() {
        const from = state.step;
        const to = prevStep(state);
        if (to.step === from) return;
        await leaveStep(from);
        await enterStep(to.step);
        state = to;
    }

    function finish() {
        settingsState.update(s => ({ ...s, wizardCompleted: true, visible: false }));
        dispatch('finish');
    }

    onDestroy(() => {
        // Safety net: if the wizard is torn down mid-hotkey-step, restore the shortcut.
        if (hotkeyListening) invoke('update_hotkey', { shortcutStr: hotkey }).catch(() => {});
    });

    $: stepIndex = WIZARD_STEPS.indexOf(state.step);
</script>

<svelte:window on:keydown={onKeyDown} />

<div class="wizard">
    <div class="header" on:mousedown={(e) => { if (e.target instanceof HTMLButtonElement) return; getCurrentWindow().startDragging(); }}>
        <h2>Welcome to ShotSense</h2>
        <div class="header-right">
            <div class="dots">
                {#each WIZARD_STEPS as _, i}
                    <span class="dot" class:active={i === stepIndex} class:done={i < stepIndex}></span>
                {/each}
            </div>
            <button class="close-btn" title="Close — finish setup later from the tray" aria-label="Close" on:click={finish}>×</button>
        </div>
    </div>

    <div class="body">
        {#if state.step === 'welcome'}
            <section>
                <h3>Screenshot to Claude, instantly</h3>
                <p class="lead">
                    Press a hotkey, drag to select any part of your screen, and ask Claude about it —
                    answers appear in a few seconds without switching apps.
                </p>
                <ul class="feature-list">
                    <li>Capture, annotate, and blur before sending</li>
                    <li>Ask follow-up questions in the same conversation</li>
                    <li>Questions run on your own Anthropic API key</li>
                    <li>Using Claude Code? Press C to copy the screenshot path and paste it there, no key needed</li>
                </ul>
            </section>
        {:else if state.step === 'apiKey'}
            <section>
                <h3>Add your API key</h3>
                <p class="lead">
                    ShotSense uses your personal Anthropic key. A single Sonnet screenshot question
                    costs roughly 1 to 2 cents, billed directly to your Anthropic account.
                </p>
                <button class="link-btn" on:click={() => openUrl(CONSOLE_URL).catch(() => {})}>
                    Open the Anthropic Console to create a key ↗
                </button>
                <div class="key-status">
                    {#if keyStatus === 'idle'}
                        <span class="status-dot red"></span> No key added yet
                    {:else if keyStatus === 'saving'}
                        <span class="status-dot yellow"></span> Saving...
                    {:else if keyStatus === 'testing'}
                        <span class="status-dot yellow"></span> Testing key...
                    {:else if keyStatus === 'valid'}
                        <span class="status-dot green"></span> Key is valid and stored securely
                    {:else if keyStatus === 'invalid'}
                        <span class="status-dot red"></span> Key is invalid — check it and try again
                    {/if}
                </div>
                <div class="key-input-row">
                    <input
                        type="password"
                        bind:value={apiKeyInput}
                        placeholder="sk-ant-..."
                        class="input"
                        on:keydown={(e) => { if (e.key === 'Enter') saveAndTestKey(); }}
                    />
                    <button
                        class="btn primary"
                        on:click={saveAndTestKey}
                        disabled={!apiKeyInput.trim() || keyStatus === 'saving' || keyStatus === 'testing'}
                    >Save & Test</button>
                </div>
                <button
                    class="link-btn"
                    on:click={() => { state = markKeySkipped(state, true); goNext(); }}
                >
                    Skip: I only use it with Claude Code (C copies the path) →
                </button>
            </section>
        {:else if state.step === 'hotkey'}
            <section>
                <h3>Test your capture hotkey</h3>
                <p class="lead">
                    This is the shortcut that starts a capture from anywhere. Press it now to confirm
                    it works, or just continue if you trust it.
                </p>
                <div class="hotkey-display">
                    <kbd class:armed={hotkeyListening && !state.hotkeyConfirmed} class:ok={state.hotkeyConfirmed}>{hotkey}</kbd>
                    {#if state.hotkeyConfirmed}
                        <span class="hotkey-ok">✓ Hotkey works</span>
                    {:else}
                        <button class="btn secondary" on:click={confirmHotkey}>It works, continue</button>
                    {/if}
                </div>
                {#if hotkeyListening && !state.hotkeyConfirmed}
                    <p class="hotkey-hint">Press {hotkey} now. You can change it later in Settings.</p>
                {/if}
                <label class="autostart-row">
                    <input type="checkbox" bind:checked={startWithOS} />
                    <span>{IS_MAC ? 'Open ShotSense at login' : 'Start ShotSense with Windows'}</span>
                </label>
            </section>
        {/if}
    </div>

    <div class="footer">
        {#if stepIndex > 0}
            <button class="btn secondary" on:click={goBack}>Back</button>
        {:else}
            <span></span>
        {/if}
        <button class="btn primary" on:click={goNext} disabled={!canAdvance(state)}>
            {state.step === 'hotkey' ? 'Finish' : 'Next'}
        </button>
    </div>
</div>

<style>
    .wizard {
        background: var(--bg-primary);
        height: 100vh;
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

    .header-right { display: flex; align-items: center; gap: 14px; }

    .dots { display: flex; gap: 6px; }

    .close-btn {
        background: none;
        border: none;
        color: var(--text-muted);
        font-size: 20px;
        line-height: 1;
        cursor: pointer;
        padding: 0 2px;
        transition: color var(--transition);
    }

    .close-btn:hover { color: var(--text-primary); }

    .dot {
        width: 7px;
        height: 7px;
        border-radius: 50%;
        background: var(--bg-elevated);
        transition: all var(--transition);
    }

    .dot.active { background: var(--accent); box-shadow: 0 0 6px var(--accent-border); }
    .dot.done { background: var(--success); }

    .body {
        padding: 22px 18px;
        flex: 1;
        overflow-y: auto;
    }

    section h3 {
        font-size: 16px;
        font-weight: 600;
        margin: 0 0 10px;
        letter-spacing: -0.01em;
    }

    .lead {
        font-size: 13px;
        line-height: 1.55;
        color: var(--text-secondary);
        margin: 0 0 14px;
    }

    .feature-list {
        list-style: none;
        display: flex;
        flex-direction: column;
        gap: 8px;
        margin: 0;
        padding: 0;
    }

    .feature-list li {
        position: relative;
        padding-left: 20px;
        font-size: 13px;
        color: var(--text-secondary);
    }

    .feature-list li::before {
        content: '›';
        position: absolute;
        left: 4px;
        color: var(--accent);
        font-weight: 700;
    }

    .link-btn {
        background: none;
        border: none;
        color: var(--accent);
        font-family: var(--font);
        font-size: 13px;
        cursor: pointer;
        padding: 0;
        margin: 0 0 16px;
    }

    .link-btn:hover { color: var(--accent-hover); text-decoration: underline; }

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

    kbd.armed {
        border-color: var(--accent-border);
        color: var(--accent);
        animation: pulse 1.5s ease-in-out infinite;
    }

    kbd.ok { border-color: rgba(34, 197, 94, 0.4); color: var(--success); }

    @keyframes pulse {
        0%, 100% { box-shadow: 0 0 0 0 rgba(59, 130, 246, 0.3); }
        50% { box-shadow: 0 0 0 4px rgba(59, 130, 246, 0); }
    }

    .hotkey-ok { font-size: 13px; color: var(--success); font-weight: 500; }
    .hotkey-hint { font-size: 12px; color: var(--text-muted); margin: 12px 0 0; }

    .autostart-row {
        display: flex;
        align-items: center;
        gap: 10px;
        margin-top: 20px;
        font-size: 13px;
        color: var(--text-primary);
        cursor: pointer;
    }

    .autostart-row input[type="checkbox"] {
        accent-color: var(--accent);
        width: 16px;
        height: 16px;
        cursor: pointer;
    }

    .footer {
        display: flex;
        justify-content: space-between;
        align-items: center;
        padding: 14px 18px;
        border-top: 1px solid var(--border);
    }

    .btn {
        padding: 7px 16px;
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
</style>
