<script lang="ts">
    import { toasts } from '$lib/stores/toast';
    import { onDestroy } from 'svelte';

    let items: import('$lib/stores/toast').Toast[] = [];
    const unsubToasts = toasts.subscribe(t => items = t);

    onDestroy(unsubToasts);
</script>

{#if items.length > 0}
    <div class="toast-container">
        {#each items as toast (toast.id)}
            <div class="toast {toast.type}" on:click={() => toasts.dismiss(toast.id)} role="alert">
                <span class="toast-icon">
                    {#if toast.type === 'success'}
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"><polyline points="20 6 9 17 4 12"/></svg>
                    {:else if toast.type === 'error'}
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>
                    {:else}
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"><circle cx="12" cy="12" r="10"/><line x1="12" y1="16" x2="12" y2="12"/><line x1="12" y1="8" x2="12.01" y2="8"/></svg>
                    {/if}
                </span>
                {toast.message}
            </div>
        {/each}
    </div>
{/if}

<style>
    .toast-container {
        position: fixed;
        bottom: 16px;
        right: 16px;
        display: flex;
        flex-direction: column;
        gap: 8px;
        z-index: 99999;
        pointer-events: none;
    }

    .toast {
        pointer-events: all;
        padding: 10px 16px;
        border-radius: var(--radius);
        font-family: var(--font);
        font-size: 13px;
        display: flex;
        align-items: center;
        gap: 8px;
        cursor: pointer;
        backdrop-filter: blur(16px);
        box-shadow: var(--shadow-sm);
        animation: slideIn 0.25s cubic-bezier(0.16, 1, 0.3, 1);
        max-width: 360px;
        border: 1px solid;
    }

    .toast.success {
        background: rgba(34, 197, 94, 0.1);
        border-color: rgba(34, 197, 94, 0.2);
        color: #86efac;
    }

    .toast.error {
        background: rgba(239, 68, 68, 0.1);
        border-color: rgba(239, 68, 68, 0.2);
        color: #fca5a5;
    }

    .toast.info {
        background: rgba(59, 130, 246, 0.1);
        border-color: rgba(59, 130, 246, 0.2);
        color: #93c5fd;
    }

    .toast-icon {
        width: 18px;
        height: 18px;
        border-radius: 50%;
        display: flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
    }

    .toast-icon :global(svg) { width: 14px; height: 14px; }

    .toast.success .toast-icon { color: var(--success); }
    .toast.error .toast-icon { color: var(--error); }
    .toast.info .toast-icon { color: var(--accent); }

    @keyframes slideIn {
        from {
            transform: translateX(100%);
            opacity: 0;
        }
        to {
            transform: translateX(0);
            opacity: 1;
        }
    }
</style>
