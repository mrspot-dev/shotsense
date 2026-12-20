<script lang="ts">
    import { promptState, type ModelChoice } from '$lib/stores/prompt';
    import { captureState } from '$lib/stores/capture';
    import { templates } from '$lib/stores/templates';
    import { getCurrentWindow } from '@tauri-apps/api/window';
    import { invoke } from '@tauri-apps/api/core';
    import { createEventDispatcher, onDestroy, onMount } from 'svelte';
    import { get } from 'svelte/store';
    import { questionToSend, suggestFromText, DEFAULT_SUGGESTION, type Suggestion } from '$lib/suggest';

    const dispatch = createEventDispatcher();

    // Report the bar's real height so the page can fit the window to it: the
    // template chips wrap, and a fixed window height cuts the bar off at the top.
    let barEl: HTMLDivElement;
    onMount(() => {
        const observer = new ResizeObserver(() => dispatch('resize', { height: barEl.offsetHeight }));
        observer.observe(barEl);
        return () => observer.disconnect();
    });

    let text = '';
    let model: ModelChoice = 'sonnet';
    let inputEl: HTMLInputElement;

    // The capture this bar asks about: shown as a thumbnail, and read locally
    // (Windows OCR, offline, free) to guess the likely question. Enter on an
    // empty bar sends that guess; typing replaces it.
    const screenshot = get(captureState).screenshot;
    // How long Enter waits for a slow OCR run before sending the default.
    const OCR_WAIT_MS = 1500;
    let suggestion: Suggestion | null = null;
    let sending = false;
    // Set once the bar is closed (Escape, Save, unmount): an Enter still
    // waiting for OCR must then not send anything.
    let closed = false;
    onDestroy(() => (closed = true));
    const suggestionReady = readScreen();

    async function readScreen(): Promise<Suggestion> {
        let result = DEFAULT_SUGGESTION;
        if (screenshot) {
            try {
                const ocr = await invoke<string>('extract_text', { screenshotBase64: screenshot });
                result = suggestFromText(ocr, navigator.language || 'en');
            } catch (err) {
                // No OCR on this machine (macOS, no language pack): the default
                // suggestion still works, so this is not a fault.
                console.debug('Suggestion OCR unavailable:', err);
            }
        }
        suggestion = result;
        return result;
    }

    function awaitSuggestion(): Promise<Suggestion> {
        return Promise.race([
            suggestionReady,
            new Promise<Suggestion>((resolve) => setTimeout(() => resolve(DEFAULT_SUGGESTION), OCR_WAIT_MS)),
        ]);
    }

    function toggleModel() {
        model = model === 'sonnet' ? 'opus' : 'sonnet';
    }

    function selectTemplate(prompt: string) {
        text = prompt;
        inputEl?.focus();
    }

    async function submit() {
        if (sending) return;
        sending = true;
        const question = await questionToSend(text, suggestion, awaitSuggestion, () => closed);
        if (question === null) return;
        promptState.set({ text: question, model, visible: false });
        dispatch('submit', { text: question, model });
    }

    async function cancel() {
        closed = true;
        promptState.set({ text: '', model: 'sonnet', visible: false });
        dispatch('cancel');
    }

    async function save() {
        closed = true;
        dispatch('save');
    }

    function onKeyDown(e: KeyboardEvent) {
        if (e.key === 'Enter' && !e.shiftKey) {
            e.preventDefault();
            submit();
        } else if (e.key === 'Escape') {
            cancel();
        } else if (e.key === 'Tab') {
            e.preventDefault();
            toggleModel();
        } else if (text === '' && ['1','2','3','4','5','6'].includes(e.key)) {
            const tmpl = templates[parseInt(e.key) - 1];
            if (tmpl) {
                e.preventDefault();
                selectTemplate(tmpl.prompt);
            }
        }
    }
</script>

<svelte:window on:keydown={onKeyDown} />

