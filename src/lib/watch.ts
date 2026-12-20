// Watch (X in the capture overlay). Rust (watch.rs) captures the region
// every few minutes and compares it locally; only a real change reaches the
// frontend as `watch-changed` with the pair (before, after). This module
// sends that pair with the Compare question through the normal send path
// (request id, downscaled to what Claude sees, receipt, marks), saves the
// answer as an ordinary conversation in History and keeps the conversation
// for the tray's "Open", also when the request failed (checkpoint card with
// Retry). Framework-free apart from injected functions, so it stays
// unit-testable in node.

import type { BlurShape, Shape } from './annotation';
import { BLUR_BLOCK } from './drawShape';
import { appendAssistantTurn, createUserTurn, serializeConversation, type ConversationMessage } from './conversation';
import { toFailure, type RequestFailure } from './checkpoint';
import { forApi, splitMarks } from './marks';
import { parseReceipt } from './receipt';
import { COMPARE_PROMPT } from './stores/templates';

export const WATCH_DEFAULT_MINUTES = 2;
export const WATCH_MIN_MINUTES = 1;
export const WATCH_MAX_MINUTES = 60;

/** The same limits as `clamp_interval` in watch.rs. */
export function clampWatchMinutes(value: unknown): number {
    const n = typeof value === 'number' ? value : Number(value);
    if (!Number.isFinite(n)) return WATCH_DEFAULT_MINUTES;
    return Math.min(WATCH_MAX_MINUTES, Math.max(WATCH_MIN_MINUTES, Math.round(n)));
}

/** The line shown when the overlay closes on X. */
export function watchStartedNotice(minutes: number): string {
    return `Watching this region · checks every ${minutes} min`;
}

/** Shown when a watch request ended and the tray got its notice. */
export function watchResultNotice(watchId: number, failed: boolean): string {
    return failed
        ? `Watch ${watchId}: asking Claude failed and is paused. Open it from the tray to retry.`
        : `Watch ${watchId}: something changed. Open it from the tray.`;
}

/** An area blurred with E, as `BlurRect` in watch.rs: image pixels relative
 *  to the watched region, plus the overlay's pixelation cell. */
export interface WatchBlur {
    x: number;
    y: number;
    width: number;
    height: number;
    cell: number;
}

/** The blurs of the selection (logical px relative to it) for start_watch, so
 *  every watch capture stays blurred like the overlay's own capture. Parts
 *  left of or above the region are cut off; Rust clips the rest. */
export function watchBlurs(shapes: Shape[], scale: number): WatchBlur[] {
    const cell = Math.max(1, Math.round(BLUR_BLOCK * scale));
    return shapes
        .filter((s): s is BlurShape => s.type === 'blur')
        .map((s) => {
            const x = Math.max(0, Math.round(s.x * scale));
            const y = Math.max(0, Math.round(s.y * scale));
            return {
                x,
                y,
                width: Math.round((s.x + s.w) * scale) - x,
                height: Math.round((s.y + s.h) * scale) - y,
                cell,
            };
        })
        .filter((b) => b.width > 0 && b.height > 0);
}

/** History title of a watch conversation; the question sent is COMPARE_PROMPT. */
export function watchHistoryPrompt(watchId: number): string {
    return `Watch ${watchId}: ${COMPARE_PROMPT}`;
}

/** `watch-changed` payload from watch.rs. */
export interface WatchChange {
    watchId: number;
    before: string;
    after: string;
}

/** A finished watch request, kept for the tray's "Open". */
export interface WatchResult {
    watchId: number;
    /** Request id: the tray notice refers to the result by it. */
    token: number;
    /** User turn with both screenshots, plus the answer when there is one. */
    messages: ConversationMessage[];
    model: string;
    /** History row of the conversation; null when failed or not saved. */
    captureId: number | null;
    failure: RequestFailure | null;
    /** The new screenshot (thumbnail and Save target of a retried request). */
    after: string;
    prompt: string;
    /** Set when the answer came but could not be saved to History. */
    saveError?: unknown;
}

