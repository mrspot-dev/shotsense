// "Copy with marks": the original screenshot with Claude's boxes burned in,
// drawn with the same shapes and red as the E marks of the capture overlay
// (createRect + flattenOrder + drawShape), plus a numbered tag per box that
// carries Claude's label, so the image explains itself once it is pasted.

import { createRect, flattenOrder, type Shape } from './annotation';
import { ANNOTATION_COLOR, drawShape } from './drawShape';
import { markRectOnOriginal, type Mark, type Rect } from './marks';

const TAG_FONT = 13; // logical px
const TAG_PAD = 5;
const TAG_HEIGHT = 20;
const MAX_TAG_LABEL = 40;

/** Logical-to-image scale: frames and tags stay readable on 4K captures. */
export function markScale(width: number, height: number): number {
    return Math.max(1, Math.min(width, height) / 700);
}

function loadImage(base64: string): Promise<HTMLImageElement> {
    return new Promise((resolve, reject) => {
        const img = new Image();
        img.onload = () => resolve(img);
        img.onerror = () => reject(new Error('the screenshot could not be decoded'));
        img.src = `data:image/png;base64,${base64}`;
    });
}

function drawTag(ctx: CanvasRenderingContext2D, mark: Mark, r: Rect, k: number, imageWidth: number) {
    const label = mark.label.length > MAX_TAG_LABEL ? `${mark.label.slice(0, MAX_TAG_LABEL - 1)}…` : mark.label;
    const text = label ? `${mark.n}  ${label}` : String(mark.n);
    ctx.save();
    ctx.font = `600 ${TAG_FONT * k}px sans-serif`;
    const w = ctx.measureText(text).width + 2 * TAG_PAD * k;
    const h = TAG_HEIGHT * k;
    // Above the box when there is room, otherwise inside its top edge.
    const x = Math.max(0, Math.min(r.x, imageWidth - w));
    const y = r.y >= h ? r.y - h : r.y;
    ctx.fillStyle = ANNOTATION_COLOR;
    ctx.beginPath();
    if (typeof ctx.roundRect === 'function') ctx.roundRect(x, y, w, h, 3 * k);
    else ctx.rect(x, y, w, h);
    ctx.fill();
    ctx.fillStyle = '#ffffff';
    ctx.textBaseline = 'middle';
    ctx.fillText(text, x + TAG_PAD * k, y + h / 2 + 0.5 * k);
    ctx.restore();
}

/** Base64 PNG of `image` (an original screenshot) with `marks` burned in. */
export async function burnMarks(image: string, marks: Mark[]): Promise<string> {
    const img = await loadImage(image);
    const width = img.naturalWidth;
    const height = img.naturalHeight;
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('no 2d canvas context');
    ctx.drawImage(img, 0, 0);

    const k = markScale(width, height);
    const placed = marks
        .map((mark) => ({ mark, r: markRectOnOriginal(mark.box, { width, height }) }))
        .filter((p): p is { mark: Mark; r: Rect } => p.r !== null);
    // drawShape works in logical px times `dpr`; here logical = image px / k.
    const shapes: Shape[] = placed.map(({ r }) =>
        createRect(r.x / k, r.y / k, (r.x + r.w) / k, (r.y + r.h) / k, ANNOTATION_COLOR),
    );
    for (const shape of flattenOrder(shapes)) drawShape(ctx, shape, k, canvas, 0, 0);
    for (const { mark, r } of placed) drawTag(ctx, mark, r, k, width);

    return canvas.toDataURL('image/png').split(',')[1];
}
