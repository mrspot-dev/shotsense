import { describe, expect, it } from 'vitest';
import {
    claudeSees,
    fitConversation,
    formatCents,
    imageTokens,
    pngSize,
    sizeLabel,
    type Size,
} from './vision';
import { appendAssistantTurn, createUserTurn, type ConversationMessage } from './conversation';

/** Base64 of a PNG signature plus IHDR header for the given size (no pixels). */
function pngHeader(width: number, height: number): string {
    const bytes = [
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, // signature
        0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, // IHDR length + type
        (width >>> 24) & 255, (width >>> 16) & 255, (width >>> 8) & 255, width & 255,
        (height >>> 24) & 255, (height >>> 16) & 255, (height >>> 8) & 255, height & 255,
        8, 6, 0, 0, 0,
    ];
    return btoa(String.fromCharCode(...bytes));
}

describe('imageTokens (docs table, high-resolution tier)', () => {
    it.each([
        [200, 200, 64],
        [1000, 1000, 1296],
        [1092, 1092, 1521],
        [1920, 1080, 2691],
        [2000, 1500, 3888],
        [2576, 1449, 4784],
    ])('%ix%i costs %i tokens', (w, h, tokens) => {
        expect(imageTokens(w, h)).toBe(tokens);
    });
});

describe('claudeSees', () => {
    it('leaves images within the high-resolution limits unchanged (docs table)', () => {
        for (const [w, h] of [[200, 200], [1000, 1000], [1092, 1092], [1920, 1080], [2000, 1500]]) {
            expect(claudeSees(w, h)).toEqual({ width: w, height: h });
        }
    });

    it('scales 4K to 2576x1449 (docs table)', () => {
        expect(claudeSees(3840, 2160)).toEqual({ width: 2576, height: 1449 });
    });

    it('matches the standard-tier rows of the docs', () => {
        expect(claudeSees(1920, 1080, 1568, 1568)).toEqual({ width: 1456, height: 819 });
        // The docs table says 1269x952; the docs' reference implementation (stated
        // to match the live API) gives 1270x952, same 1564 tokens. Code wins.
        expect(claudeSees(2000, 1500, 1568, 1568)).toEqual({ width: 1270, height: 952 });
        expect(imageTokens(1270, 952)).toBe(1564);
        expect(claudeSees(3840, 2160, 1568, 1568)).toEqual({ width: 1456, height: 819 });
        expect(imageTokens(1456, 819)).toBe(1560);
        expect(imageTokens(1269, 952)).toBe(1564);
    });

    it('handles the docs A4 scan: token limit on standard, unchanged on high-res', () => {
        expect(claudeSees(1075, 1520, 1568, 1568)).toEqual({ width: 924, height: 1307 });
        expect(claudeSees(1075, 1520)).toEqual({ width: 1075, height: 1520 });
    });

    it('swaps for portrait images', () => {
        expect(claudeSees(2160, 3840)).toEqual({ width: 1449, height: 2576 });
    });

    it('lets the edge limit decide for long strips', () => {
        const s = claudeSees(6000, 300);
        expect(Math.ceil(s.width / 28) * 28).toBeLessThanOrEqual(2576);
        expect(s.width).toBeGreaterThan(2548);
        expect(imageTokens(s.width, s.height)).toBeLessThanOrEqual(4784);
    });

    it('never exceeds either limit for any big screen size', () => {
        for (const [w, h] of [[2560, 1440], [3440, 1440], [5120, 2880], [7680, 4320], [2880, 1800], [3024, 1964]]) {
            const s = claudeSees(w, h);
            expect(imageTokens(s.width, s.height)).toBeLessThanOrEqual(4784);
            expect(Math.max(s.width, s.height)).toBeLessThanOrEqual(2576);
        }
    });
});

describe('sizeLabel', () => {
    const prices = { fast: 2, deep: 5 };

    it('shows size, tokens and both prices for an image Claude sees as is', () => {
        expect(sizeLabel(1920, 1080, prices)).toBe('1920×1080 · 2.7k tokens · Fast 0.5¢ · Deep 1.3¢');
    });

    it('flips to what Claude sees above the limits', () => {
        expect(sizeLabel(3840, 2160, prices)).toBe(
            '3840×2160 → Claude sees 2576×1449 · 4.8k tokens · Fast 1.0¢ · Deep 2.4¢',
        );
    });

    it('leaves out a model without a known price and works without prices', () => {
        expect(sizeLabel(200, 200, { fast: 2, deep: null })).toBe('200×200 · 64 tokens · Fast <0.1¢');
        expect(sizeLabel(200, 200, null)).toBe('200×200 · 64 tokens');
    });

    it('formats cents', () => {
        expect(formatCents(0.005382)).toBe('0.5¢');
        expect(formatCents(0.0005)).toBe('<0.1¢');
    });
});

describe('pngSize', () => {
    it('reads width and height from the IHDR chunk', () => {
        expect(pngSize(pngHeader(3840, 2160))).toEqual({ width: 3840, height: 2160 });
        expect(pngSize(pngHeader(1, 70000))).toEqual({ width: 1, height: 70000 });
    });

    it('returns null for anything that is not a PNG', () => {
        expect(pngSize('')).toBeNull();
        expect(pngSize('not base64 at all!')).toBeNull();
        expect(pngSize(btoa('GIF89a' + '\0'.repeat(30)))).toBeNull();
    });
});

describe('fitConversation', () => {
    const calls: Size[] = [];
    const fakeResize = async (_data: string, size: Size) => {
        calls.push(size);
        return pngHeader(size.width, size.height);
    };

    it('scales only oversized images, everywhere in the conversation, keeping order and receipts', async () => {
        calls.length = 0;
        const small = pngHeader(1920, 1080);
        const big = pngHeader(3840, 2160);
        let messages: ConversationMessage[] = [createUserTurn('compare', [big, small])];
        messages = appendAssistantTurn(messages, 'answer', {
            model: 'claude-opus-5', inputTokens: 1, outputTokens: 2, cacheReadTokens: 0, cacheWriteTokens: 0, costUsd: 0.1, costWithoutCacheUsd: 0.1,
        });
        messages = [...messages, createUserTurn('and now?', pngHeader(2160, 3840))];

        const fitted = await fitConversation(messages, fakeResize);

        expect(calls).toEqual([{ width: 2576, height: 1449 }, { width: 1449, height: 2576 }]);
        const images = fitted.flatMap((m) => m.content).filter((b) => b.type === 'image');
        expect(images.map((b) => b.type === 'image' && pngSize(b.source.data))).toEqual([
            { width: 2576, height: 1449 },
            { width: 1920, height: 1080 },
            { width: 1449, height: 2576 },
        ]);
        expect(fitted[0].content[2]).toEqual({ type: 'text', text: 'compare' });
        expect(fitted[1]).toBe(messages[1]);
        expect(messages[0].content[0]).toEqual(createUserTurn('', big).content[0]); // input untouched
    });

    it('returns the same array when nothing needs scaling', async () => {
        const messages = [createUserTurn('q', pngHeader(1000, 1000))];
        expect(await fitConversation(messages, fakeResize)).toBe(messages);
    });

    it('sends an image as it is when scaling fails', async () => {
        const messages = [createUserTurn('q', pngHeader(3840, 2160))];
        const fitted = await fitConversation(messages, async () => {
            throw new Error('decode failed');
        });
        expect(fitted).toBe(messages);
    });
});