type Handler<T> = (event: { payload: T }) => void;

export interface WatchDeps {
    invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
    listen: <T>(event: string, handler: Handler<T>) => Promise<() => void>;
    /** Scales the API copy to what Claude sees (fitConversation + resizePng). */
    fit: (messages: ConversationMessage[]) => Promise<ConversationMessage[]>;
    thumbnail: (base64: string) => Promise<string>;
    nextRequestId: () => number;
    model: string;
    /** How long to wait for `response-done` once the command returned. */
    doneGraceMs?: number;
}

type Ending = { receipt: unknown } | { failure: RequestFailure };

/** Sends one change to Claude in the background. Never throws: every way it
 *  can end is a WatchResult (failure set when no answer came). The UI's own
 *  request is untouched, because stream events are matched by request id. */
export async function runWatchRequest(change: WatchChange, deps: WatchDeps): Promise<WatchResult> {
    const requestId = deps.nextRequestId();
    const prompt = watchHistoryPrompt(change.watchId);
    const messages = [createUserTurn(COMPARE_PROMPT, [change.before, change.after])];
    const result = (over: Partial<WatchResult>): WatchResult => ({
        watchId: change.watchId,
        token: requestId,
        messages,
        model: deps.model,
        captureId: null,
        failure: null,
        after: change.after,
        prompt,
        ...over,
    });

    let text = '';
    let settle: (ending: Ending) => void = () => {};
    const ended = new Promise<Ending>((resolve) => (settle = resolve));
    const unlisten: (() => void)[] = [];
    try {
        unlisten.push(
            await deps.listen<{ requestId: number; text: string }>('response-chunk', ({ payload }) => {
                if (payload.requestId === requestId) text += payload.text;
            }),
            await deps.listen<{ requestId: number; receipt?: unknown }>('response-done', ({ payload }) => {
                if (payload.requestId === requestId) settle({ receipt: payload.receipt });
            }),
            await deps.listen<{ requestId: number } & RequestFailure>('response-error', ({ payload }) => {
                if (payload.requestId === requestId) {
                    settle({ failure: { code: payload.code, message: payload.message } });
                }
            }),
        );

        const fitted = await deps.fit(forApi(messages));
        deps.invoke('send_followup', {
            requestId,
            messagesJson: serializeConversation(fitted),
            model: deps.model,
            maxTokens: 4096,
        }).then(
            // The command returns after the stream; done may still be on its way.
            () => setTimeout(
                () => settle({ failure: { code: 'incomplete', message: 'The answer did not arrive.' } }),
                deps.doneGraceMs ?? 5000,
            ),
            (err) => settle({ failure: toFailure(err) }),
        );

        const ending = await ended;
        if ('failure' in ending) return result({ failure: ending.failure });

        const { text: answer, marks } = splitMarks(text);
        const conversation = appendAssistantTurn(messages, answer, parseReceipt(ending.receipt), marks);
        try {
            const thumb = await deps.thumbnail(change.after);
            const captureId = await deps.invoke<number>('save_capture', {
                screenshotThumb: thumb,
                prompt,
                response: answer,
                model: deps.model,
                conversation: serializeConversation(conversation),
            });
            return result({ messages: conversation, captureId });
        } catch (err) {
            // The answer stays openable from the tray; the caller reports the
            // History problem.
            return result({ messages: conversation, saveError: err });
        }
    } catch (err) {
        return result({ failure: toFailure(err) });
    } finally {
        unlisten.forEach((u) => u());
    }
}

/** Results the tray can still open, newest last; the tray keeps at most
 *  three notices, so a few more than that are enough. */
export const MAX_KEPT_RESULTS = 6;

export function keepResult(list: WatchResult[], result: WatchResult): WatchResult[] {
    return [...list.filter((r) => r.token !== result.token), result].slice(-MAX_KEPT_RESULTS);
}
