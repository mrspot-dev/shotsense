// Claude pings back: when an answer points at places in a screenshot, Claude
// numbers them ① ② in the text and ends the answer with a fenced block
//
//     ```marks
//     1 image 1 [120, 40, 380, 92] Save button
//     2 image 2 [16, 300, 610, 344] Error banner
//     ```
//
// (format asked for in SYSTEM_PROMPT, api.rs). Boxes are [x1, y1, x2, y2],
// top-left and bottom-right corners, in pixels of the image as sent, which is
// claudeSees(original) (vision.ts); images are numbered across the whole
// conversation, starting at 1. The docs ("Coordinates and bounding boxes")
// recommend exactly this: absolute pixel coordinates in the sent image, asked
// for explicitly, rescaled by the resized (not padded) size and clamped first.
//
// The block is never shown: it is cut out while streaming (a line that could
// become its opening fence is held back until it is complete), the finished
// turn stores the clean text plus `marks`, and only the API copy gets the
// block back (forApi), so Claude reads its own earlier answers as it wrote
// them and "②" in a follow-up still means something.
//
// Pure functions only, unit-tested in node.

import type { ConversationMessage, ContentBlock } from './conversation';
import { claudeSees, type Size } from './vision';

export interface Mark {
    /** The number Claude uses in the text (① = 1). */
    n: number;
    /** Conversation-wide image number, 1-based; null = not given (latest image). */
    image: number | null;
    /** [x1, y1, x2, y2] in pixels of the sent image, as Claude wrote it. */
    box: [number, number, number, number];
    label: string;
}

export interface Rect {
    x: number;
    y: number;
    w: number;
    h: number;
}

const MAX_MARKS = 20; // ① .. ⑳ exist as single characters
const MAX_LABEL = 80;
const CIRCLED_ONE = 0x2460;

/** "①" for 1 .. "⑳" for 20; plain digits beyond. */
export function circled(n: number): string {
    return n >= 1 && n <= MAX_MARKS ? String.fromCharCode(CIRCLED_ONE + n - 1) : String(n);
}

const OPEN = /^[ \t]*(`{3,}|~{3,})[ \t]*marks[ \t]*$/;
const NUM = String.raw`(-?\d+(?:\.\d+)?)`;
const LINE = new RegExp(
    String.raw`^\s*(?:(\d{1,2})|([①-⑳]))[.):]?\s*` +
        String.raw`(?:(?:image|img)\s*#?\s*(\d{1,2})\s*[:,]?\s*)?` +
        String.raw`\[\s*${NUM}\s*,\s*${NUM}\s*,\s*${NUM}\s*,\s*${NUM}\s*\]` +
        String.raw`\s*[-–—:]?\s*(.*?)\s*$`,
    'i',
);

