import { describe, it, expect } from "vitest";
import { toImageRect, toScreenPoint, storeRegion, restoreRegion, placeSizeLabel, type MonitorInfo } from "./monitor";

const monitor = (x: number, y: number, width: number, height: number, scaleFactor: number): MonitorInfo => ({
    x,
    y,
    width,
    height,
    scaleFactor,
});

// Mixed-DPI desk: a 150 % laptop left of a 100 % primary, and a 125 % screen above.
const laptop = monitor(-2880, 0, 2880, 1800, 1.5);
const primary = monitor(0, 0, 1920, 1080, 1);
const above = monitor(0, -1440, 2560, 1440, 1.25);

describe("toImageRect", () => {
    it("scales overlay coordinates by 1.5", () => {
        expect(toImageRect({ x: 100, y: 50, w: 200, h: 100 }, 1.5, 2880, 1800)).toEqual({
            x: 150,
            y: 75,
            w: 300,
            h: 150,
        });
    });

    it("scales overlay coordinates by 1.25 and rounds to whole pixels", () => {
        expect(toImageRect({ x: 10.4, y: 20, w: 99, h: 33 }, 1.25, 2560, 1440)).toEqual({
            x: 13,
            y: 25,
            w: 124,
            h: 41,
        });
    });

    it("clamps a region hanging off the image edge", () => {
        // 1920 logical px on a 2880 px image at 1.5: the right edge is 2880.
        expect(toImageRect({ x: 1800, y: 1150, w: 200, h: 100 }, 1.5, 2880, 1800)).toEqual({
            x: 2700,
            y: 1725,
            w: 180,
            h: 75,
        });
    });

    it("never starts left of the image", () => {
        expect(toImageRect({ x: -5, y: -5, w: 50, h: 50 }, 1, 1920, 1080)).toEqual({ x: 0, y: 0, w: 50, h: 50 });
    });
});

describe("toScreenPoint", () => {
    it("adds a negative monitor origin", () => {
        expect(toScreenPoint(100, 40, laptop, 1.5)).toEqual({ x: -2880 + 150, y: 60 });
    });

    it("works for a monitor above the primary at 1.25", () => {
        expect(toScreenPoint(80, 80, above, 1.25)).toEqual({ x: 100, y: -1440 + 100 });
    });

    it("is the plain pixel position on the primary", () => {
        expect(toScreenPoint(10, 20, primary, 1)).toEqual({ x: 10, y: 20 });
    });
});

describe("storeRegion / restoreRegion", () => {
    it("round-trips on the same monitor at 1.5", () => {
        const stored = storeRegion({ x: 100, y: 50, w: 200, h: 100 }, laptop, 1.5);
        expect(stored).toEqual({
            monitor: { x: -2880, y: 0, width: 2880, height: 1800 },
            rect: { x: 150, y: 75, w: 300, h: 150 },
        });
        expect(restoreRegion(JSON.parse(JSON.stringify(stored)), laptop, 1.5)).toEqual({
            x: 100,
            y: 50,
            w: 200,
            h: 100,
        });
    });

    it("keeps the same physical pixels when the scale of that monitor changed", () => {
        const stored = storeRegion({ x: 80, y: 80, w: 800, h: 400 }, above, 1.25);
        const restored = restoreRegion(stored, above, 1.5)!;
        expect(toImageRect(restored, 1.5, 2560, 1440)).toEqual({ x: 100, y: 100, w: 1000, h: 500 });
    });

    it("refuses a region from the other monitor of a mixed-DPI pair", () => {
        const onLaptop = storeRegion({ x: 100, y: 50, w: 200, h: 100 }, laptop, 1.5);
        expect(restoreRegion(onLaptop, primary, 1)).toBeNull();
        const onPrimary = storeRegion({ x: 100, y: 50, w: 200, h: 100 }, primary, 1);
        expect(restoreRegion(onPrimary, laptop, 1.5)).toBeNull();
    });

    it("refuses a monitor with the same origin but a different size", () => {
        const stored = storeRegion({ x: 0, y: 0, w: 10, h: 10 }, primary, 1);
        expect(restoreRegion(stored, monitor(0, 0, 2560, 1440, 1), 1)).toBeNull();
    });

    it("treats the pre-1.0 format and garbage as no stored region", () => {
        expect(restoreRegion({ x: 1, y: 2, w: 3, h: 4 }, primary, 1)).toBeNull();
        expect(restoreRegion(null, primary, 1)).toBeNull();
        expect(restoreRegion("x", primary, 1)).toBeNull();
        expect(
            restoreRegion({ monitor: { x: 0, y: 0, width: 1920, height: 1080 }, rect: { x: "a" } }, primary, 1),
        ).toBeNull();
    });
});

describe("placeSizeLabel", () => {
    const view = { w: 1920, h: 1080 };
    const label = { w: 420, h: 22 };
    const inside = (p: { left: number; top: number }) => {
        expect(p.left).toBeGreaterThanOrEqual(0);
        expect(p.top).toBeGreaterThanOrEqual(0);
        expect(p.left + label.w).toBeLessThanOrEqual(view.w);
        expect(p.top + label.h).toBeLessThanOrEqual(view.h);
    };

    it("centres the label below the selection when it fits", () => {
        expect(placeSizeLabel({ x: 700, y: 300, w: 500, h: 200 }, label, view)).toEqual({ left: 740, top: 508 });
    });

    it("keeps a label for a small selection at the left edge on screen", () => {
        const p = placeSizeLabel({ x: 5, y: 500, w: 35, h: 30 }, label, view);
        inside(p);
        expect(p.left).toBe(4);
        expect(p.top).toBe(538); // still below, not over the selection
    });

    it("keeps it on screen at the right edge", () => {
        const p = placeSizeLabel({ x: 1850, y: 400, w: 65, h: 60 }, label, view);
        inside(p);
        expect(p.left).toBe(1920 - 4 - 420);
    });

    it("moves above the selection, clear of the coordinate label, at the bottom edge", () => {
        const sel = { x: 1880, y: 1040, w: 30, h: 30 };
        const p = placeSizeLabel(sel, label, view);
        inside(p);
        expect(p.top + label.h).toBeLessThanOrEqual(sel.y - 30);
    });

    it("goes inside the selection only when it fills the whole height", () => {
        const p = placeSizeLabel({ x: 0, y: 0, w: 1920, h: 1080 }, label, view);
        inside(p);
        expect(p).toEqual({ left: 750, top: 1080 - 8 - 22 });
    });

    it("pins a label wider than the screen to the left edge", () => {
        expect(placeSizeLabel({ x: 100, y: 100, w: 10, h: 10 }, { w: 3000, h: 22 }, view).left).toBe(4);
    });
});
