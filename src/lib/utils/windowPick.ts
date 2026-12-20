/**
 * Geometry for window-capture mode.
 *
 * The Rust side hands over window rectangles in physical virtual-desktop
 * pixels, in Z-order with the topmost window first. The freeze-frame the user
 * sees is one monitor, so rectangles are shifted by that monitor's origin,
 * divided by its scale, and clipped against the frame; whatever sits on
 * another monitor drops out.
 */

export interface WindowRect {
    title: string;
    x: number;
    y: number;
    width: number;
    height: number;
}

/**
 * Convert physical-pixel rects to overlay coordinates of the monitor whose
 * top-left corner is `origin`, and clip to the frame. Z-order is preserved.
 * Rects that do not overlap the frame are dropped.
 */
export function toOverlayRects(
    rects: WindowRect[],
    origin: { x: number; y: number },
    scale: number,
    frameWidth: number,
    frameHeight: number,
): WindowRect[] {
    if (scale <= 0) return [];

    const out: WindowRect[] = [];
    for (const r of rects) {
        const x = r.x - origin.x;
        const y = r.y - origin.y;
        const left = Math.max(0, x / scale);
        const top = Math.max(0, y / scale);
        const right = Math.min(frameWidth, (x + r.width) / scale);
        const bottom = Math.min(frameHeight, (y + r.height) / scale);

        const width = right - left;
        const height = bottom - top;
        if (width <= 0 || height <= 0) continue;

        out.push({ title: r.title, x: left, y: top, width, height });
    }
    return out;
}

/**
 * Pick the window under a point. Input must be in Z-order, topmost first,
 * so the first rect containing the point wins — that is the one the user
 * actually sees there.
 */
export function pickWindowAt(rects: WindowRect[], x: number, y: number): WindowRect | null {
    for (const r of rects) {
        if (x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height) {
            return r;
        }
    }
    return null;
}
