<script lang="ts">
    import { historyState, type CaptureRecord } from '$lib/stores/history';
    import { settingsState } from '$lib/stores/settings';
    import { toasts } from '$lib/stores/toast';
    import { reportFault, faultTitle } from '$lib/faults';
    import { DEFAULT_HOTKEY } from '$lib/utils/platform';
    import { get } from 'svelte/store';
    import { invoke } from '@tauri-apps/api/core';
    import { emit } from '@tauri-apps/api/event';
    import { getCurrentWindow } from '@tauri-apps/api/window';
    import { createEventDispatcher, onMount, onDestroy } from 'svelte';
    import { marked } from 'marked';
    import DOMPurify from 'dompurify';
    import { wrapTables, copyFromChip, rawHtmlAsText } from '$lib/pasteReady';
    import { formatMonthSpend, MONTH_SPEND_DETAIL, type MonthSpend } from '$lib/receipt';

    const dispatch = createEventDispatcher();
    marked.use(rawHtmlAsText);

    let records: CaptureRecord[] = [];
    let searchQuery = '';
    let selectedId: number | null = null;
    let loading = false;
    // Set when the list could not be read, so it does not pass for empty.
    let loadError = '';
    let totalCount = 0;
    let todayCount = 0;
    let monthSpend: MonthSpend | null = null;
    let clearConfirm = false;
    let showSettings = false;
    let historyLimit = 50;
    let autoDeleteDays = 0;

    // Multi-select state
    let selectMode = false;
    let selectedIds: Set<number> = new Set();

    const unsubSettings = settingsState.subscribe(state => {
        historyLimit = state.historyLimit;
        autoDeleteDays = state.autoDeleteDays;
    });

    const unsubHistory = historyState.subscribe(state => {
        records = state.records;
        searchQuery = state.searchQuery;
        selectedId = state.selectedId;
    });

    onDestroy(() => {
        unsubHistory();
        unsubSettings();
    });

    // Derive selectedIdx from selectedId to keep them in sync
    $: selectedIdx = selectedId !== null ? records.findIndex(r => r.id === selectedId) : -1;

    onMount(async () => {
        await loadHistory();
        await loadStats();
    });

    async function loadStats() {
        try {
            const stats = await invoke<{ total: number; today: number }>('get_history_stats');
            totalCount = stats.total;
            todayCount = stats.today;
        } catch {}
        try {
            monthSpend = await invoke<MonthSpend>('get_month_spend');
        } catch (err) {
            // Without the total the line stays hidden; the list still works.
            console.error('Failed to load month spend:', err);
        }
    }

    async function loadHistory() {
        loading = true;
        loadError = '';
        try {
            const data = await invoke<CaptureRecord[]>('get_history', { limit: get(settingsState).historyLimit });
            historyState.update(s => ({ ...s, records: data }));
        } catch (err) {
            loadError = faultTitle('History could not be loaded', err);
            reportFault('history-load', loadError, 'open-history');
        } finally {
            loading = false;
        }
    }

    async function search() {
        loading = true;
        try {
            const data = searchQuery.trim()
                ? await invoke<CaptureRecord[]>('search_history', { query: searchQuery })
                : await invoke<CaptureRecord[]>('get_history', { limit: get(settingsState).historyLimit });
            historyState.update(s => ({ ...s, records: data }));
        } catch (err) {
            console.error('Search failed:', err);
        } finally {
            loading = false;
        }
    }

    async function resumeRecord(record: CaptureRecord) {
        // The response overlay lives in a separate view; hand the conversation
        // over through the backend event bus rather than shared JS state.
        try {
            await emit('resume-conversation', { id: record.id, model: record.model });
        } catch (err) {
            toasts.show('Failed to resume conversation', 'error');
        }
    }

    async function deleteRecord(id: number) {
        try {
            await invoke('delete_capture', { id });
            historyState.update(s => ({
                ...s,
                records: s.records.filter(r => r.id !== id),
                selectedId: s.selectedId === id ? null : s.selectedId,
            }));
            totalCount = Math.max(0, totalCount - 1);
        } catch (err) {
            console.error('Delete failed:', err);
        }
    }

    async function deleteSelected() {
        if (selectedIds.size === 0) return;
        const ids = Array.from(selectedIds);
        try {
            const count = await invoke<number>('delete_captures', { ids });
            historyState.update(s => ({
                ...s,
                records: s.records.filter(r => !selectedIds.has(r.id)),
                selectedId: selectedIds.has(s.selectedId ?? -1) ? null : s.selectedId,
            }));
            totalCount = Math.max(0, totalCount - ids.length);
            toasts.show(`Deleted ${count} entries`, 'success');
            selectedIds = new Set();
            selectMode = false;
        } catch (err) {
            toasts.show('Delete failed', 'error');
        }
    }

    function toggleSelect(id: number) {
        const next = new Set(selectedIds);
        if (next.has(id)) {
            next.delete(id);
        } else {
            next.add(id);
        }
        selectedIds = next;
    }

    function toggleSelectAll() {
        if (selectedIds.size === records.length) {
            selectedIds = new Set();
        } else {
            selectedIds = new Set(records.map(r => r.id));
        }
    }

    function exitSelectMode() {
        selectMode = false;
        selectedIds = new Set();
    }

    async function clearAllHistory() {
        if (!clearConfirm) {
            clearConfirm = true;
            setTimeout(() => { clearConfirm = false; }, 3000);
            return;
        }
        try {
            const count = await invoke<number>('clear_history');
            historyState.update(s => ({ ...s, records: [], selectedId: null }));
            totalCount = 0;
            todayCount = 0;
            clearConfirm = false;
            toasts.show(`Cleared ${count} entries`, 'success');
        } catch (err) {
            toasts.show('Failed to clear history', 'error');
            clearConfirm = false;
        }
    }

    async function exportHistory() {
        try {
            const data = await invoke<any[]>('export_history');
            if (data.length === 0) {
                toasts.show('No history to export', 'error');
                return;
            }
            const blob = new Blob([JSON.stringify(data, null, 2)], { type: 'application/json' });
            const url = URL.createObjectURL(blob);
            const a = document.createElement('a');
            a.href = url;
            a.download = `shotsense-history-${new Date().toISOString().split('T')[0]}.json`;
            a.click();
            URL.revokeObjectURL(url);
            toasts.show(`Exported ${data.length} entries`, 'success');
        } catch (err) {
            toasts.show('Export failed', 'error');
        }
    }

    function updateHistoryLimit(e: Event) {
        const val = Math.max(1, parseInt((e.target as HTMLInputElement).value) || 50);
        historyLimit = val;
        settingsState.update(s => ({ ...s, historyLimit: val }));
        loadHistory();
    }

    function toggleAutoDelete() {
        autoDeleteDays = autoDeleteDays > 0 ? 0 : 30;
        settingsState.update(s => ({ ...s, autoDeleteDays }));
    }

    function updateAutoDeleteDays(e: Event) {
        const val = Math.max(1, parseInt((e.target as HTMLInputElement).value) || 30);
        autoDeleteDays = val;
        settingsState.update(s => ({ ...s, autoDeleteDays: val }));
    }

    // Copy chips inside an expanded answer copy their block and must not
    // collapse the record (the record row toggles on click and Enter/Space).
    function onResponseClick(e: MouseEvent) {
        const chip = (e.target as HTMLElement).closest<HTMLElement>('.copy-chip');
        if (!chip) return;
        e.stopPropagation();
        copyFromChip(chip).catch(err => {
            console.error('Failed to copy block:', err);
            toasts.show('Could not copy to the clipboard', 'error');
        });
    }

    function onResponseKeyDown(e: KeyboardEvent) {
        if ((e.target as HTMLElement).closest('.copy-chip')) e.stopPropagation();
    }

    function toggleExpand(id: number) {
        if (selectMode) return; // Don't expand in select mode
        historyState.update(s => ({
            ...s,
            selectedId: s.selectedId === id ? null : id,
        }));
    }

    function close() {
        dispatch('close');
    }

    function onKeyDown(e: KeyboardEvent) {
        if (e.key === 'Escape') {
            if (selectMode) {
                exitSelectMode();
            } else if (selectedId !== null) {
                historyState.update(s => ({ ...s, selectedId: null }));
            } else {
                close();
            }
        } else if (e.key === 'ArrowDown') {
            e.preventDefault();
            const nextIdx = Math.min(selectedIdx + 1, records.length - 1);
            if (records[nextIdx]) {
                historyState.update(s => ({ ...s, selectedId: records[nextIdx].id }));
            }
        } else if (e.key === 'ArrowUp') {
            e.preventDefault();
            const prevIdx = Math.max(selectedIdx - 1, 0);
            if (records[prevIdx]) {
                historyState.update(s => ({ ...s, selectedId: records[prevIdx].id }));
            }
        } else if (e.key === 'Delete' && selectedId !== null && !selectMode) {
            deleteRecord(selectedId);
        }
    }

    function formatDate(dateStr: string): string {
        try {
            const d = new Date(dateStr + 'Z');
            return d.toLocaleString();
        } catch {
            return dateStr;
        }
    }
