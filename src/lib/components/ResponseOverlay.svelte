<script lang="ts">
    import { responseState, sendConversation, cancelActiveRequest } from '$lib/stores/response';
    import {
        appendUserTurn,
        turnText,
        turnHasImage,
        turnImageCount,
        type ConversationMessage,
    } from '$lib/conversation';
    import {
        canRetryWithFast,
        checkpointShortcut,
        failureNeedsSettings,
        lastImage,
        retryMessages,
        type RequestFailure,
    } from '$lib/checkpoint';
    import { settingsState } from '$lib/stores/settings';
    import { toasts } from '$lib/stores/toast';
    import { onMount, onDestroy, tick } from 'svelte';
    import { get } from 'svelte/store';
    import { invoke } from '@tauri-apps/api/core';
    import { emit } from '@tauri-apps/api/event';
    import { getCurrentWindow } from '@tauri-apps/api/window';
    import { openUrl } from '@tauri-apps/plugin-opener';
    import { isSafeExternalUrl } from '$lib/utils/url';
    import { codeBlockHtml, wrapTables, copyFromChip, rawHtmlAsText, externalLinks } from '$lib/pasteReady';
    import { formatReceipt, receiptDetail } from '$lib/receipt';
    import { conversationImages, linkMarkRefs, turnShots, visibleWhileStreaming } from '$lib/marks';
    import { createFollow, questionAdded } from '$lib/scrollFollow';
    import MarkedShot from './MarkedShot.svelte';
    import { marked } from 'marked';
    import hljs from 'highlight.js';
    import DOMPurify from 'dompurify';

    let conversationMessages: ConversationMessage[] = [];
    let currentTurnText = '';
    let streaming = false;
    let error: RequestFailure | null = null;
    let model = 'sonnet';
    let position = { x: -1, y: -1 };
    let size = { width: 520, height: 400 };
    let containerEl: HTMLDivElement;
    let contentEl: HTMLDivElement;
    let followUpText = '';
    let followUpInputEl: HTMLInputElement;

    // Resize state
    let resizing = false;
    let resizeStartX = 0;
    let resizeStartY = 0;
    let resizeStartW = 0;
    let resizeStartH = 0;

    const unsubResponseState = responseState.subscribe(state => {
        // Only reassign when the reference actually changes so completed-turn
        // markdown is not re-parsed on every streamed chunk.
        if (conversationMessages !== state.conversationMessages) {
            conversationMessages = state.conversationMessages;
        }
        currentTurnText = state.currentTurnText;
        streaming = state.streaming;
        error = state.error;
        model = state.model;
        position = state.position;
        size = state.size;
    });

    onDestroy(unsubResponseState);

    // Configure marked for syntax highlighting
    const renderer = new marked.Renderer();
    renderer.code = function({ text: code, lang }: { text: string; lang?: string }) {
        const language = lang && hljs.getLanguage(lang) ? lang : undefined;
        if (language) return codeBlockHtml(hljs.highlight(code, { language }).value, language);
        const auto = hljs.highlightAuto(code);
        return codeBlockHtml(auto.value, auto.language);
    };
    marked.setOptions({ renderer, breaks: true });
    marked.use(rawHtmlAsText, externalLinks);

    function renderMarkdown(src: string): string {
        return src
            ? DOMPurify.sanitize(wrapTables(marked.parse(src) as string), { ADD_ATTR: ['class', 'title'] })
            : '';
    }

    // Completed turns as renderable bubbles. Assistant markdown is parsed here so
    // it is only recomputed when a turn is added, not on every streamed chunk.
    // Places Claude pointed at come as `shots` (screenshot + its boxes); each
    // ① with a box becomes a focusable span that lights the box up.
    $: renderedTurns = conversationMessages.map((m, i) => {
        const shots = m.role === 'assistant' ? turnShots(conversationMessages, i) : [];
        return {
            role: m.role,
            hasImage: turnHasImage(m),
            images: turnImageCount(m),
            text: turnText(m),
            // linkMarkRefs rewrites already-sanitized HTML with a regex, so the
            // result goes through DOMPurify again: the answer text can carry
            // attacker-controlled text from the screenshot.
            html: m.role === 'assistant'
                ? DOMPurify.sanitize(linkMarkRefs(renderMarkdown(turnText(m)), shots.flatMap(s => s.marks)), {
                      ADD_ATTR: ['class', 'title', 'data-mark', 'tabindex'],
                  })
                : '',
            shots,
            receipt: m.receipt ? { text: formatReceipt(m.receipt), detail: receiptDetail(m.receipt) } : null,
        };
    });
    $: multiImage = conversationImages(conversationMessages).length >= 2;

    // Live assistant bubble — recomputed per chunk while streaming. The marks
    // block is cut out before it can show (marks.ts).
    $: streamText = visibleWhileStreaming(currentTurnText);
    $: streamHtml = renderMarkdown(streamText);

    // The box lit up by hovering or focusing its ① in the text or the frame itself.
    let activeMark: { turn: number; n: number } | null = null;

    function markRefAt(target: EventTarget | null): { turn: number; n: number } | null {
        const ref = (target as HTMLElement | null)?.closest?.<HTMLElement>('.mark-ref');
        const turn = ref?.closest<HTMLElement>('[data-turn]');
        if (!ref || !turn) return null;
        return { turn: Number(turn.dataset.turn), n: Number(ref.dataset.mark) };
    }

    function onRefEnter(e: Event) {
        const ref = markRefAt(e.target);
        if (ref) activeMark = ref;
    }

    function onRefLeave(e: Event) {
        if (markRefAt(e.target)) activeMark = null;
    }

    // Light the ① in the text too when its frame is hovered.
    $: if (contentEl) {
        for (const el of contentEl.querySelectorAll<HTMLElement>('.mark-ref')) {
            const turn = el.closest<HTMLElement>('[data-turn]')?.dataset.turn;
            el.classList.toggle(
                'active',
                !!activeMark && Number(turn) === activeMark.turn && Number(el.dataset.mark) === activeMark.n,
            );
        }
    }

    // Text of the most recent assistant turn (for the copy button).
    $: lastAssistantText = (() => {
        for (let i = conversationMessages.length - 1; i >= 0; i--) {
            if (conversationMessages[i].role === 'assistant') return turnText(conversationMessages[i]);
        }
        return '';
    })();

    // Checkpoint card: screenshot of the failed question and which retries apply.
    $: checkpointImage = error ? lastImage(conversationMessages) : null;
    $: fastAvailable = canRetryWithFast(model);

    // Follow-up is offered once at least one assistant turn exists and we are idle.
    $: canFollowUp = !!lastAssistantText && !streaming && !error;

    // Follow the latest content only while the reader is at the bottom: scrolling
    // up stops following until they are back at the bottom. Content that grows
    // after our own scroll (tables, code, lists, images) does not stop it, only
    // the reader does (createFollow). A new question
    // (follow-up, added screenshot, retry) follows again. The scroll goes through
    // a local `el`: assigning `contentEl.scrollTop` in a `$:` block marks
    // contentEl as changed, which re-ran this block every frame and pinned the
    // view to the bottom (and threw on a null contentEl after closing).
    const followBottom = createFollow();
    let seenTurns = 0;

    function onContentScroll() {
        const el = contentEl;
        if (el) followBottom.scroll(el);
    }

    function onContentWheel(e: WheelEvent) {
        const el = contentEl;
        if (el) followBottom.wheel(el, e.deltaY);
    }

    function scrollToEnd() {
        requestAnimationFrame(() => {
            const el = contentEl;
            if (el && followBottom.following) el.scrollTop = el.scrollHeight;
        });
    }

    function follow(turns: { role: string }[], _html: string, _error: RequestFailure | null) {
        if (questionAdded(seenTurns, turns)) followBottom.resume();
        seenTurns = turns.length;
        scrollToEnd();
    }

    $: if (contentEl) follow(renderedTurns, streamHtml, error);

    // Screenshots with marks get their height when the image has loaded.
    onMount(() => {
        const onLoad = () => scrollToEnd();
        contentEl?.addEventListener('load', onLoad, true);
        return () => contentEl?.removeEventListener('load', onLoad, true);
    });

    // Handle link clicks — open in external browser
    function handleContentClick(e: MouseEvent) {
        const target = e.target as HTMLElement;
        const chip = target.closest<HTMLButtonElement>('.copy-chip');
        if (chip) {
            copyBlock(chip);
            return;
        }
        const link = target.closest('a');
        if (link) {
            e.preventDefault();
            const href = link.getAttribute('href');
            if (href) {
                if (!isSafeExternalUrl(href)) {
                    toasts.show('Blocked link: only http and https can be opened', 'error');
                    return;
                }
                openUrl(href).catch(() => {
                    // Fallback: copy to clipboard
                    navigator.clipboard.writeText(href);
                    toasts.show('Link copied to clipboard', 'success');
                });
            }
        }
    }

    async function startDrag(e: MouseEvent) {
        // Don't start drag when clicking buttons in the header
        if ((e.target as HTMLElement).closest('button')) return;
        await getCurrentWindow().startDragging();
    }

    async function onMouseMove(e: MouseEvent) {
        if (resizing) {
            const newW = Math.max(300, resizeStartW + (e.clientX - resizeStartX));
            const newH = Math.max(200, resizeStartH + (e.clientY - resizeStartY));
            responseState.update(s => ({ ...s, size: { width: newW, height: newH } }));
            const { LogicalSize } = await import('@tauri-apps/api/dpi');
            await getCurrentWindow().setSize(new LogicalSize(newW, newH));
        }
    }

    function onMouseUp() {
        resizing = false;
    }

    function startResize(e: MouseEvent) {
        e.stopPropagation();
        resizing = true;
        resizeStartX = e.clientX;
        resizeStartY = e.clientY;
        resizeStartW = size.width;
        resizeStartH = size.height;
    }

    async function copyResponse() {
        const text = streaming ? streamText : lastAssistantText;
        if (!text) {
            toasts.show('Nothing to copy yet', 'error');
            return;
        }
        try {
            await navigator.clipboard.writeText(text);
            toasts.show('Answer copied', 'success');
        } catch (err) {
            console.error('Failed to copy:', err);
            toasts.show('Could not copy the answer', 'error');
        }
    }

    // Copy chip on a code block (the raw code) or a table (tab-separated cells,
    // so a paste into Excel or Sheets lands in cells). The chip itself confirms.
    async function copyBlock(chip: HTMLButtonElement) {
        try {
            await copyFromChip(chip);
        } catch (err) {
            console.error('Failed to copy block:', err);
            toasts.show('Could not copy to the clipboard', 'error');
        }
    }

    async function saveScreenshot() {
        const settings = get(settingsState);
        if (!settings.screenshotPath) {
            toasts.show('No screenshot folder configured. Set it in Settings.', 'error');
            return;
        }
        const screenshot = get(responseState).screenshot;
        if (!screenshot) {
            toasts.show('No screenshot to save', 'error');
            return;
        }
        try {
            const path = await invoke<string>('save_screenshot', {
                screenshotBase64: screenshot,
                dirPath: settings.screenshotPath,
            });
            toasts.show(`Saved: ${path.split(/[/\\]/).pop()}`, 'success');
        } catch (err: any) {
            toasts.show(typeof err === 'string' ? err : 'Failed to save screenshot', 'error');
        }
    }

    async function sendFollowUp() {
        const question = followUpText.trim();
        if (!question || streaming) return;

        const state = get(responseState);
        // conversationMessages is always populated by the time a follow-up is
        // possible (it ends in an assistant turn), so just append the question.
        const messages = appendUserTurn(state.conversationMessages, question);

        followUpText = '';
        followBottom.resume();
        await sendConversation(messages, state.model);
    }

    // Resend the failed turn; the partial answer is discarded. "Retry with
    // Fast" switches the conversation to Sonnet for this and later turns.
    async function retry(retryModel: string) {
        const state = get(responseState);
        if (state.streaming || !state.error) return;
        const messages = retryMessages(state.conversationMessages);
        if (!messages) return;
        followBottom.resume();
        await sendConversation(messages, retryModel);
    }

    async function openSettings() {
        await emit('open-settings');
    }

    function onFollowUpKeyDown(e: KeyboardEvent) {
        if (e.key === 'Enter' && !e.shiftKey) {
            e.preventDefault();
            e.stopPropagation();
            sendFollowUp();
        }
    }

    // Multi-screenshot: capture a new region and append it to this conversation.
    // Runs the normal capture → prompt flow, but the +page listener keeps the
    // running conversation instead of starting a fresh one. Persist the current
    // window position first so the overlay reappears in place afterwards.
    async function addScreenshot() {
        if (streaming) return;
        try {
            const pos = await getCurrentWindow().outerPosition();
            responseState.update(s => ({ ...s, position: { x: pos.x, y: pos.y } }));
        } catch {}
        await emit('trigger-capture-append');
    }

    async function close() {
        // Persist window position from Tauri before closing
        try {
            const pos = await getCurrentWindow().outerPosition();
            responseState.update(s => ({ ...s, position: { x: pos.x, y: pos.y } }));
        } catch {}
        // Stop the request in Rust: no more tokens billed, no late events.
        cancelActiveRequest();
        responseState.update(s => ({ ...s, visible: false, streaming: false }));
    }

    function onKeyDown(e: KeyboardEvent) {
        if (e.key === 'Escape') {
            close();
            return;
        }
        const active = document.activeElement;
        const textFocused = active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement;
        if (!textFocused && contentEl) followBottom.key(contentEl, e.key);
        const action = checkpointShortcut(e, {
            hasFailure: !!error && !streaming,
            fastAvailable,
            textFocused,
            textValue: textFocused ? (active as HTMLInputElement | HTMLTextAreaElement).value : '',
        });
        if (!action) return;
        // A focused button would also fire its own click on Enter.
        e.preventDefault();
        retry(action === 'retry-fast' ? 'sonnet' : model);
    }
