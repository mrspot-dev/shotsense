<script lang="ts">
    // One screenshot of a conversation with the boxes Claude pointed at in an
    // answer: numbered red frames like the E marks, the active one (hovered
    // here or via its ① in the text) lit, the others dimmed. "Copy with marks"
    // puts the original with the frames burned in on the clipboard.
    import { invoke } from '@tauri-apps/api/core';
    import { markRectOnOriginal, type Mark } from '$lib/marks';
    import { burnMarks } from '$lib/marksCanvas';
    import { pngSize, type Size } from '$lib/vision';
    import { toasts } from '$lib/stores/toast';

    interface Props {
        image: string;
        marks: Mark[];
        /** Conversation-wide image number, shown when the answer uses several. */
        imageNo: number | null;
        active: number | null;
        onactivate: (n: number | null) => void;
    }

    let { image, marks, imageNo, active, onactivate }: Props = $props();

    // From the PNG header right away; the decoded size covers anything else.
    let decoded = $state<Size | null>(null);
    const size = $derived(pngSize(image) ?? decoded);

    const frames = $derived(
        size
            ? marks.flatMap((mark) => {
                  const r = markRectOnOriginal(mark.box, size);
                  return r
                      ? [{
                            mark,
                            left: (r.x / size.width) * 100,
                            top: (r.y / size.height) * 100,
                            width: (r.w / size.width) * 100,
                            height: (r.h / size.height) * 100,
                        }]
                      : [];
              })
            : [],
    );

    let copying = $state(false);
    let copied = $state(false);

    async function copyWithMarks() {
        if (copying) return;
        copying = true;
        try {
            const burned = await burnMarks(image, frames.map((f) => f.mark));
            await invoke('copy_to_clipboard', { screenshotBase64: burned });
            copied = true;
            toasts.show('Screenshot with marks copied', 'success');
            setTimeout(() => (copied = false), 1400);
        } catch (err) {
            console.error('Copy with marks failed:', err);
            toasts.show('Could not copy the marked screenshot', 'error');
        } finally {
            copying = false;
        }
    }
</script>

{#if frames.length}
    <figure class="shot">
        <div class="frame-box">
            <img
                src="data:image/png;base64,{image}"
                alt={imageNo ? `Screenshot ${imageNo} with Claude's marks` : "Screenshot with Claude's marks"}
                onload={(e) => {
                    const img = e.currentTarget as HTMLImageElement;
                    decoded = { width: img.naturalWidth, height: img.naturalHeight };
                }}
            />
            {#each frames as f (f.mark.n)}
                <div
                    class="mark"
                    class:active={active === f.mark.n}
                    class:dim={active !== null && active !== f.mark.n}
                    style="left: {f.left}%; top: {f.top}%; width: {f.width}%; height: {f.height}%;"
                    title={f.mark.label}
                    role="img"
                    aria-label="{f.mark.n}: {f.mark.label}"
                    onmouseenter={() => onactivate(f.mark.n)}
                    onmouseleave={() => onactivate(null)}
                >
                    <span class="tag" class:below={f.top < 8}>
                        {f.mark.n}{#if active === f.mark.n && f.mark.label}<span class="tag-label">{f.mark.label}</span>{/if}
                    </span>
                </div>
            {/each}
        </div>
        <figcaption>
            {#if imageNo}<span class="shot-no">Image {imageNo}</span>{/if}
            <button type="button" class="marks-copy" class:done={copied} onclick={copyWithMarks} disabled={copying}
                class:busy={copying} aria-busy={copying}
                title="Copy this screenshot with Claude's marks as an image">
                {copied ? 'Copied' : copying ? 'Copying…' : 'Copy with marks'}
            </button>
        </figcaption>
    </figure>
{/if}

<style>
    .shot {
        margin: 10px 0 4px;
        user-select: none;
    }

    .frame-box {
        position: relative;
        border: 1px solid var(--border-hover);
        border-radius: var(--radius-sm);
        overflow: hidden;
        background: var(--bg-base);
        line-height: 0;
    }

    img {
        display: block;
        width: 100%;
        height: auto;
    }

    .mark {
        position: absolute;
        box-sizing: border-box;
        border: 2px solid #ff3b30;
        border-radius: 2px;
        box-shadow: 0 0 0 1px rgba(0, 0, 0, 0.55);
        transition: opacity var(--transition), background var(--transition), border-width var(--transition);
        cursor: default;
    }

    .mark.active {
        border-width: 3px;
        background: rgba(255, 59, 48, 0.14);
        z-index: 1;
    }

    .mark.dim { opacity: 0.35; }

    .tag {
        position: absolute;
        left: -2px;
        bottom: 100%;
        display: inline-flex;
        align-items: center;
        gap: 6px;
        min-width: 18px;
        height: 18px;
        padding: 0 5px;
        box-sizing: border-box;
        justify-content: center;
        background: #ff3b30;
        color: #fff;
        font-family: var(--font-mono);
        font-size: 11px;
        font-weight: 600;
        line-height: 1;
        border-radius: 3px 3px 3px 0;
        white-space: nowrap;
    }

    .tag.below {
        bottom: auto;
        top: -2px;
        border-radius: 0 0 3px 0;
    }

    .tag-label {
        font-family: var(--font);
        font-weight: 500;
    }

    figcaption {
        display: flex;
        align-items: center;
        justify-content: flex-end;
        gap: 8px;
        margin-top: 6px;
    }

    .shot-no {
        margin-right: auto;
        font-family: var(--font-mono);
        font-size: 11px;
        color: var(--text-muted);
    }

    .marks-copy {
        display: inline-flex;
        align-items: center;
        gap: 6px;
        padding: 3px 9px;
        border: 1px solid var(--border);
        border-radius: 4px;
        background: var(--bg-secondary);
        color: var(--text-secondary);
        font-family: var(--font);
        font-size: 12px;
        line-height: 1.4;
        cursor: pointer;
        transition: all 0.15s;
    }

    .marks-copy::before {
        content: '';
        width: 10px;
        height: 10px;
        border: 1.5px solid #ff3b30;
        border-radius: 2px;
    }

    .marks-copy:hover:not(:disabled) {
        border-color: var(--accent-border);
        color: var(--text-primary);
        background: var(--bg-elevated);
    }

    .marks-copy:disabled { cursor: progress; }

    .marks-copy.busy::before { border-color: currentColor; opacity: 0.6; }

    /* Same confirmation as the copy chips: green with a check mark. */
    .marks-copy.done {
        color: var(--success);
        border-color: rgba(34, 197, 94, 0.35);
    }

    .marks-copy.done::before {
        width: 9px;
        height: 5px;
        border-width: 0 0 2px 2px;
        border-color: currentColor;
        border-radius: 0;
        transform: rotate(-45deg) translateY(-2px);
    }

    @media (prefers-reduced-motion: reduce) {
        .mark { transition: none; }
    }
</style>