</script>

<svelte:window on:keydown={onKeyDown} />

<div class="history">
    <div class="header" on:mousedown={(e) => { if (e.target instanceof HTMLButtonElement) return; getCurrentWindow().startDragging(); }}>
        <h2>History</h2>
        <div class="header-actions">
            <button class="header-btn" on:click={() => getCurrentWindow().minimize()} title="Minimize">─</button>
            <button class="close-btn" on:click={close} title="Close">✕</button>
        </div>
    </div>

    <!-- Toolbar -->
    <div class="toolbar">
        <div class="search-bar">
            <input
                bind:value={searchQuery}
                on:input={search}
                placeholder="Search captures..."
                class="search-input"
            />
        </div>
        <div class="toolbar-actions">
            {#if selectMode}
                <span class="stats select-info">{selectedIds.size} selected</span>
                <button class="toolbar-btn" on:click={toggleSelectAll} title={selectedIds.size === records.length ? 'Deselect all' : 'Select all'}>
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><polyline points="9 11 12 14 22 4"/><path d="M21 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11"/></svg>
                </button>
                <button
                    class="toolbar-btn danger"
                    on:click={deleteSelected}
                    disabled={selectedIds.size === 0}
                    title="Delete selected"
                ><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><polyline points="3 6 5 6 21 6"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/></svg> {selectedIds.size}</button>
                <button class="toolbar-btn" on:click={exitSelectMode} title="Cancel selection">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>
                </button>
            {:else}
                <span class="stats">{totalCount} total &middot; {todayCount} today</span>
                <button class="toolbar-btn" on:click={() => { selectMode = true; selectedIds = new Set(); }} title="Select multiple">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><polyline points="9 11 12 14 22 4"/><path d="M21 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11"/></svg>
                </button>
                <button class="toolbar-btn" on:click={() => showSettings = !showSettings} title="History settings" class:active={showSettings}>
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83-2.83l.06-.06A1.65 1.65 0 0 0 4.68 15a1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 2.83-2.83l.06.06A1.65 1.65 0 0 0 9 4.68a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 2.83l-.06.06A1.65 1.65 0 0 0 19.4 9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/></svg>
                </button>
                <button class="toolbar-btn" on:click={exportHistory} title="Export as JSON">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/></svg>
                </button>
                <button class="toolbar-btn danger" on:click={clearAllHistory} title={clearConfirm ? 'Click again to confirm' : 'Clear all history'}>
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><polyline points="3 6 5 6 21 6"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/></svg>
                </button>
            {/if}
        </div>
        {#if monthSpend}
            <div class="month-spend" title={MONTH_SPEND_DETAIL}>{formatMonthSpend(monthSpend)}</div>
        {/if}
    </div>

    <!-- Inline settings -->
    {#if showSettings}
        <div class="history-settings">
            <div class="setting-row">
                <span>Keep last</span>
                <input
                    type="number"
                    class="setting-input"
                    value={historyLimit}
                    min="1"
                    on:change={updateHistoryLimit}
                />
                <span>entries</span>
            </div>
            <div class="setting-row">
                <label class="setting-toggle">
                    <input type="checkbox" checked={autoDeleteDays > 0} on:change={toggleAutoDelete} />
                    <span>Auto-delete after</span>
                </label>
                <input
                    type="number"
                    class="setting-input"
                    value={autoDeleteDays || 30}
                    min="1"
                    disabled={autoDeleteDays === 0}
                    on:change={updateAutoDeleteDays}
                />
                <span>days</span>
            </div>
        </div>
    {/if}

    <div class="records">
        {#if loading}
            <div class="loading">Loading...</div>
        {:else if loadError && records.length === 0}
            <div class="empty load-error" role="alert">{loadError} Reopen History to try again.</div>
        {:else if records.length === 0}
            <div class="empty">No captures yet. Press {DEFAULT_HOTKEY} to start!</div>
        {:else}
            {#each records as record (record.id)}
                <div
                    class="record"
                    class:expanded={selectedId === record.id && !selectMode}
                    class:checked={selectedIds.has(record.id)}
                    on:click={() => selectMode ? toggleSelect(record.id) : toggleExpand(record.id)}
                    on:keydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); selectMode ? toggleSelect(record.id) : toggleExpand(record.id); } }}
                    role="button"
                    tabindex="0"
                >
                    <div class="record-header">
                        {#if selectMode}
                            <div class="checkbox" class:checked={selectedIds.has(record.id)}>
                                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round">
                                    <rect x="3" y="3" width="18" height="18" rx="2"/>
                                    {#if selectedIds.has(record.id)}<polyline points="9 11 12 14 22 4"/>{/if}
                                </svg>
                            </div>
                        {/if}
                        <img
                            src="data:image/jpeg;base64,{record.screenshot_thumb}"
                            alt="Screenshot"
                            class="thumb"
                        />
                        <div class="record-info">
                            <div class="record-prompt">{record.prompt}</div>
                            <div class="record-meta">
                                <span class="model-badge" class:fast={record.model === 'sonnet'} class:deep={record.model === 'opus'}>
                                    {record.model}
                                </span>
                                <span class="date">{formatDate(record.created_at)}</span>
                            </div>
                        </div>
                        {#if !selectMode}
                            {#if record.has_conversation}
                                <button
                                    class="resume-btn"
                                    on:click|stopPropagation={() => resumeRecord(record)}
                                    title="Resume conversation"
                                ><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 11.5a8.38 8.38 0 0 1-.9 3.8 8.5 8.5 0 0 1-7.6 4.7 8.38 8.38 0 0 1-3.8-.9L3 21l1.9-5.7a8.38 8.38 0 0 1-.9-3.8 8.5 8.5 0 0 1 4.7-7.6 8.38 8.38 0 0 1 3.8-.9h.5a8.48 8.48 0 0 1 8 8v.5z"/></svg></button>
                            {/if}
                            <button
                                class="delete-btn"
                                on:click|stopPropagation={() => deleteRecord(record.id)}
                                title="Delete (Del key)"
                            ><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><polyline points="3 6 5 6 21 6"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/></svg></button>
                        {/if}
                    </div>
                    {#if selectedId === record.id && !selectMode}
                        <!-- svelte-ignore a11y-click-events-have-key-events a11y-no-static-element-interactions -->
                        <div class="record-response" on:click={onResponseClick} on:keydown={onResponseKeyDown}>
                            {@html DOMPurify.sanitize(wrapTables(marked.parse(record.response) as string))}
                        </div>
                    {/if}
                </div>
            {/each}
        {/if}
    </div>
</div>

<style>
    .history {
        background: var(--bg-primary);
        min-height: 100vh;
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
    .header h2 { font-size: 15px; font-weight: 600; margin: 0; letter-spacing: -0.02em; }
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

    .toolbar {
        padding: 10px 14px;
        border-bottom: 1px solid var(--border);
        display: flex;
        flex-direction: column;
        gap: 8px;
    }

    .search-bar { display: flex; }

    .search-input {
        width: 100%;
        background: var(--bg-secondary);
        border: 1px solid var(--border);
        border-radius: var(--radius-sm);
        padding: 8px 12px;
        color: var(--text-primary);
        font-family: var(--font);
        font-size: 13px;
        outline: none;
        transition: border-color var(--transition);
    }

    .search-input:focus { border-color: var(--accent-border); }
    .search-input::placeholder { color: var(--text-muted); }

    .toolbar-actions { display: flex; align-items: center; gap: 6px; }

    .stats {
        font-size: 12px;
        color: var(--text-muted);
        font-family: var(--font-mono);
        flex: 1;
    }

    .select-info { color: var(--accent); font-weight: 500; }

    .month-spend {
        font-size: 11px;
        color: var(--text-muted);
        font-family: var(--font-mono);
        font-variant-numeric: tabular-nums;
        cursor: default;
    }

    .toolbar-btn {
        width: 28px;
        height: 28px;
        display: flex;
        align-items: center;
        justify-content: center;
        background: transparent;
        border: 1px solid var(--border);
        border-radius: var(--radius-sm);
        cursor: pointer;
        transition: all 0.15s;
        color: var(--text-muted);
    }

    .toolbar-btn :global(svg) { width: 14px; height: 14px; }

    .toolbar-btn:hover {
        border-color: var(--border-hover);
        color: var(--text-secondary);
        background: var(--bg-secondary);
    }

    .toolbar-btn.active {
        background: var(--accent-muted);
        border-color: var(--accent-border);
        color: var(--accent);
    }

    .toolbar-btn.danger:hover {
        background: rgba(239, 68, 68, 0.08);
        border-color: rgba(239, 68, 68, 0.2);
        color: var(--error);
    }

    .toolbar-btn:disabled { opacity: 0.3; cursor: not-allowed; }

    .history-settings {
        padding: 10px 16px;
        border-bottom: 1px solid var(--border);
        background: var(--bg-secondary);
        display: flex;
        flex-direction: column;
        gap: 8px;
    }

    .setting-row {
        display: flex;
        align-items: center;
        gap: 8px;
        font-size: 13px;
        color: var(--text-primary);
    }

    .setting-toggle { display: flex; align-items: center; gap: 6px; cursor: pointer; }

    .setting-toggle input[type="checkbox"] {
        accent-color: var(--accent);
        width: 14px;
        height: 14px;
        cursor: pointer;
    }

    .setting-input {
        width: 55px;
        background: var(--bg-primary);
        border: 1px solid var(--border);
        border-radius: var(--radius-sm);
        padding: 4px 8px;
        color: var(--text-primary);
        font-size: 13px;
        font-family: var(--font-mono);
        text-align: center;
        outline: none;
        transition: border-color var(--transition);
    }

    .setting-input:focus { border-color: var(--accent-border); }
    .setting-input:disabled { opacity: 0.3; }

    .records {
        padding: 8px;
        overflow-y: auto;
        scrollbar-gutter: stable;
        flex: 1;
        display: flex;
        flex-direction: column;
        gap: 4px;
    }

    .loading, .empty {
        text-align: center;
        color: var(--text-muted);
        padding: 40px 20px;
        font-size: 13px;
    }

    .load-error { color: var(--error); line-height: 1.5; }

    .record {
        display: flex;
        flex-direction: column;
        border-radius: var(--radius);
        cursor: pointer;
        transition: all 0.15s;
        border: 1px solid transparent;
        overflow: hidden;
    }

    .record:hover {
        background: var(--bg-secondary);
        border-color: var(--border);
    }

    .record.expanded {
        background: var(--bg-secondary);
        border-color: var(--accent-border);
    }

    .record.checked {
        border-color: var(--accent-border);
        background: var(--accent-muted);
    }

    .record-header {
        display: flex;
        align-items: center;
        gap: 12px;
        padding: 10px 12px;
    }

    .checkbox {
        color: var(--text-muted);
        flex-shrink: 0;
        width: 18px;
        height: 18px;
    }

    .checkbox :global(svg) { width: 18px; height: 18px; }
    .checkbox.checked { color: var(--accent); }

    .thumb {
        width: 44px;
        height: 32px;
        object-fit: cover;
        border-radius: 4px;
        border: 1px solid var(--border);
        flex-shrink: 0;
    }

    .record-info { flex: 1; min-width: 0; }

    .record-prompt {
        font-size: 13px;
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
        color: var(--text-primary);
    }

    .record-meta {
        display: flex;
        align-items: center;
        gap: 8px;
        margin-top: 3px;
    }

    .model-badge {
        font-size: 11px;
        font-family: var(--font-mono);
        padding: 1px 6px;
        border-radius: 3px;
        background: var(--bg-secondary);
    }

    .model-badge.fast { color: var(--warning); }
    .model-badge.deep { color: var(--accent); }

    .date {
        font-size: 11px;
        color: var(--text-muted);
        font-family: var(--font-mono);
    }

    .delete-btn {
        background: none;
        border: none;
        cursor: pointer;
        padding: 4px;
        opacity: 0;
        transition: all 0.15s;
        color: var(--text-muted);
        border-radius: 4px;
        width: 24px;
        height: 24px;
        display: flex;
        align-items: center;
        justify-content: center;
    }

    .record:hover .delete-btn { opacity: 1; }
    .delete-btn:hover { color: var(--error); background: rgba(239, 68, 68, 0.08); }
    .delete-btn :global(svg) { width: 14px; height: 14px; }

    .resume-btn {
        background: none;
        border: none;
        cursor: pointer;
        padding: 4px;
        opacity: 0;
        transition: all 0.15s;
        color: var(--text-muted);
        border-radius: 4px;
        width: 24px;
        height: 24px;
        display: flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
    }

    .record:hover .resume-btn { opacity: 1; }
    .resume-btn:hover { color: var(--accent); background: var(--accent-muted); }
    .resume-btn :global(svg) { width: 14px; height: 14px; }

    .record-response {
        padding: 12px 16px;
        border-top: 1px solid var(--border);
        font-size: 13px;
        line-height: 1.6;
        max-height: 300px;
        overflow-y: auto;
    }

    .record-response :global(pre) {
        background: rgba(0, 0, 0, 0.3);
        border-radius: var(--radius-sm);
        padding: 12px;
        overflow-x: auto;
    }

    .record-response :global(.code-block pre) {
        margin: 0;
        border-radius: 0;
        background: none;
    }

    .record-response :global(code) {
        font-family: var(--font-mono);
        font-size: 12px;
    }

    .records::-webkit-scrollbar { width: 6px; }
    .records::-webkit-scrollbar-track { background: transparent; }
    .records::-webkit-scrollbar-thumb { background: rgba(255, 255, 255, 0.08); border-radius: 3px; }
</style>
