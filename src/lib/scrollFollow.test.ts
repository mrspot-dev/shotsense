import { describe, expect, it } from 'vitest';
import { compile } from 'svelte/compiler';
import { createFollow, isNearBottom, questionAdded } from './scrollFollow';
import overlaySource from './components/ResponseOverlay.svelte?raw';

describe('isNearBottom', () => {
    it('counts the last few pixels as the bottom', () => {
        expect(isNearBottom({ scrollHeight: 1000, scrollTop: 600, clientHeight: 400 })).toBe(true);
        expect(isNearBottom({ scrollHeight: 1000, scrollTop: 570, clientHeight: 400 })).toBe(true);
    });

    it('a reader who scrolled up is not at the bottom', () => {
        expect(isNearBottom({ scrollHeight: 1000, scrollTop: 400, clientHeight: 400 })).toBe(false);
        expect(isNearBottom({ scrollHeight: 3000, scrollTop: 0, clientHeight: 400 })).toBe(false);
    });

    it('content that does not overflow is at the bottom', () => {
        expect(isNearBottom({ scrollHeight: 300, scrollTop: 0, clientHeight: 400 })).toBe(true);
    });
});

describe('questionAdded', () => {
    it('a new question at the end follows again', () => {
        expect(questionAdded(2, [{ role: 'user' }, { role: 'assistant' }, { role: 'user' }])).toBe(true);
    });

    it('a finished answer or an unchanged conversation does not', () => {
        expect(questionAdded(1, [{ role: 'user' }, { role: 'assistant' }])).toBe(false);
        expect(questionAdded(3, [{ role: 'user' }, { role: 'assistant' }, { role: 'user' }])).toBe(false);
    });
});

// A fake scroll container: scrollTop is clamped like the browser does.
function box(scrollHeight: number, clientHeight = 400) {
    const el = { scrollHeight, clientHeight, top: 0 };
    return {
        el: {
            get scrollHeight() { return el.scrollHeight; },
            get clientHeight() { return el.clientHeight; },
            get scrollTop() { return el.top; },
        },
        set top(v: number) { el.top = Math.max(0, Math.min(v, el.scrollHeight - el.clientHeight)); },
        get top() { return el.top; },
        grow(px: number) { el.scrollHeight += px; this.top = el.top; },
        toEnd() { this.top = el.scrollHeight; },
    };
}

describe('createFollow', () => {
    it('content that grows 60 px between our scroll and its event keeps following', () => {
        const f = createFollow();
        const b = box(1000);
        b.toEnd();
        b.grow(60); // a table row re-rendered before the scroll event arrived
        f.scroll(b.el);
        expect(f.following).toBe(true);
    });

    it('streams code, tables and lists to the end without any reader input', () => {
        const f = createFollow();
        const b = box(300);
        for (const step of [40, 54, 60, 280, 18, 541, 60, 1278, 48]) {
            b.grow(step);
            if (f.following) b.toEnd();
            b.grow(step); // more output lands before the event
            f.scroll(b.el);
        }
        if (f.following) b.toEnd();
        f.scroll(b.el);
        expect(f.following).toBe(true);
        expect(b.el.scrollHeight - b.el.clientHeight - b.top).toBe(0);
    });

    it('a marks image that loads and grows the answer keeps following', () => {
        const f = createFollow();
        const b = box(900);
        b.toEnd();
        f.scroll(b.el);
        b.grow(420); // image loaded
        f.scroll(b.el);
        expect(f.following).toBe(true);
    });

    it('wheel up stops following and the view stays where the reader is', () => {
        const f = createFollow();
        const b = box(2000);
        b.toEnd();
        f.scroll(b.el);
        f.wheel(b.el, -100);
        expect(f.following).toBe(false);
        b.top = b.top - 100;
        f.scroll(b.el);
        b.grow(300);
        expect(f.following).toBe(false);
    });

    it('page up, arrow up and home stop following', () => {
        for (const key of ['PageUp', 'ArrowUp', 'Home']) {
            const f = createFollow();
            const b = box(2000);
            b.toEnd();
            f.key(b.el, key);
            expect(f.following).toBe(false);
        }
        const f = createFollow();
        f.key(box(2000).el, 'a');
        expect(f.following).toBe(true);
    });

    it('dragging the scrollbar or touch up stops following', () => {
        const f = createFollow();
        const b = box(2000);
        b.toEnd();
        f.scroll(b.el);
        b.top = b.top - 200;
        f.scroll(b.el);
        expect(f.following).toBe(false);
    });

    it('back at the bottom follows again', () => {
        const f = createFollow();
        const b = box(2000);
        b.toEnd();
        f.scroll(b.el);
        f.wheel(b.el, -100);
        b.top = 500;
        f.scroll(b.el);
        b.toEnd();
        f.scroll(b.el);
        expect(f.following).toBe(true);
    });

    it('a wheel tick up before the answer overflows does not stop following for good', () => {
        const f = createFollow();
        const b = box(300);
        f.wheel(b.el, -100);
        f.key(b.el, 'PageUp');
        expect(f.following).toBe(true);
        b.grow(900);
        if (f.following) b.toEnd();
        f.scroll(b.el);
        expect(f.following).toBe(true);
        expect(b.top).toBe(800);
    });

    it('content that shrinks (retry, final render) does not count as scrolling up', () => {
        const f = createFollow();
        const b = box(2000);
        b.toEnd();
        f.scroll(b.el);
        b.grow(-900);
        f.scroll(b.el);
        expect(f.following).toBe(true);
    });

    it('resume follows again after a new question', () => {
        const f = createFollow();
        const b = box(2000);
        b.toEnd();
        f.wheel(b.el, -100);
        f.resume();
        expect(f.following).toBe(true);
    });
});

describe('ResponseOverlay auto-scroll', () => {
    // Assigning contentEl.scrollTop inside a `$:` block compiles to
    // $.mutate(contentEl, ...), which re-ran the block every frame and pinned
    // the window to the bottom (1.1.0 to 1.2.0 hand test).
    it('never mutates contentEl, so a reader can scroll up', () => {
        const js = compile(overlaySource, { filename: 'ResponseOverlay.svelte', generate: 'client' }).js.code;
        expect(js).not.toMatch(/\$\.mutate\(\s*contentEl/);
        expect(js).toContain('scrollHeight');
    });
});
