// Cost receipt under each finished answer and the month total in the history.
// Prices live in Rust (api.rs, PRICES_PER_MTOK); this module only formats what
// the backend reports. Pure functions so they stay unit-testable in node.

/** What one finished answer cost, as sent with `response-done`. */
export interface AnswerReceipt {
    /** The model that actually answered (a server-side fallback shows here). */
    model: string;
    inputTokens: number;
    outputTokens: number;
    cacheReadTokens: number;
    cacheWriteTokens: number;
    /** Estimated USD at list prices; null when the model has no known price. */
    costUsd: number | null;
    /** The same answer with every prompt token at the plain input price (no
     *  prompt cache); null when unknown, also on receipts from before 1.2.0. */
    costWithoutCacheUsd: number | null;
}

/** Month total from `get_month_spend`. */
export interface MonthSpend {
    costUsd: number;
    answers: number;
    unpriced: number;
}

const PRICE_NOTE = 'Estimate at Anthropic list prices (as of 2026-10-06)';

function isCount(v: unknown): v is number {
    return typeof v === 'number' && Number.isFinite(v) && v >= 0;
}

/** A receipt from an event payload or stored conversation, or null when the
 *  value is missing or malformed (older answers have none). */
export function parseReceipt(value: unknown): AnswerReceipt | null {
    if (!value || typeof value !== 'object') return null;
    const r = value as Record<string, unknown>;
    if (typeof r.model !== 'string' || !r.model) return null;
    if (!isCount(r.inputTokens) || !isCount(r.outputTokens)) return null;
    const cost = r.costUsd;
    return {
        model: r.model,
        inputTokens: r.inputTokens,
        outputTokens: r.outputTokens,
        cacheReadTokens: isCount(r.cacheReadTokens) ? r.cacheReadTokens : 0,
        cacheWriteTokens: isCount(r.cacheWriteTokens) ? r.cacheWriteTokens : 0,
        costUsd: isCount(cost) ? cost : null,
        costWithoutCacheUsd: isCount(r.costWithoutCacheUsd) ? r.costWithoutCacheUsd : null,
    };
}

/** "claude-opus-5-5" → "Opus 5.5", "claude-haiku-4-5-20251001" → "Haiku 4.5".
 *  Anything that does not look like a Claude model id is shown as it is. */
export function modelLabel(id: string): string {
    const m = /^claude-([a-z]+)-(\d+(?:-\d+)*?)(?:-(\d{8}))?$/.exec(id);
    if (!m) return id;
    const family = m[1].charAt(0).toUpperCase() + m[1].slice(1);
    return `${family} ${m[2].split('-').join('.')}`;
}

/** 420 → "420", 3140 → "3.1k", 12500 → "13k", 1250000 → "1.3M". */
export function formatTokens(n: number): string {
    if (n < 1000) return String(Math.round(n));
    if (n < 10_000) return `${trimZero((n / 1000).toFixed(1))}k`;
    if (n < 1_000_000) return `${Math.round(n / 1000)}k`;
    return `${trimZero((n / 1_000_000).toFixed(1))}M`;
}

function trimZero(s: string): string {
    return s.endsWith('.0') ? s.slice(0, -2) : s;
}

/** "≈ $0.05", "≈ $1.84", "< $0.01" for a positive amount below one cent. */
export function formatUsd(usd: number): string {
    if (usd > 0 && usd < 0.005) return '< $0.01';
    return `≈ $${usd.toFixed(2)}`;
}

/** All prompt tokens: uncached input plus cache reads and writes. */
export function promptTokens(r: AnswerReceipt): number {
    return r.inputTokens + r.cacheReadTokens + r.cacheWriteTokens;
}

/** Whole percent the prompt cache saved on this answer, or null when it read
 *  nothing from the cache or saved less than 1 % (a first follow-up only
 *  writes the cache and costs a little more; the tooltip says so). */
export function cacheSavingPercent(r: AnswerReceipt): number | null {
    if (!r.cacheReadTokens || r.costUsd === null || !r.costWithoutCacheUsd) return null;
    const percent = Math.round((1 - r.costUsd / r.costWithoutCacheUsd) * 100);
    return percent >= 1 ? percent : null;
}

/** "Opus 5 · 3.1k in / 420 out · ≈ $0.03"; with cache hits
 *  "Sonnet 5 · 3.1k in (2.9k cached) / 420 out · ≈ $0.01 · −78%". Without a
 *  known price the amount is left out rather than guessed. */
export function formatReceipt(r: AnswerReceipt): string {
    const cached = r.cacheReadTokens ? ` (${formatTokens(r.cacheReadTokens)} cached)` : '';
    const parts = [
        modelLabel(r.model),
        `${formatTokens(promptTokens(r))} in${cached} / ${formatTokens(r.outputTokens)} out`,
    ];
    if (r.costUsd !== null) parts.push(formatUsd(r.costUsd));
    const saving = cacheSavingPercent(r);
    if (saving !== null) parts.push(`−${saving}%`);
    return parts.join(' · ');
}

/** Tooltip: exact counts, cache split and where the price comes from. */
export function receiptDetail(r: AnswerReceipt): string {
    const n = (v: number) => v.toLocaleString('en-US');
    const lines = [r.model, `Input: ${n(r.inputTokens)} tokens`];
    if (r.cacheReadTokens) lines.push(`Cache read: ${n(r.cacheReadTokens)} tokens`);
    if (r.cacheWriteTokens) lines.push(`Cache write: ${n(r.cacheWriteTokens)} tokens`);
    lines.push(`Output: ${n(r.outputTokens)} tokens`);
    lines.push(r.costUsd === null ? 'No list price known for this model' : `$${r.costUsd.toFixed(4)}. ${PRICE_NOTE}`);
    if ((r.cacheReadTokens || r.cacheWriteTokens) && r.costWithoutCacheUsd !== null) {
        const saving = cacheSavingPercent(r);
        const note =
            saving !== null
                ? ` (saved ${saving}%)`
                : r.cacheReadTokens
                  ? ''
                  : '. Writing the cache costs a little more once; the next follow-ups read it at a tenth of the price';
        lines.push(`Without the prompt cache: $${r.costWithoutCacheUsd.toFixed(4)}${note}`);
    }
    return lines.join('\n');
}

/** "This month: ≈ $1.84 · 37 answers" (+ " · 2 unpriced" when some models
 *  had no known price). */
export function formatMonthSpend(s: MonthSpend): string {
    const answers = `${s.answers} ${s.answers === 1 ? 'answer' : 'answers'}`;
    const cost = s.answers === 0 ? '$0.00' : formatUsd(s.costUsd);
    const parts = [`This month: ${cost}`, answers];
    if (s.unpriced > 0) parts.push(`${s.unpriced} unpriced`);
    return parts.join(' · ');
}

export const MONTH_SPEND_DETAIL =
    `Finished answers this month, including follow-ups. ${PRICE_NOTE}; your Anthropic invoice is authoritative. ` +
    'Interrupted answers are not counted. Deleting history entries does not change this total.';
