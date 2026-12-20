import { describe, it, expect } from "vitest";
import { toOverlayRects, pickWindowAt, type WindowRect } from "./windowPick";

const rect = (title: string, x: number, y: number, width: number, height: number): WindowRect => ({
    title,
    x,
    y,
    width,
    height,
});

const ORIGIN = { x: 0, y: 0 };

describe("toOverlayRects", () => {
    it("divides physical pixels by the device pixel ratio", () => {
        const out = toOverlayRects([rect("editor", 200, 100, 800, 600)], ORIGIN, 2, 1920, 1080);
        expect(out).toEqual([{ title: "editor", x: 100, y: 50, width: 400, height: 300 }]);
    });

    it("passes rects through unchanged at dpr 1", () => {
        const out = toOverlayRects([rect("editor", 10, 20, 300, 400)], ORIGIN, 1, 1920, 1080);
        expect(out[0]).toEqual({ title: "editor", x: 10, y: 20, width: 300, height: 400 });
    });

    it("clips a window that hangs off the right and bottom edge", () => {
        const out = toOverlayRects([rect("wide", 1800, 1000, 400, 400)], ORIGIN, 1, 1920, 1080);
        expect(out[0]).toEqual({ title: "wide", x: 1800, y: 1000, width: 120, height: 80 });
    });

    it("clips a window with negative origin instead of keeping it off-canvas", () => {
        const out = toOverlayRects([rect("offleft", -100, -50, 400, 300)], ORIGIN, 1, 1920, 1080);
        expect(out[0]).toEqual({ title: "offleft", x: 0, y: 0, width: 300, height: 250 });
    });

    it("drops windows living on another monitor", () => {
        const out = toOverlayRects(
            [rect("secondary", 1920, 0, 800, 600), rect("far-left", -1600, 0, 800, 600)],
            ORIGIN,
            1,
            1920,
            1080,
        );
        expect(out).toEqual([]);
    });

    it("drops a window touching the edge with zero overlap", () => {
        const out = toOverlayRects([rect("edge", 1920, 500, 300, 300)], ORIGIN, 1, 1920, 1080);
        expect(out).toEqual([]);
    });

    it("preserves z-order", () => {
        const out = toOverlayRects(
            [rect("top", 0, 0, 100, 100), rect("middle", 0, 0, 200, 200), rect("bottom", 0, 0, 300, 300)],
            ORIGIN,
            1,
            1920,
            1080,
        );
        expect(out.map((r) => r.title)).toEqual(["top", "middle", "bottom"]);
    });

    it("returns nothing for a nonsensical dpr", () => {
        expect(toOverlayRects([rect("editor", 0, 0, 100, 100)], ORIGIN, 0, 1920, 1080)).toEqual([]);
    });

    it("shifts by a monitor that sits above the primary", () => {
        const out = toOverlayRects([rect("top-screen", 200, -980, 400, 300)], { x: 0, y: -1080 }, 1, 1920, 1080);
        expect(out).toEqual([{ title: "top-screen", x: 200, y: 100, width: 400, height: 300 }]);
    });

    it("converts on a 125 % monitor right of the primary", () => {
        const out = toOverlayRects([rect("doc", 2020, 125, 1000, 500)], { x: 1920, y: 0 }, 1.25, 2048, 1152);
        expect(out).toEqual([{ title: "doc", x: 80, y: 100, width: 800, height: 400 }]);
    });

    describe("mixed-DPI pair: 150 % laptop left of a 100 % primary", () => {
        const laptop = { x: -2880, y: 0 };
        const windows = [
            rect("laptop-editor", -2000, 300, 1200, 900),
            rect("primary-browser", 100, 100, 800, 600),
            rect("spanning", -400, 200, 1000, 500),
        ];

        it("keeps laptop windows and the laptop part of a spanning window", () => {
            const out = toOverlayRects(windows, laptop, 1.5, 1920, 1200);
            expect(out.map((r) => r.title)).toEqual(["laptop-editor", "spanning"]);
            expect(out[0].x).toBeCloseTo(586.667, 2);
            expect(out[0].y).toBe(200);
            expect(out[0].width).toBeCloseTo(800, 6);
            expect(out[0].height).toBeCloseTo(600, 6);
            expect(out[1].x).toBeCloseTo(1653.333, 2);
            expect(out[1].width).toBeCloseTo(266.667, 2);
            expect(out[1].y).toBeCloseTo(133.333, 2);
            expect(out[1].height).toBeCloseTo(333.333, 2);
        });

        it("keeps primary windows and the primary part of a spanning window", () => {
            const out = toOverlayRects(windows, ORIGIN, 1, 1920, 1080);
            expect(out).toEqual([
                { title: "primary-browser", x: 100, y: 100, width: 800, height: 600 },
                { title: "spanning", x: 0, y: 200, width: 600, height: 500 },
            ]);
        });
    });
});

describe("pickWindowAt", () => {
    // Topmost first, exactly how EnumWindows hands them over.
    const stack = [
        rect("dialog", 400, 300, 200, 150),
        rect("editor", 100, 100, 800, 600),
        rect("desktop", 0, 0, 1920, 1080),
    ];

    it("returns the topmost window covering the point", () => {
        expect(pickWindowAt(stack, 450, 350)?.title).toBe("dialog");
    });

    it("falls through to the window below where the top one does not reach", () => {
        expect(pickWindowAt(stack, 150, 150)?.title).toBe("editor");
        expect(pickWindowAt(stack, 50, 50)?.title).toBe("desktop");
    });

    it("counts the border as a hit", () => {
        expect(pickWindowAt(stack, 400, 300)?.title).toBe("dialog");
        expect(pickWindowAt(stack, 600, 450)?.title).toBe("dialog");
    });

    it("returns null when nothing is under the point", () => {
        expect(pickWindowAt([rect("editor", 100, 100, 200, 200)], 5, 5)).toBeNull();
        expect(pickWindowAt([], 100, 100)).toBeNull();
    });
});
