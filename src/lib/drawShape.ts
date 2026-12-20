// Canvas drawing for annotation shapes, shared by the capture overlay (E marks,
// flattened into the capture) and the response overlay (Claude's marks burned
// into "Copy with marks"). Geometry stays in the pure, tested annotation.ts.

import { arrowHeadPoints, downsampleSize, type Shape } from './annotation';

/** High-contrast red of every mark, distinct from the blue selection. */
export const ANNOTATION_COLOR = '#ff3b30';
/** Logical px per pixelation cell of a blur. */
export const BLUR_BLOCK = 12;

// Draw one shape into ctx. For blur, `source`/`srcOffX`/`srcOffY` locate the
// pixels to pixelate: the crop canvas at (0,0) when flattening, or the full
// freeze-frame offset by the region origin when previewing.
export function drawShape(
    ctx: CanvasRenderingContext2D,
    shape: Shape,
    dpr: number,
    source: CanvasImageSource,
    srcOffX: number,
    srcOffY: number,
) {
    if (shape.type === 'blur') {
        const dx = Math.round(shape.x * dpr);
        const dy = Math.round(shape.y * dpr);
        const dw = Math.max(1, Math.round(shape.w * dpr));
        const dh = Math.max(1, Math.round(shape.h * dpr));
        const small = downsampleSize(dw, dh, BLUR_BLOCK * dpr);

        const tmp = document.createElement('canvas');
        tmp.width = small.w;
        tmp.height = small.h;
        const tctx = tmp.getContext('2d');
        if (!tctx) return;
        // Downscale the source region, then upscale it back with smoothing off
        // — the discarded detail cannot be recovered from the output.
        tctx.imageSmoothingEnabled = true;
        tctx.drawImage(source, srcOffX + dx, srcOffY + dy, dw, dh, 0, 0, small.w, small.h);
        ctx.imageSmoothingEnabled = false;
        ctx.drawImage(tmp, 0, 0, small.w, small.h, dx, dy, dw, dh);
        ctx.imageSmoothingEnabled = true;
        return;
    }

    ctx.save();
    ctx.scale(dpr, dpr); // draw in logical coords
    if (shape.type === 'rect') {
        ctx.strokeStyle = shape.color;
        ctx.lineWidth = 3;
        ctx.strokeRect(shape.x, shape.y, shape.w, shape.h);
    } else if (shape.type === 'arrow') {
        const head = arrowHeadPoints(shape.x1, shape.y1, shape.x2, shape.y2, 16);
        ctx.strokeStyle = shape.color;
        ctx.fillStyle = shape.color;
        ctx.lineWidth = 3;
        ctx.lineCap = 'round';
        ctx.beginPath();
        ctx.moveTo(shape.x1, shape.y1);
        ctx.lineTo(shape.x2, shape.y2);
        ctx.stroke();
        if (head) {
            ctx.beginPath();
            ctx.moveTo(shape.x2, shape.y2);
            ctx.lineTo(head.left.x, head.left.y);
            ctx.lineTo(head.right.x, head.right.y);
            ctx.closePath();
            ctx.fill();
        }
    } else if (shape.type === 'text') {
        ctx.fillStyle = shape.color;
        ctx.font = `${shape.size}px sans-serif`;
        ctx.textBaseline = 'top';
        ctx.fillText(shape.text, shape.x, shape.y);
    }
    ctx.restore();
}
