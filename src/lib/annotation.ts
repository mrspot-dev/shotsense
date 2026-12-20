// Pure annotation model + geometry for the capture overlay's edit mode.
// Canvas drawing lives in the component; everything here is deterministic and
// unit-tested. Coordinates are region-local logical pixels (0,0 = top-left of the
// selected region); the component scales them to device pixels when flattening.

export type Tool = "arrow" | "rect" | "text" | "blur";

export interface Point {
  x: number;
  y: number;
}

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface ArrowShape {
  type: "arrow";
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  color: string;
}

export interface RectShape {
  type: "rect";
  x: number;
  y: number;
  w: number;
  h: number;
  color: string;
}

export interface TextShape {
  type: "text";
  x: number;
  y: number;
  text: string;
  color: string;
  size: number;
}

export interface BlurShape {
  type: "blur";
  x: number;
  y: number;
  w: number;
  h: number;
}

export type Shape = ArrowShape | RectShape | TextShape | BlurShape;

// Normalize two corner points into a rect with non-negative width/height, so a
// drag in any direction yields the same rectangle.
export function normalizeRect(x1: number, y1: number, x2: number, y2: number): Rect {
  return {
    x: Math.min(x1, x2),
    y: Math.min(y1, y2),
    w: Math.abs(x2 - x1),
    h: Math.abs(y2 - y1),
  };
}

export function createArrow(
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  color: string,
): ArrowShape {
  return { type: "arrow", x1, y1, x2, y2, color };
}

export function createRect(
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  color: string,
): RectShape {
  const r = normalizeRect(x1, y1, x2, y2);
  return { type: "rect", x: r.x, y: r.y, w: r.w, h: r.h, color };
}

export function createBlur(x1: number, y1: number, x2: number, y2: number): BlurShape {
  const r = normalizeRect(x1, y1, x2, y2);
  return { type: "blur", x: r.x, y: r.y, w: r.w, h: r.h };
}

export function createText(x: number, y: number, color: string, size: number): TextShape {
  return { type: "text", x, y, text: "", color, size };
}

// Straight-line length of an arrow, used to reject accidental micro-drags.
export function arrowLength(a: ArrowShape): number {
  return Math.hypot(a.x2 - a.x1, a.y2 - a.y1);
}

// The two wing points of the arrowhead at the arrow's end. Returns null for a
// zero-length arrow (no defined direction).
export function arrowHeadPoints(
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  size: number,
  spread: number = Math.PI / 7,
): { left: Point; right: Point } | null {
  const dx = x2 - x1;
  const dy = y2 - y1;
  const len = Math.hypot(dx, dy);
  if (len === 0) return null;
  const angle = Math.atan2(dy, dx);
  return {
    left: {
      x: x2 - size * Math.cos(angle - spread),
      y: y2 - size * Math.sin(angle - spread),
    },
    right: {
      x: x2 - size * Math.cos(angle + spread),
      y: y2 - size * Math.sin(angle + spread),
    },
  };
}

// Remove the most recently added shape (simple undo). Returns a new array.
export function removeLast(shapes: Shape[]): Shape[] {
  return shapes.slice(0, -1);
}

// Draw/flatten order. Insertion order preserves each blur's redaction of the
// pixels beneath it (a blur samples and destroys whatever is already on the
// canvas), so the shapes are returned unchanged; the copy stops callers from
// mutating the source array.
export function flattenOrder(shapes: Shape[]): Shape[] {
  return shapes.slice();
}

// Downsampled dimensions for pixelating a blur region. A large blockSize
// collapses the region into few cells — that irreversible detail loss is what
// makes a blur destroy the underlying content. Never returns below 1.
export function downsampleSize(w: number, h: number, blockSize: number): { w: number; h: number } {
  return {
    w: Math.max(1, Math.round(w / blockSize)),
    h: Math.max(1, Math.round(h / blockSize)),
  };
}

// Serialize the in-memory shape list to JSON.
export function serializeShapes(shapes: Shape[]): string {
  return JSON.stringify(shapes);
}

function isFiniteNumber(v: unknown): v is number {
  return typeof v === "number" && Number.isFinite(v);
}

// Validate a parsed value against the shape union — checks the type enum and
// every required field, so a malformed payload never reaches the drawing code.
function isShape(v: unknown): v is Shape {
  if (!v || typeof v !== "object") return false;
  const s = v as Record<string, unknown>;
  switch (s.type) {
    case "arrow":
      return (
        isFiniteNumber(s.x1) &&
        isFiniteNumber(s.y1) &&
        isFiniteNumber(s.x2) &&
        isFiniteNumber(s.y2) &&
        typeof s.color === "string"
      );
    case "rect":
      return (
        isFiniteNumber(s.x) &&
        isFiniteNumber(s.y) &&
        isFiniteNumber(s.w) &&
        isFiniteNumber(s.h) &&
        typeof s.color === "string"
      );
    case "blur":
      return (
        isFiniteNumber(s.x) &&
        isFiniteNumber(s.y) &&
        isFiniteNumber(s.w) &&
        isFiniteNumber(s.h)
      );
    case "text":
      return (
        isFiniteNumber(s.x) &&
        isFiniteNumber(s.y) &&
        typeof s.text === "string" &&
        typeof s.color === "string" &&
        isFiniteNumber(s.size)
      );
    default:
      return false;
  }
}

// Parse JSON back into a shape list, dropping anything that fails validation.
export function deserializeShapes(json: string): Shape[] {
  let parsed: unknown;
  try {
    parsed = JSON.parse(json);
  } catch {
    return [];
  }
  if (!Array.isArray(parsed)) return [];
  return parsed.filter(isShape);
}
