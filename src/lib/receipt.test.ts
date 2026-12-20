import { describe, expect, it } from 'vitest';
import {
    cacheSavingPercent,
    formatMonthSpend,
    formatReceipt,
    formatTokens,
    formatUsd,
    modelLabel,
    parseReceipt,
    receiptDetail,
    type AnswerReceipt,
} from './receipt';
import {
    appendAssistantTurn,
    createUserTurn,
    restoreConversation,
    serializeConversation,
    turnText,
} from './conversation';

const opus: AnswerReceipt = {
    model: 'claude-opus-5',
    inputTokens: 3100,
    outputTokens: 420,
    cacheReadTokens: 0,
    cacheWriteTokens: 0,
    costUsd: 0.026,
    costWithoutCacheUsd: 0.026,
};

describe('modelLabel', () => {
    it('turns model ids into short names', () => {
        expect(modelLabel('claude-opus-5')).toBe('Opus 5');
        expect(modelLabel('claude-opus-5-5')).toBe('Opus 5.5');
        expect(modelLabel('claude-sonnet-4-6')).toBe('Sonnet 4.6');
        expect(modelLabel('claude-opus-4-8')).toBe('Opus 4.8');
        expect(modelLabel('claude-haiku-4-5-20251001')).toBe('Haiku 4.5');
    });

    it('shows anything unexpected as it is', () => {
        expect(modelLabel('gpt-x')).toBe('gpt-x');
        expect(modelLabel('claude-')).toBe('claude-');
    });
});

describe('formatTokens', () => {
    it('keeps small counts exact and shortens large ones', () => {
        expect(formatTokens(0)).toBe('0');
        expect(formatTokens(420)).toBe('420');
        expect(formatTokens(999)).toBe('999');
        expect(formatTokens(1000)).toBe('1k');
        expect(formatTokens(3140)).toBe('3.1k');
        expect(formatTokens(12_500)).toBe('13k');
        expect(formatTokens(1_250_000)).toBe('1.3M');
    });
});

describe('formatUsd', () => {
    it('marks the amount as an estimate', () => {
        expect(formatUsd(0.026)).toBe('≈ $0.03');
        expect(formatUsd(1.844)).toBe('≈ $1.84');
        expect(formatUsd(0.0012)).toBe('< $0.01');
        expect(formatUsd(0)).toBe('≈ $0.00');
    });
});

describe('formatReceipt', () => {
    it('names the answering model, tokens and cost', () => {
        expect(formatReceipt(opus)).toBe('Opus 5 · 3.1k in / 420 out · ≈ $0.03');
    });

    it('shows the fallback model when it answered', () => {
        expect(formatReceipt({ ...opus, model: 'claude-opus-4-8' })).toBe('Opus 4.8 · 3.1k in / 420 out · ≈ $0.03');
    });

    it('counts cached prompt tokens as input', () => {
        const r = { ...opus, inputTokens: 100, cacheReadTokens: 2900, cacheWriteTokens: 100 };
        expect(formatReceipt(r)).toBe('Opus 5 · 3.1k in (2.9k cached) / 420 out · ≈ $0.03');
        expect(receiptDetail(r)).toContain('Cache read: 2,900 tokens');
        expect(receiptDetail(r)).toContain('Cache write: 100 tokens');
    });

    it('shows the cached share and the saving on a follow-up that read the cache', () => {
        // Sonnet 5, $2/M in, $10/M out: 200 uncached + 2,900 read at 0.1x + 420 out
        // = (400 + 580 + 4,200) / 1M = $0.00518; without the cache (6,200 + 4,200) / 1M = $0.0104.
        const r: AnswerReceipt = {
            model: 'claude-sonnet-5',
            inputTokens: 200,
            outputTokens: 420,
            cacheReadTokens: 2900,
            cacheWriteTokens: 0,
            costUsd: 0.00518,
            costWithoutCacheUsd: 0.0104,
        };
        expect(cacheSavingPercent(r)).toBe(50);
        expect(formatReceipt(r)).toBe('Sonnet 5 · 3.1k in (2.9k cached) / 420 out · ≈ $0.01 · −50%');
        expect(receiptDetail(r)).toContain('Without the prompt cache: $0.0104 (saved 50%)');
        // A long conversation: almost everything read from the cache.
        const long = { ...r, inputTokens: 30, cacheReadTokens: 12_000, outputTokens: 200, costUsd: 0.00446, costWithoutCacheUsd: 0.02606 };
        expect(formatReceipt(long)).toBe('Sonnet 5 · 12k in (12k cached) / 200 out · < $0.01 · −83%');
    });

    it('stays quiet on a first follow-up that only wrote the cache', () => {
        const r = { ...opus, inputTokens: 20, cacheWriteTokens: 3080, costUsd: 0.0298, costWithoutCacheUsd: 0.026 };
        expect(cacheSavingPercent(r)).toBeNull();
        expect(formatReceipt(r)).toBe('Opus 5 · 3.1k in / 420 out · ≈ $0.03');
        expect(receiptDetail(r)).toContain('Without the prompt cache: $0.0260. Writing the cache costs a little more once');
    });

    it('shows no saving on old receipts without the uncached price', () => {
        const r = { ...opus, inputTokens: 100, cacheReadTokens: 3000, costWithoutCacheUsd: null };
        expect(cacheSavingPercent(r)).toBeNull();
        expect(formatReceipt(r)).toBe('Opus 5 · 3.1k in (3k cached) / 420 out · ≈ $0.03');
        expect(receiptDetail(r)).not.toContain('Without the prompt cache');
        expect(receiptDetail(opus)).not.toContain('Without the prompt cache');
    });

    it('never guesses a price for an unknown model', () => {
        const r = { ...opus, model: 'claude-future-9', costUsd: null };
        expect(formatReceipt(r)).toBe('Future 9 · 3.1k in / 420 out');
        expect(formatReceipt(r)).not.toContain('$');
        expect(receiptDetail(r)).toContain('No list price known');
    });

    it('names the price source in the tooltip', () => {
        expect(receiptDetail(opus)).toContain('list prices (as of 2026-10-06)');
        expect(receiptDetail(opus)).toContain('Output: 420 tokens');
    });
});

