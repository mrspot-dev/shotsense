<script lang="ts">
    export let message: string = 'Analyzing screenshot...';
</script>

<div class="loading">
    <div class="spinner"></div>
    <p>{message}</p>
</div>

<style>
    .loading {
        display: flex;
        flex-direction: column;
        align-items: center;
        justify-content: center;
        min-height: 100vh;
        gap: 14px;
        background: var(--bg-primary);
    }

    .spinner {
        width: 28px;
        height: 28px;
        border: 2.5px solid var(--border-hover);
        border-top-color: var(--accent);
        border-radius: 50%;
        animation: spin 0.7s linear infinite;
    }

    p {
        color: var(--text-muted);
        font-size: 13px;
        font-family: var(--font);
        letter-spacing: -0.01em;
    }

    @keyframes spin {
        to { transform: rotate(360deg); }
    }
</style>
