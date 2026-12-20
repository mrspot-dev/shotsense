import { describe, it, expect } from "vitest";
import {
  normalizeRect,
  createArrow,
  createRect,
  createBlur,
  createText,
  arrowLength,
  arrowHeadPoints,
  removeLast,
  flattenOrder,
  downsampleSize,
  serializeShapes,
  deserializeShapes,
  type Shape,
} from "./annotation";

const COLOR = "#ff3b30";

describe("normalizeRect", () => {
  it("yields non-negative width/height regardless of drag direction", () => {
    const forward = normalizeRect(10, 20, 40, 60);
    const backward = normalizeRect(40, 60, 10, 20);
    expect(forward).toEqual({ x: 10, y: 20, w: 30, h: 40 });
    // A drag up-and-left must produce the same rectangle as down-and-right.
    expect(backward).toEqual(forward);
  });

  it("handles a mixed-direction drag", () => {
    expect(normalizeRect(40, 20, 10, 60)).toEqual({ x: 10, y: 20, w: 30, h: 40 });
  });
});

describe("shape factories", () => {
  it("createRect normalizes corners", () => {
    expect(createRect(40, 60, 10, 20, COLOR)).toEqual({
      type: "rect",
      x: 10,
      y: 20,
      w: 30,
      h: 40,
      color: COLOR,
    });
  });

  it("createBlur normalizes corners and carries no color", () => {
    expect(createBlur(40, 60, 10, 20)).toEqual({ type: "blur", x: 10, y: 20, w: 30, h: 40 });
  });

  it("createArrow preserves direction (start and end are not normalized)", () => {
    expect(createArrow(40, 60, 10, 20, COLOR)).toEqual({
      type: "arrow",
      x1: 40,
      y1: 60,
      x2: 10,
      y2: 20,
      color: COLOR,
    });
  });

  it("createText starts empty", () => {
    expect(createText(5, 7, COLOR, 18)).toEqual({
      type: "text",
      x: 5,
      y: 7,
      text: "",
      color: COLOR,
      size: 18,
    });
  });
});

describe("arrowLength", () => {
  it("measures the straight-line distance", () => {
    expect(arrowLength(createArrow(0, 0, 3, 4, COLOR))).toBe(5);
    expect(arrowLength(createArrow(10, 10, 10, 10, COLOR))).toBe(0);
  });
});

describe("arrowHeadPoints", () => {
  it("returns null for a zero-length arrow", () => {
    expect(arrowHeadPoints(5, 5, 5, 5, 12)).toBeNull();
  });

  it("places both wings behind the tip for a horizontal arrow", () => {
    const head = arrowHeadPoints(0, 0, 100, 0, 12);
    expect(head).not.toBeNull();
    // Pointing right: both wings sit to the left of the tip (x < 100) and are
    // mirrored across the arrow axis (equal x, opposite y).
    expect(head!.left.x).toBeLessThan(100);
    expect(head!.right.x).toBeLessThan(100);
    expect(head!.left.x).toBeCloseTo(head!.right.x, 6);
    expect(head!.left.y).toBeCloseTo(-head!.right.y, 6);
    expect(head!.left.y).not.toBeCloseTo(0, 3);
  });

  it("keeps each wing at the requested distance from the tip", () => {
    const size = 20;
    const head = arrowHeadPoints(10, 10, 40, 50, size)!;
    const dl = Math.hypot(head.left.x - 40, head.left.y - 50);
    const dr = Math.hypot(head.right.x - 40, head.right.y - 50);
    expect(dl).toBeCloseTo(size, 6);
    expect(dr).toBeCloseTo(size, 6);
  });
});

describe("removeLast", () => {
  it("drops the most recent shape without mutating the input", () => {
    const shapes: Shape[] = [createRect(0, 0, 1, 1, COLOR), createBlur(2, 2, 3, 3)];
    const out = removeLast(shapes);
    expect(out).toHaveLength(1);
    expect(out[0].type).toBe("rect");
    expect(shapes).toHaveLength(2);
  });

  it("is a no-op on an empty list", () => {
    expect(removeLast([])).toEqual([]);
  });
});

describe("flattenOrder", () => {
  it("preserves insertion order and returns a fresh array", () => {
    const shapes: Shape[] = [
      createBlur(0, 0, 10, 10),
      createArrow(0, 0, 5, 5, COLOR),
      createText(1, 1, COLOR, 16),
    ];
    const out = flattenOrder(shapes);
    expect(out).toEqual(shapes);
    expect(out).not.toBe(shapes);
  });
});

describe("downsampleSize", () => {
  it("collapses a region into a coarse grid", () => {
    // A 300x120 region at a 12px block becomes 25x10 cells — heavy, irreversible
    // pixelation of the underlying content.
    expect(downsampleSize(300, 120, 12)).toEqual({ w: 25, h: 10 });
  });

  it("never drops below one cell even for tiny regions", () => {
    expect(downsampleSize(4, 4, 12)).toEqual({ w: 1, h: 1 });
    expect(downsampleSize(0, 0, 12)).toEqual({ w: 1, h: 1 });
  });
});

describe("serialize/deserialize", () => {
  it("round-trips a mixed shape list", () => {
    const shapes: Shape[] = [
      createArrow(1, 2, 3, 4, COLOR),
      createRect(5, 6, 7, 8, COLOR),
      createBlur(9, 10, 11, 12),
      { type: "text", x: 1, y: 1, text: "hi", color: COLOR, size: 18 },
    ];
    expect(deserializeShapes(serializeShapes(shapes))).toEqual(shapes);
  });

  it("drops entries with an unknown type", () => {
    const json = JSON.stringify([
      { type: "circle", x: 0, y: 0, r: 5 },
      { type: "rect", x: 1, y: 2, w: 3, h: 4, color: COLOR },
    ]);
    const out = deserializeShapes(json);
    expect(out).toHaveLength(1);
    expect(out[0].type).toBe("rect");
  });

  it("drops entries missing required fields", () => {
    const json = JSON.stringify([{ type: "rect", x: 1, y: 2, color: COLOR }]);
    expect(deserializeShapes(json)).toEqual([]);
  });

  it("returns an empty list for malformed or non-array JSON", () => {
    expect(deserializeShapes("not json")).toEqual([]);
    expect(deserializeShapes('{"type":"rect"}')).toEqual([]);
  });
});
