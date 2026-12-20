// What Claude actually sees of a screenshot: the size it is scaled to, the
// visual tokens it costs, and the label the capture overlay shows while you
// drag. ShotSense downscales the copy it sends to exactly that size, so no
// pixel is uploaded that the server would throw away. The stored conversation
// keeps the originals; the sent size (which coordinates Claude returns refer
// to) is claudeSees(original width, original height).
//
// Source: platform.claude.com/docs/en/build-with-claude/vision ("Resolution
// and token cost") and .../vision-coordinates ("How Claude resizes and pads
// images", reference implementation), as of 2026-11-04. Claude Sonnet 5 and
// Opus 5 (Fast/Deep) are "Claude 4.7 and later" models, i.e. the
// high-resolution tier: long edge at most 2576 px, at most 4784 visual tokens.
// Tests use the docs' table rows; where the table and the reference code
// disagree (standard tier 2000x1500), the code is followed.
//
// Everything except `resizePng` is pure so it stays unit-testable in node.

import { formatTokens } from './receipt';
import type { ConversationMessage } from './conversation';

/** High-resolution tier (Claude 4.7 and later models). */
export const MAX_EDGE = 2576;
export const MAX_VISUAL_TOKENS = 4784;
/** Claude processes images in 28x28 px patches; one patch = one visual token. */
const PATCH = 28;

export interface Size {
    width: number;
    height: number;
}

/** Visual tokens of an image as sent: one per 28x28 px patch. */
export function imageTokens(width: number, height: number): number {
    return Math.ceil(width / PATCH) * Math.ceil(height / PATCH);
}

/** Python's round(): exact .5 ties go to the even neighbour, as the live API does. */
function roundTiesToEven(value: number): number {
    const floor = Math.floor(value);
    if (value - floor !== 0.5) return Math.round(value);
    return floor % 2 === 0 ? floor : floor + 1;
}

/** The size Claude scales an image to before processing (the docs' reference
 *  `resizedSize`): the largest aspect-preserving size within both the edge and
 *  the token limit. Images that already fit come back unchanged. */
export function claudeSees(
    width: number,
    height: number,
    maxEdge = MAX_EDGE,
    maxTokens = MAX_VISUAL_TOKENS,
): Size {
    const fits = (w: number, h: number): boolean =>
        Math.ceil(w / PATCH) * PATCH <= maxEdge &&
        Math.ceil(h / PATCH) * PATCH <= maxEdge &&
        imageTokens(w, h) <= maxTokens;

    if (fits(width, height)) return { width, height };
    if (height > width) {
        const turned = claudeSees(height, width, maxEdge, maxTokens);
        return { width: turned.height, height: turned.width };
    }
    // Binary search along the long edge; lo always fits, hi never does.
    const aspect = width / height;
    let lo = 1;
    let hi = width;
    while (lo + 1 < hi) {
        const mid = Math.floor((lo + hi) / 2);
        if (fits(mid, Math.max(roundTiesToEven(mid / aspect), 1))) lo = mid;
        else hi = mid;
    }
    return { width: lo, height: Math.max(roundTiesToEven(lo / aspect), 1) };
}

/** List input prices in USD per million tokens, from the `image_prices`
 *  command (Rust `PRICES_PER_MTOK`). null when the model has no known price. */
export interface ImagePrices {
    fast: number | null;
    deep: number | null;
}

/** "0.5¢", "<0.1¢" for an image's input cost. */
export function formatCents(usd: number): string {
    const cents = usd * 100;
    return cents < 0.1 ? '<0.1¢' : `${cents.toFixed(1)}¢`;
}

/** Live label under the selection: "1920×1080 · 2.7k tokens · Fast 0.5¢ ·
 *  Deep 1.3¢"; above Claude's limits "3840×2160 → Claude sees 2576×1449 · …".
 *  A model without a known price is left out, never guessed. */