<div class="prompt-bar" bind:this={barEl}>
    <div class="input-row">
        {#if screenshot}
            <img class="thumb" src="data:image/png;base64,{screenshot}" alt="Your capture" />
        {/if}
        <input
            bind:this={inputEl}
            bind:value={text}
            placeholder={suggestion ? 'Type a question, or press Enter for the suggestion' : 'Ask about this screenshot...'}
            class="prompt-input"
            autofocus
        />
        <button class="model-toggle" on:click={toggleModel} title="Toggle model (Tab)">
            <span class="model-dot" class:deep={model === 'opus'}></span>
            {#if model === 'sonnet'}Fast{:else}Deep{/if}
        </button>
        <button class="icon-btn" on:click={save} title="Save screenshot to disk (no Claude)">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2z"/><polyline points="17 21 17 13 7 13 7 21"/><polyline points="7 3 7 8 15 8"/></svg>
        </button>
        <button class="send-btn" on:click={submit} disabled={sending} title={text.trim() ? 'Send (Enter)' : 'Send the suggestion (Enter)'}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><line x1="5" y1="12" x2="19" y2="12"/><polyline points="12 5 19 12 12 19"/></svg>
        </button>
        <button class="icon-btn close-btn" on:click={cancel} title="Close (Esc)" aria-label="Close">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>
        </button>
    </div>
    <div class="templates">
        <button
            class="suggest-btn"
            class:reading={!suggestion}
            class:dim={text.trim() !== ''}
            on:click={() => { text = ''; submit(); }}
            disabled={sending}
            title="Ask this now (Enter on an empty bar)"
        >
            <span class="enter-key">&#8629;</span>
            {#if suggestion}
                <span class="suggest-label">{suggestion.label}</span>
                {#if suggestion.reason}<span class="suggest-reason">{suggestion.reason}</span>{/if}
            {:else}
                <span class="suggest-label">Reading the screen</span>
            {/if}
        </button>
        <span class="templates-sep" aria-hidden="true"></span>
        {#each templates as tmpl}
            <button class="template-btn" on:click={() => selectTemplate(tmpl.prompt)}>
                <span class="shortcut">{tmpl.shortcut}</span>
                {tmpl.label}
            </button>
        {/each}
    </div>
</div>

<style>
    .prompt-bar {
        position: fixed;
        bottom: 0;
        left: 0;
        right: 0;
        background: var(--bg-primary);
        border-top: 1px solid var(--border);
        padding: 12px 16px;
        display: flex;
        flex-direction: column;
        gap: 10px;
    }

    .input-row {
        display: flex;
        gap: 8px;
        align-items: center;
    }

    .prompt-input {
        flex: 1;
        background: var(--bg-secondary);
        border: 1px solid var(--border);
        border-radius: var(--radius-sm);
        padding: 10px 14px;
        color: var(--text-primary);
        font-size: 14px;
        font-family: var(--font);
        outline: none;
        transition: border-color var(--transition);
    }

    .prompt-input:focus {
        border-color: var(--accent-border);
    }

    .prompt-input::placeholder {
        color: var(--text-muted);
    }

    .model-toggle {
        display: flex;
        align-items: center;
        gap: 6px;
        background: var(--bg-secondary);
        border: 1px solid var(--border);
        border-radius: var(--radius-sm);
        padding: 8px 12px;
        color: var(--text-secondary);
        font-family: var(--font);
        font-size: 13px;
        font-weight: 500;
        cursor: pointer;
        transition: all var(--transition);
        white-space: nowrap;
    }

    .model-toggle:hover {
        border-color: var(--accent-border);
        color: var(--text-primary);
    }

    .model-dot {
        width: 7px;
        height: 7px;
        border-radius: 50%;
        background: var(--warning);
        flex-shrink: 0;
        transition: background var(--transition);
    }

    .model-dot.deep {
        background: var(--accent);
    }

    .icon-btn {
        display: flex;
        align-items: center;
        justify-content: center;
        width: 36px;
        height: 36px;
        border-radius: var(--radius-sm);
        border: 1px solid var(--border);
        background: transparent;
        color: var(--text-secondary);
        cursor: pointer;
        transition: all var(--transition);
        flex-shrink: 0;
    }

    .icon-btn:hover {
        background: var(--bg-secondary);
        border-color: var(--border-hover);
        color: var(--text-primary);
    }

    .icon-btn :global(svg) { width: 16px; height: 16px; }

    .close-btn:hover { color: var(--error); }

    .send-btn {
        display: flex;
        align-items: center;
        justify-content: center;
        width: 36px;
        height: 36px;
        border-radius: var(--radius-sm);
        border: none;
        background: var(--accent);
        color: white;
        cursor: pointer;
        transition: all var(--transition);
        flex-shrink: 0;
    }

    .send-btn:hover:not(:disabled) {
        background: var(--accent-hover);
        transform: translateY(-1px);
    }

    .send-btn:active:not(:disabled) { transform: scale(0.96); }

    .send-btn:disabled {
        opacity: 0.3;
        cursor: not-allowed;
    }

    .send-btn :global(svg) { width: 16px; height: 16px; }

    .templates {
        display: flex;
        gap: 6px;
        flex-wrap: wrap;
    }

    .template-btn {
        display: flex;
        align-items: center;
        gap: 5px;
        padding: 5px 10px;
        background: transparent;
        border: 1px solid var(--border);
        border-radius: var(--radius-sm);
        color: var(--text-muted);
        font-family: var(--font);
        font-size: 12px;
        cursor: pointer;
        transition: all var(--transition);
    }

    .template-btn:hover {
        border-color: var(--border-hover);
        color: var(--text-secondary);
    }

    .thumb {
        width: 64px;
        height: 38px;
        object-fit: cover;
        object-position: top left;
        border-radius: var(--radius-sm);
        border: 1px solid var(--border-hover);
        background: var(--bg-secondary);
        flex-shrink: 0;
    }

    .suggest-btn {
        display: flex;
        align-items: center;
        gap: 7px;
        padding: 5px 10px 5px 6px;
        background: var(--accent-muted);
        border: 1px solid var(--accent-border);
        border-radius: var(--radius-sm);
        color: var(--text-primary);
        font-family: var(--font);
        font-size: 12px;
        font-weight: 500;
        cursor: pointer;
        transition: all var(--transition);
    }

    .suggest-btn:hover:not(:disabled) {
        border-color: var(--accent);
    }

    .suggest-btn.dim {
        opacity: 0.45;
    }

    .suggest-btn.reading {
        color: var(--text-secondary);
        background: linear-gradient(90deg, var(--accent-muted) 0%, rgba(59, 130, 246, 0.24) 50%, var(--accent-muted) 100%);
        background-size: 200% 100%;
        animation: shimmer 1.2s linear infinite;
    }

    @media (prefers-reduced-motion: reduce) {
        .suggest-btn.reading { animation: none; }
    }

    @keyframes shimmer {
        from { background-position: 100% 0; }
        to { background-position: -100% 0; }
    }

    .enter-key {
        font-family: var(--font-mono);
        font-size: 11px;
        line-height: 1;
        padding: 2px 5px;
        background: var(--accent);
        color: white;
        border-radius: 3px;
    }

    .suggest-reason {
        color: var(--text-muted);
        font-weight: 400;
    }

    .suggest-reason::before {
        content: '·';
        margin-right: 6px;
    }

    .templates-sep {
        width: 1px;
        align-self: stretch;
        background: var(--border);
        margin: 2px 2px;
    }

    .shortcut {
        font-family: var(--font-mono);
        font-size: 10px;
        padding: 1px 5px;
        background: var(--bg-secondary);
        border-radius: 3px;
        color: var(--text-muted);
    }
</style>