describe('parseReceipt', () => {
    it('accepts the response-done payload shape', () => {
        expect(parseReceipt({ ...opus })).toEqual(opus);
    });

    it('rejects missing or malformed values', () => {
        expect(parseReceipt(undefined)).toBeNull();
        expect(parseReceipt(null)).toBeNull();
        expect(parseReceipt('x')).toBeNull();
        expect(parseReceipt({ ...opus, model: '' })).toBeNull();
        expect(parseReceipt({ ...opus, inputTokens: -1 })).toBeNull();
        expect(parseReceipt({ ...opus, outputTokens: 'many' })).toBeNull();
    });

    it('treats a missing cost or cache count as unknown or zero', () => {
        const r = parseReceipt({ model: 'claude-opus-5', inputTokens: 1, outputTokens: 2, costUsd: null });
        expect(r).toEqual({ model: 'claude-opus-5', inputTokens: 1, outputTokens: 2, cacheReadTokens: 0, cacheWriteTokens: 0, costUsd: null, costWithoutCacheUsd: null });
    });
});

describe('formatMonthSpend', () => {
    it('sums the month', () => {
        expect(formatMonthSpend({ costUsd: 1.844, answers: 37, unpriced: 0 })).toBe('This month: ≈ $1.84 · 37 answers');
    });

    it('handles one, none and unpriced answers', () => {
        expect(formatMonthSpend({ costUsd: 0.03, answers: 1, unpriced: 0 })).toBe('This month: ≈ $0.03 · 1 answer');
        expect(formatMonthSpend({ costUsd: 0, answers: 0, unpriced: 0 })).toBe('This month: $0.00 · 0 answers');
        expect(formatMonthSpend({ costUsd: 0.5, answers: 4, unpriced: 2 })).toBe('This month: ≈ $0.50 · 4 answers · 2 unpriced');
    });
});

describe('receipts in the stored conversation', () => {
    it('survive a save and resume', () => {
        const messages = appendAssistantTurn([createUserTurn('What is this?', 'IMG')], 'An error dialog.', opus);
        const restored = restoreConversation(serializeConversation(messages));
        expect(restored[1].receipt).toEqual(opus);
        expect(turnText(restored[1])).toBe('An error dialog.');
    });

    it('stay out of the turn text that copy uses', () => {
        const [turn] = appendAssistantTurn([], 'Answer', opus);
        expect(turnText(turn)).toBe('Answer');
    });

    it('are absent on old answers and on turns without one', () => {
        const legacy = JSON.stringify([
            { role: 'user', content: [{ type: 'text', text: 'q' }] },
            { role: 'assistant', content: [{ type: 'text', text: 'a' }] },
        ]);
        const restored = restoreConversation(legacy);
        expect(restored).toHaveLength(2);
        expect(restored[1].receipt).toBeUndefined();
        expect('receipt' in appendAssistantTurn([], 'a', null)[0]).toBe(false);
    });

    it('drop a corrupt receipt but keep the conversation', () => {
        const json = JSON.stringify([
            { role: 'user', content: [{ type: 'text', text: 'q' }] },
            { role: 'assistant', content: [{ type: 'text', text: 'a' }], receipt: { model: 7 } },
        ]);
        const restored = restoreConversation(json);
        expect(restored).toHaveLength(2);
        expect(restored[1].receipt).toBeUndefined();
    });
});