export function sizeLabel(width: number, height: number, prices: ImagePrices | null): string {
    const seen = claudeSees(width, height);
    const resized = seen.width !== width || seen.height !== height;
    const tokens = imageTokens(seen.width, seen.height);
    const parts = [
        resized
            ? `${width}×${height} → Claude sees ${seen.width}×${seen.height}`
            : `${width}×${height}`,
        `${formatTokens(tokens)} tokens`,
    ];
    if (prices?.fast != null) parts.push(`Fast ${formatCents((tokens * prices.fast) / 1e6)}`);
    if (prices?.deep != null) parts.push(`Deep ${formatCents((tokens * prices.deep) / 1e6)}`);
    return parts.join(' · ');
}

/** Width and height from a base64 PNG's IHDR chunk (bytes 16..24), without
 *  decoding the image. null for anything that is not a PNG. */
export function pngSize(base64: string): Size | null {
    let head: string;
    try {
        head = atob(base64.slice(0, 32)); // 32 base64 chars = the first 24 bytes
    } catch {
        return null;
    }
    if (head.length < 24 || head.slice(1, 4) !== 'PNG' || head.slice(12, 16) !== 'IHDR') return null;
    const u32 = (at: number) =>
        ((head.charCodeAt(at) << 24) >>> 0) +
        (head.charCodeAt(at + 1) << 16) +
        (head.charCodeAt(at + 2) << 8) +
        head.charCodeAt(at + 3);
    const width = u32(16);
    const height = u32(20);
    return width > 0 && height > 0 ? { width, height } : null;
}

/** Scales a base64 PNG to `size` and returns base64 PNG. */
export type PngResizer = (base64: string, size: Size) => Promise<string>;

/** A copy of the conversation for the upload, with every image Claude would
 *  downscale already scaled to what Claude sees, so it carries no pixels the
 *  server discards. The input is never changed: callers keep the originals.
 *  Covers every send: first question, Diff pair, "+ Screenshot", follow-ups,
 *  retries and conversations resumed from history (older full-size images are
 *  scaled when they are sent again). Returns the same array when nothing
 *  needed scaling. An image that cannot be scaled is sent as it is: the API
 *  then downsizes it itself, so the question still gets an answer. */
export async function fitConversation(
    messages: ConversationMessage[],
    resize: PngResizer,
): Promise<ConversationMessage[]> {
    let changed = false;
    const out: ConversationMessage[] = [];
    for (const message of messages) {
        let content = message.content;
        for (let i = 0; i < message.content.length; i++) {
            const block = message.content[i];
            if (block.type !== 'image' || block.source.media_type !== 'image/png') continue;
            const size = pngSize(block.source.data);
            if (!size) continue;
            const target = claudeSees(size.width, size.height);
            if (target.width === size.width && target.height === size.height) continue;
            let data: string;
            try {
                data = await resize(block.source.data, target);
            } catch (err) {
                console.warn('Could not downscale a screenshot; the API will downsize it:', err);
                continue;
            }
            if (content === message.content) content = [...message.content];
            content[i] = { ...block, source: { ...block.source, data } };
        }
        if (content !== message.content) {
            changed = true;
            out.push({ ...message, content });
        } else {
            out.push(message);
        }
    }
    return changed ? out : messages;
}

/** Browser resizer: high-quality canvas downscale, PNG out. */
export const resizePng: PngResizer = async (base64, size) => {
    const img = new Image();
    await new Promise<void>((resolve, reject) => {
        img.onload = () => resolve();
        img.onerror = () => reject(new Error('the screenshot could not be decoded'));
        img.src = `data:image/png;base64,${base64}`;
    });
    const canvas = document.createElement('canvas');
    canvas.width = size.width;
    canvas.height = size.height;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('no 2d canvas context');
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = 'high';
    ctx.drawImage(img, 0, 0, size.width, size.height);
    return canvas.toDataURL('image/png').split(',')[1];
};