</script>

<svelte:window on:mousemove={onMouseMove} on:mouseup={onMouseUp} on:keydown={onKeyDown} />

<div
    class="overlay-container"
    bind:this={containerEl}
    style="width: 100%; height: 100%;"
>
    <!-- Header (drag handle) -->
    <div class="header" on:mousedown={startDrag} aria-label="Drag to reposition">
        <div class="drag-indicator">⋮⋮</div>
        <div class="model-badge" class:fast={model === 'sonnet'} class:deep={model === 'opus'}>
            {model === 'sonnet' ? 'Sonnet' : 'Opus'}
        </div>
        <div class="header-actions">
            <button class="icon-btn" on:click={addScreenshot} disabled={streaming} title="Add screenshot">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2" ry="2"/><line x1="12" y1="8" x2="12" y2="16"/><line x1="8" y1="12" x2="16" y2="12"/></svg>
            </button>
            <button class="icon-btn" on:click={saveScreenshot} title="Save screenshot">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2z"/><polyline points="17 21 17 13 7 13 7 21"/><polyline points="7 3 7 8 15 8"/></svg>
            </button>
            <button class="icon-btn" on:click={copyResponse} title="Copy response">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><rect x="9" y="9" width="13" height="13" rx="2" ry="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg>
            </button>
            <button class="icon-btn close-btn" on:click={close} title="Close (ESC)">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>
            </button>
        </div>
    </div>

    <!-- Content — conversation rendered as turn bubbles -->
    <!-- svelte-ignore a11y-click-events-have-key-events -->
    <!-- svelte-ignore a11y-mouse-events-have-key-events -->
    <div class="content" bind:this={contentEl} on:click={handleContentClick}
        on:scroll={onContentScroll} on:wheel|passive={onContentWheel}
        on:mouseover={onRefEnter} on:mouseout={onRefLeave} on:focusin={onRefEnter} on:focusout={onRefLeave}>
        {#each renderedTurns as turn, i}
            <div class="turn {turn.role}" data-turn={i}>
                {#if turn.role === 'user'}
                    <div class="bubble user-bubble">
                        {#if turn.hasImage}
                            <div class="img-chip">
                                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2" ry="2"/><circle cx="8.5" cy="8.5" r="1.5"/><polyline points="21 15 16 10 5 21"/></svg>
                                <span>{turn.images > 1 ? `${turn.images} Screenshots` : 'Screenshot'}</span>
                            </div>
                        {/if}
                        {#if turn.text}<div class="user-text">{turn.text}</div>{/if}
                    </div>
                {:else}
                    <div class="bubble assistant-bubble markdown-body">
                        {@html turn.html}
                        {#each turn.shots as shot (shot.imageNo)}
                            <MarkedShot
                                image={shot.image}
                                marks={shot.marks}
                                imageNo={multiImage ? shot.imageNo : null}
                                active={activeMark?.turn === i ? activeMark.n : null}
                                onactivate={(n) => (activeMark = n === null ? null : { turn: i, n })}
                            />
                        {/each}
                        <!-- Outside the copied text: the head button copies the turn text,
                             chips copy their block, and user-select keeps drag-copies clean. -->
                        {#if turn.receipt}
                            <div class="receipt" title={turn.receipt.detail}>{turn.receipt.text}</div>
                        {/if}
                    </div>
                {/if}
            </div>
        {/each}

        {#if streaming}
            <div class="turn assistant">
                <div class="bubble assistant-bubble markdown-body">
                    {#if streamText}
                        {@html streamHtml}<span class="cursor">▊</span>
                    {:else}
                        <span class="loading-inline">Analyzing screenshot...</span>
                    {/if}
                </div>
            </div>
        {/if}

        {#if error}
            {#if streamText}
                <div class="turn assistant">
                    <div class="bubble assistant-bubble markdown-body partial">
                        {@html streamHtml}
                        <div class="partial-note">Partial answer, not saved</div>
                    </div>
                </div>
            {/if}
            <div class="checkpoint" role="alert">
                {#if checkpointImage}
                    <img class="checkpoint-thumb" src="data:image/png;base64,{checkpointImage}" alt="Screenshot sent with this question" />
                {/if}
                <div class="checkpoint-body">
                    <div class="checkpoint-title">{currentTurnText ? 'Answer interrupted' : 'No answer'}</div>
                    <p class="checkpoint-cause">{error.message}</p>
                    <div class="checkpoint-actions">
                        <button class="cp-btn primary" on:click={() => retry(model)} title="Retry (Enter)">
                            Retry <kbd>Enter</kbd>
                        </button>
                        {#if fastAvailable}
                            <button class="cp-btn" on:click={() => retry('sonnet')} title="Retry with Sonnet (F)">
                                Retry with Fast <kbd>F</kbd>
                            </button>
                        {/if}
                        {#if failureNeedsSettings(error.code)}
                            <button class="cp-btn" on:click={openSettings}>Settings</button>
                        {/if}
                    </div>
                </div>
            </div>
        {/if}
    </div>

    <!-- Follow-up input (shown when idle and at least one answer exists) -->
    {#if canFollowUp}
        <div class="followup-bar">
            <input
                bind:this={followUpInputEl}
                bind:value={followUpText}
                on:keydown={onFollowUpKeyDown}
                placeholder="Ask a follow-up..."
                class="followup-input"
            />
            <button
                class="followup-send"
                on:click={sendFollowUp}
                disabled={!followUpText.trim()}
                title="Send follow-up (Enter)"
            ><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" width="14" height="14"><line x1="5" y1="12" x2="19" y2="12"/><polyline points="12 5 19 12 12 19"/></svg></button>
        </div>
    {/if}

    <!-- Resize handle -->
    <div class="resize-handle" on:mousedown={startResize} aria-hidden="true">⟋</div>
</div>

<style>
    .overlay-container {
        background: var(--bg-primary);
        border: 1px solid var(--border);
        border-radius: var(--radius-lg);
        box-shadow: var(--shadow);
        backdrop-filter: blur(20px);
        display: flex;
        flex-direction: column;
        overflow: hidden;
    }

    .header {
        display: flex;
        align-items: center;
        padding: 8px 12px;
        border-bottom: 1px solid var(--border);
        cursor: grab;
        user-select: none;
        gap: 8px;
    }

    .header:active { cursor: grabbing; }

    .drag-indicator {
        color: var(--text-muted);
        font-size: 11px;
        letter-spacing: 2px;
        padding: 0 4px;
    }

    .model-badge {
        font-size: 12px;
        font-family: var(--font-mono);
        font-weight: 500;
        padding: 2px 8px;
        border-radius: 4px;
        background: var(--bg-secondary);
    }

    .model-badge.fast { color: var(--warning); }
    .model-badge.deep { color: var(--accent); }

    .header-actions {
        margin-left: auto;
        display: flex;
        gap: 2px;
    }

    .icon-btn {
        background: none;
        border: none;
        color: var(--text-muted);
        cursor: pointer;
        width: 28px;
        height: 28px;
        display: flex;
        align-items: center;
        justify-content: center;
        border-radius: var(--radius-sm);
        transition: all 0.15s;
    }

    .icon-btn :global(svg) { width: 14px; height: 14px; }

    .icon-btn:hover:not(:disabled) {
        background: var(--bg-secondary);
        color: var(--text-primary);
    }

    .icon-btn:disabled { opacity: 0.3; cursor: not-allowed; }

    .close-btn:hover { color: var(--error); }

    .content {
        flex: 1;
        overflow-y: auto;
        scrollbar-gutter: stable;
        padding: 16px 18px;
        font-size: 14px;
        line-height: 1.65;
    }

    .content :global(pre) {
        background: rgba(0, 0, 0, 0.3);
        border-radius: var(--radius-sm);
        padding: 12px;
        overflow-x: auto;
        margin: 8px 0;
    }

    .content :global(code) {
        font-family: var(--font-mono);
        font-size: 13px;
    }

    /* The block frame comes from app.css; the pre inside it sits flush. */
    .content :global(.code-block pre) {
        margin: 0;
        border-radius: 0;
        background: none;
    }

    .content :global(p code) {
        background: var(--bg-secondary);
        padding: 1px 5px;
        border-radius: 3px;
    }

    .content :global(p) { margin: 8px 0; }
    .content :global(h1) { margin: 12px 0 8px; }
    .content :global(h2) { margin: 12px 0 8px; }
    .content :global(h3) { margin: 12px 0 8px; }
    .content :global(ul) { padding-left: 20px; }
    .content :global(ol) { padding-left: 20px; }
    .content :global(a) {
        color: var(--accent);
        text-decoration: underline;
        cursor: pointer;
    }
    .content :global(a:hover) { color: #60a5fa; }

    .content :global(hr) {
        border: none;
        border-top: 1px solid var(--border);
        margin: 16px 0;
    }

    .turn {
        display: flex;
        margin: 4px 0;
    }

    .turn.user { justify-content: flex-end; }
    .turn.assistant { justify-content: flex-start; }

    .bubble {
        max-width: 88%;
        border-radius: var(--radius);
    }

    .user-bubble {
        background: var(--accent-muted);
        border: 1px solid var(--accent-border);
        padding: 8px 12px;
    }

    .user-text { white-space: pre-wrap; word-break: break-word; }

    .img-chip {
        display: inline-flex;
        align-items: center;
        gap: 5px;
        font-size: 11px;
        font-family: var(--font-mono);
        color: var(--accent);
        margin-bottom: 4px;
    }

    .img-chip :global(svg) { width: 12px; height: 12px; }

    .assistant-bubble {
        max-width: 100%;
        flex: 1;
    }

    .loading-inline { color: var(--text-muted); font-size: 13px; }

    .partial { opacity: 0.6; }

    /* ① in an answer whose box is shown below it. */
    .content :global(.mark-ref) {
        color: #ff3b30;
        font-weight: 600;
        border-radius: 3px;
        padding: 0 1px;
        cursor: default;
        outline: none;
        transition: background var(--transition);
    }

    .content :global(.mark-ref:hover),
    .content :global(.mark-ref:focus-visible),
    .content :global(.mark-ref.active) {
        background: rgba(255, 59, 48, 0.2);
    }

    .receipt {
        font-size: 11px;
        font-family: var(--font-mono);
        color: var(--text-muted);
        margin-top: 2px;
        user-select: none;
        cursor: default;
        font-variant-numeric: tabular-nums;
    }

    .partial-note {
        font-size: 11px;
        font-family: var(--font-mono);
        color: var(--text-muted);
        margin-top: 4px;
    }

    .checkpoint {
        display: flex;
        gap: 12px;
        align-items: flex-start;
        margin-top: 8px;
        padding: 12px;
        background: var(--bg-secondary);
        border: 1px solid rgba(239, 68, 68, 0.25);
        border-radius: var(--radius-sm);
    }

    .checkpoint-thumb {
        width: 88px;
        max-height: 66px;
        object-fit: cover;
        object-position: top left;
        border-radius: 4px;
        border: 1px solid var(--border);
        flex-shrink: 0;
    }

    .checkpoint-body { flex: 1; min-width: 0; }

    .checkpoint-title {
        font-size: 12px;
        font-weight: 600;
        color: var(--error);
    }

    .checkpoint-cause {
        margin: 2px 0 10px;
        font-size: 13px;
        line-height: 1.5;
        color: var(--text-primary);
        word-break: break-word;
    }

    .checkpoint-actions {
        display: flex;
        flex-wrap: wrap;
        gap: 6px;
    }

    .cp-btn {
        display: inline-flex;
        align-items: center;
        gap: 6px;
        padding: 5px 10px;
        font-size: 12px;
        font-family: var(--font);
        color: var(--text-primary);
        background: var(--bg-primary);
        border: 1px solid var(--border);
        border-radius: var(--radius-sm);
        cursor: pointer;
        transition: all var(--transition);
    }

    .cp-btn:hover { border-color: var(--accent-border); }

    .cp-btn.primary {
        background: var(--accent);
        border-color: var(--accent);
        color: white;
    }

    .cp-btn.primary:hover { background: var(--accent-hover); }

    .cp-btn kbd {
        font-family: var(--font-mono);
        font-size: 10px;
        opacity: 0.7;
    }

    .cursor {
        animation: blink 1s step-end infinite;
        color: var(--accent);
    }

    @keyframes blink { 50% { opacity: 0; } }

    .loading {
        color: var(--text-muted);
        text-align: center;
        padding: 40px 0;
        font-size: 13px;
    }

    .followup-bar {
        display: flex;
        gap: 8px;
        padding: 10px 12px;
        border-top: 1px solid var(--border);
        background: var(--bg-secondary);
    }

    .followup-input {
        flex: 1;
        background: var(--bg-primary);
        border: 1px solid var(--border);
        border-radius: var(--radius-sm);
        padding: 7px 12px;
        color: var(--text-primary);
        font-size: 13px;
        font-family: var(--font);
        outline: none;
        transition: border-color var(--transition);
    }

    .followup-input:focus { border-color: var(--accent-border); }
    .followup-input::placeholder { color: var(--text-muted); }

    .followup-send {
        display: flex;
        align-items: center;
        justify-content: center;
        width: 32px;
        height: 32px;
        background: var(--accent);
        border: none;
        border-radius: var(--radius-sm);
        color: white;
        cursor: pointer;
        transition: all var(--transition);
        flex-shrink: 0;
    }

    .followup-send:hover:not(:disabled) {
        background: var(--accent-hover);
        transform: translateY(-1px);
    }

    .followup-send:active:not(:disabled) { transform: scale(0.96); }

    .followup-send:disabled { opacity: 0.3; cursor: not-allowed; }

    .resize-handle {
        position: absolute;
        bottom: 2px;
        right: 6px;
        color: var(--text-muted);
        cursor: se-resize;
        font-size: 12px;
        opacity: 0.3;
        user-select: none;
        transition: opacity 0.15s;
    }

    .resize-handle:hover { opacity: 0.8; }

    .content::-webkit-scrollbar { width: 6px; }
    .content::-webkit-scrollbar-track { background: transparent; }
    .content::-webkit-scrollbar-thumb { background: rgba(255, 255, 255, 0.08); border-radius: 3px; }

    :global(.markdown-body) { color: var(--text-primary); }
</style>