/** One block line, or null for anything that is not a valid mark. */
export function parseMarkLine(line: string): Mark | null {
    const m = LINE.exec(line);
    if (!m) return null;
    const n = m[1] ? Number(m[1]) : m[2].charCodeAt(0) - CIRCLED_ONE + 1;
    if (n < 1 || n > MAX_MARKS) return null;
    const image = m[3] ? Number(m[3]) : null;
    if (image !== null && image < 1) return null;
    const box = [m[4], m[5], m[6], m[7]].map(Number) as Mark['box'];
    if (!box.every(Number.isFinite)) return null;
    const label = m[8].replace(/^["'`]+|["'`]+$/g, '').trim().slice(0, MAX_LABEL);
    return { n, image, box, label };
}

interface Block {
    start: number; // index of the opening fence line
    end: number; // index after the closing fence line, or text length when unclosed
    body: string;
    closed: boolean;
}

/** Every ```marks block in `raw`, in order. */
function findBlocks(raw: string): Block[] {
    const blocks: Block[] = [];
    let at = 0;
    while (at < raw.length) {
        // Walk line by line from `at` looking for an opening fence.
        let lineStart = at;
        let found: { start: number; bodyStart: number; fence: string } | null = null;
        while (lineStart <= raw.length) {
            const nl = raw.indexOf('\n', lineStart);
            const lineEnd = nl === -1 ? raw.length : nl;
            const m = OPEN.exec(raw.slice(lineStart, lineEnd).replace(/\r$/, ''));
            if (m) {
                found = { start: lineStart, bodyStart: nl === -1 ? raw.length : nl + 1, fence: m[1] };
                break;
            }
            if (nl === -1) break;
            lineStart = nl + 1;
        }
        if (!found) break;
        const close = new RegExp(String.raw`^[ \t]*${found.fence[0] === '`' ? '`' : '~'}{${found.fence.length},}[ \t]*\r?$`, 'm');
        const rest = raw.slice(found.bodyStart);
        const c = close.exec(rest);
        if (c) {
            const closeEnd = found.bodyStart + c.index + c[0].length;
            const end = raw[closeEnd] === '\n' ? closeEnd + 1 : closeEnd;
            blocks.push({ start: found.start, end, body: rest.slice(0, c.index), closed: true });
            at = end;
        } else {
            blocks.push({ start: found.start, end: raw.length, body: rest, closed: false });
            break;
        }
    }
    return blocks;
}

function cut(raw: string, blocks: Block[]): string {
    let text = '';
    let at = 0;
    for (const b of blocks) {
        text += raw.slice(at, b.start);
        at = b.end;
    }
    text += raw.slice(at);
    // The block sits at the end of the answer: drop the blank lines it leaves.
    return text.replace(/\s+$/, '');
}

/** A last line that may still grow into the opening fence ("`", "```", "```ma"). */
const MAYBE_OPEN = /^[ \t]*(`+|~+)[ \t]*(m|ma|mar|mark|marks)?[ \t]*$/;

/** What the live bubble may show of a stream so far: everything except marks
 *  blocks, open or closed. An unfinished last line that could still turn into
 *  the opening fence is held back until its line ends, so the block never
 *  flashes up (an ordinary code fence waits for its line break, invisibly). */
export function visibleWhileStreaming(raw: string): string {
    const blocks = findBlocks(raw);
    let text = cut(raw, blocks);
    const last = blocks[blocks.length - 1];
    if (!last || last.closed) {
        const tailStart = raw.lastIndexOf('\n') + 1;
        if (tailStart >= (last?.end ?? 0) && MAYBE_OPEN.test(raw.slice(tailStart))) {
            text = cut(raw.slice(0, tailStart), blocks.filter((b) => b.end <= tailStart));
        }
    }
    return text;
}

/** A finished answer: its text without marks blocks, and the marks in them
 *  (first of each number wins; broken lines are skipped; an unclosed block,
 *  e.g. cut off by max_tokens, keeps its complete lines). */
export function splitMarks(raw: string): { text: string; marks: Mark[] } {
    const blocks = findBlocks(raw);
    if (blocks.length === 0) return { text: raw, marks: [] };
    const marks: Mark[] = [];
    for (const b of blocks) {
        for (const line of b.body.split('\n')) {
            const mark = parseMarkLine(line);
            if (mark && !marks.some((m) => m.n === mark.n)) marks.push(mark);
        }
    }
    return { text: cut(raw, blocks), marks: marks.slice(0, MAX_MARKS) };
}

/** The block as Claude wrote it, for the API copy of an earlier answer. */
export function marksBlock(marks: Mark[]): string {
    const lines = marks.map((m) => {
        const image = m.image !== null ? `image ${m.image} ` : '';
        return `${m.n} ${image}[${m.box.join(', ')}] ${m.label}`.trimEnd();
    });
    return ['```marks', ...lines, '```'].join('\n');
}

/** Marks read back from a stored conversation; anything malformed is dropped,
 *  and turns saved before marks existed simply have none. */
export function parseMarks(value: unknown): Mark[] {
    if (!Array.isArray(value)) return [];
    const out: Mark[] = [];
    for (const v of value) {
        if (!v || typeof v !== 'object') continue;
        const { n, image, box, label } = v as Record<string, unknown>;
        if (!Number.isInteger(n) || (n as number) < 1 || (n as number) > MAX_MARKS) continue;
        if (image !== null && !(Number.isInteger(image) && (image as number) >= 1)) continue;
        if (!Array.isArray(box) || box.length !== 4 || !box.every((c) => typeof c === 'number' && Number.isFinite(c))) continue;
        out.push({
            n: n as number,
            image: image as number | null,
            box: box as Mark['box'],
            label: typeof label === 'string' ? label.slice(0, MAX_LABEL) : '',
        });
    }
    return out;
}

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

/** A box in sent-image pixels as a rectangle on the original image: corners
 *  ordered, clamped to the sent image first (the docs call the coordinates
 *  approximate), then scaled by original / sent. null when nothing of the box
 *  lies on the image. */
export function markRect(box: Mark['box'], sent: Size, original: Size): Rect | null {
    const x1 = clamp(Math.min(box[0], box[2]), 0, sent.width);
    const x2 = clamp(Math.max(box[0], box[2]), 0, sent.width);
    const y1 = clamp(Math.min(box[1], box[3]), 0, sent.height);
    const y2 = clamp(Math.max(box[1], box[3]), 0, sent.height);
    if (x2 - x1 < 1 || y2 - y1 < 1) return null;
    const sx = original.width / sent.width;
    const sy = original.height / sent.height;
    return { x: x1 * sx, y: y1 * sy, w: (x2 - x1) * sx, h: (y2 - y1) * sy };
}

/** Same, for an original whose sent size follows from it (every send goes
 *  through claudeSees, see fitConversation). */
export function markRectOnOriginal(box: Mark['box'], original: Size): Rect | null {
    return markRect(box, claudeSees(original.width, original.height), original);
}

/** Base64 data of every image in `messages`, in conversation order. */
export function conversationImages(messages: ConversationMessage[]): string[] {
    const out: string[] = [];
    for (const m of messages) for (const b of m.content) if (b.type === 'image') out.push(b.source.data);
    return out;
}

export interface ShotMarks {
    /** Conversation-wide image number, 1-based. */
    imageNo: number;
    image: string;
    marks: Mark[];
}

/** The marks of assistant turn `index`, grouped by the image they sit on.
 *  Only images sent before that turn count; a mark without an image number
 *  belongs to the latest of them, one naming a missing image is dropped. */
export function turnShots(messages: ConversationMessage[], index: number): ShotMarks[] {
    const marks = messages[index]?.marks;
    if (!marks?.length) return [];
    const images = conversationImages(messages.slice(0, index));
    const shots: ShotMarks[] = [];
    for (const mark of marks) {
        const imageNo = mark.image ?? images.length;
        if (imageNo < 1 || imageNo > images.length) continue;
        let shot = shots.find((s) => s.imageNo === imageNo);
        if (!shot) {
            shot = { imageNo, image: images[imageNo - 1], marks: [] };
            shots.push(shot);
        }
        shot.marks.push(mark);
    }
    return shots.sort((a, b) => a.imageNo - b.imageNo);
}

/** The copy of a conversation that goes to the API: earlier answers get their
 *  marks block back as Claude wrote it, and every image is preceded by
 *  "Image N:", so the numbers in the block are unambiguous (the vision docs
 *  label multiple images the same way). Labelled from the first image on, so
 *  a follow-up that adds a screenshot leaves the earlier turns as they were
 *  sent and the API can read them from the prompt cache (api.rs). Stored
 *  turns, the history JSON and everything copied keep the clean text. */
export function forApi(messages: ConversationMessage[]): ConversationMessage[] {
    let imageNo = 0;
    return messages.map((message) => {
        const { marks, ...turn } = message;
        let content: ContentBlock[] = turn.content;
        if (content.some((b) => b.type === 'image')) {
            content = content.flatMap((b): ContentBlock[] =>
                b.type === 'image' ? [{ type: 'text', text: `Image ${++imageNo}:` }, b] : [b],
            );
        }
        if (turn.role === 'assistant' && marks?.length) {
            const lastText = content.map((b) => b.type).lastIndexOf('text');
            const block = marksBlock(marks);
            content =
                lastText === -1
                    ? [...content, { type: 'text', text: block }]
                    : content.map((b, i) => (i === lastText && b.type === 'text' ? { ...b, text: `${b.text}\n\n${block}` } : b));
        }
        return content === message.content && !marks ? message : { ...turn, content };
    });
}

/** Rendered answer HTML with each ①..⑳ that has a mark wrapped in a focusable
 *  span (hover or focus highlights its box). Only text between tags is
 *  touched, never attributes, code or pre. */
export function linkMarkRefs(html: string, marks: Mark[]): string {
    if (!marks.length) return html;
    const known = new Set(marks.map((m) => m.n));
    let codeDepth = 0;
    return html
        .split(/(<[^>]*>)/)
        .map((part) => {
            if (part.startsWith('<')) {
                const tag = /^<(\/?)(code|pre)\b/i.exec(part);
                if (tag) codeDepth = Math.max(0, codeDepth + (tag[1] ? -1 : 1));
                return part;
            }
            if (codeDepth > 0) return part;
            return part.replace(/[①-⑳]/g, (ch) => {
                const n = ch.charCodeAt(0) - CIRCLED_ONE + 1;
                return known.has(n) ? `<span class="mark-ref" data-mark="${n}" tabindex="0">${ch}</span>` : ch;
            });
        })
        .join('');
}
