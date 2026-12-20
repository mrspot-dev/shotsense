/**
 * Coordinate conversions for the captured monitor.
 *
 * The freeze-frame is the monitor under the cursor at hotkey time. Its image
 * is in physical pixels with (0,0) at that monitor's top-left corner. The
 * overlay window covers exactly that monitor, so an overlay (CSS) coordinate
 * times the overlay's scale factor is an image pixel. Monitors can sit left
 * of or above the primary (negative origin) and each can have its own scale.
 */

/** The captured monitor in physical virtual-desktop pixels, as sent by Rust. */
export interface MonitorInfo {
    x: number;
    y: number;
    width: number;
    height: number;
    scaleFactor: number;
}

export interface Region {
    x: number;
    y: number;
    w: number;
    h: number;
}

/** A remembered region: physical pixels relative to the monitor it was taken on. */
export interface StoredRegion {
    monitor: { x: number; y: number; width: number; height: number };
    rect: Region;
}

/** Overlay region to a crop rectangle in image pixels, clamped to the image. */
export function toImageRect(r: Region, scale: number, imageWidth: number, imageHeight: number): Region {
    const x = Math.max(0, Math.round(r.x * scale));
    const y = Math.max(0, Math.round(r.y * scale));
    return {
        x,
        y,
        w: Math.max(1, Math.min(Math.round(r.w * scale), imageWidth - x)),
        h: Math.max(1, Math.min(Math.round(r.h * scale), imageHeight - y)),
    };
}

/** Overlay point to physical virtual-desktop coordinates, for the coordinate label. */
export function toScreenPoint(x: number, y: number, monitor: MonitorInfo, scale: number): { x: number; y: number } {
    return { x: monitor.x + Math.round(x * scale), y: monitor.y + Math.round(y * scale) };
}

export function storeRegion(r: Region, monitor: MonitorInfo, scale: number): StoredRegion {
    return {
        monitor: { x: monitor.x, y: monitor.y, width: monitor.width, height: monitor.height },
        rect: {
            x: Math.round(r.x * scale),
            y: Math.round(r.y * scale),
            w: Math.round(r.w * scale),
            h: Math.round(r.h * scale),
        },
    };
}

/**
 * The stored region in overlay coordinates on `monitor`, or null when it was
 * taken on another monitor or is malformed. The pre-1.0 format carried no
 * monitor and is treated as no stored region.
 */
export function restoreRegion(stored: unknown, monitor: MonitorInfo, scale: number): Region | null {
    if (!stored || typeof stored !== 'object' || !(scale > 0)) return null;
    const { monitor: m, rect: r } = stored as Partial<StoredRegion>;
    if (!m || !r) return null;
    if (m.x !== monitor.x || m.y !== monitor.y || m.width !== monitor.width || m.height !== monitor.height) {
        return null;
    }
    if (![r.x, r.y, r.w, r.h].every(Number.isFinite)) return null;
    return { x: r.x / scale, y: r.y / scale, w: r.w / scale, h: r.h / scale };
}

/** Where the size label goes, in overlay pixels: centred below the selection;
 *  above it (clear of the coordinate label) when there is no room below; inside
 *  its bottom edge only when the selection fills the height. Always kept
 *  completely inside the viewport. */
export function placeSizeLabel(
    sel: Region,
    label: { w: number; h: number },
    view: { w: number; h: number },
): { left: number; top: number } {
    const EDGE = 4; // distance to the viewport edge
    const GAP = 8; // distance to the selection
    const ABOVE = 30; // room the coordinate label takes above the selection
    const clamp = (v: number, max: number) => Math.max(EDGE, Math.min(v, max - EDGE));
    const left = clamp(sel.x + sel.w / 2 - label.w / 2, view.w - label.w);
    let top = sel.y + sel.h + GAP;
    if (top + label.h > view.h - EDGE) {
        top = sel.y - ABOVE - label.h;
        if (top < EDGE) top = Math.min(sel.y + sel.h, view.h) - GAP - label.h;
    }
    return { left, top: clamp(top, view.h - label.h) };
}
