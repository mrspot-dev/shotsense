import { describe, it, expect } from 'vitest';
import {
    clampWatchMinutes,
    keepResult,
    MAX_KEPT_RESULTS,
    runWatchRequest,
    watchHistoryPrompt,
    watchBlurs,
    watchResultNotice,
    watchStartedNotice,
    type WatchDeps,
    type WatchResult,
} from './watch';
import { COMPARE_PROMPT } from './stores/templates';
import { restoreConversation, type ConversationMessage } from './conversation';

type Handler = (event: { payload: any }) => void;

/** Fake Tauri bridge: listeners by event name, `send_followup` streams the
 *  scripted answer for its own request id (plus noise for another id). */
function bridge(script: {
    answer?: string;
    fail?: unknown;
    errorEvent?: { code: string; message: string };
    saveFails?: boolean;
    noDone?: boolean;
}) {
    const handlers: Record<string, Handler[]> = {};
    const calls: { cmd: string; args?: Record<string, unknown> }[] = [];
    let unlistened = 0;
    const emit = (event: string, payload: unknown) => (handlers[event] ?? []).forEach((h) => h({ payload }));
    const deps: WatchDeps = {
        listen: async <T,>(event: string, handler: (e: { payload: T }) => void) => {
            (handlers[event] ??= []).push(handler as Handler);
            return () => {
                unlistened++;
                handlers[event] = handlers[event].filter((h) => h !== handler);
            };
        },
        invoke: async <T,>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
            calls.push({ cmd, args });
            if (cmd === 'send_followup') {
                const id = args!.requestId as number;
                if (script.fail) throw script.fail;
                // Another request's stream must not leak into the watch answer.
                emit('response-chunk', { requestId: id + 1000, text: 'NOT MINE ' });
                if (script.errorEvent) {
                    emit('response-error', { requestId: id, ...script.errorEvent });
                    throw script.errorEvent;
                }
                const answer = script.answer ?? '';
                for (let i = 0; i < answer.length; i += 5) {
                    emit('response-chunk', { requestId: id, text: answer.slice(i, i + 5) });
                }
                if (!script.noDone) {
                    emit('response-done', {
                        requestId: id,
                        receipt: { model: 'claude-sonnet-5', inputTokens: 3000, outputTokens: 120, costUsd: 0.0108 },
                    });
                }
                return undefined as T;
            }
            if (cmd === 'save_capture') {
                if (script.saveFails) throw 'database is locked';
                return 41 as T;
            }
            return undefined as T;
        },
        fit: async (messages: ConversationMessage[]) => {
            calls.push({ cmd: 'fit', args: { count: messages.length } });
            return messages;
        },
        thumbnail: async (b64: string) => `thumb:${b64}`,
        nextRequestId: () => 500,
        model: 'sonnet',
        doneGraceMs: 10,
    };
    return { deps, calls, unlistenedCount: () => unlistened };
}

const change = { watchId: 2, before: 'BEFORE', after: 'AFTER' };

describe('watch settings and texts', () => {
    it('clamps the interval to 1-60 minutes, default 2', () => {
        expect(clampWatchMinutes(2)).toBe(2);
        expect(clampWatchMinutes(0)).toBe(1);
        expect(clampWatchMinutes(-5)).toBe(1);
        expect(clampWatchMinutes(240)).toBe(60);
        expect(clampWatchMinutes('5')).toBe(5);
        expect(clampWatchMinutes(2.6)).toBe(3);
        expect(clampWatchMinutes(undefined)).toBe(2);
        expect(clampWatchMinutes('abc')).toBe(2);
    });

    it('says what the watch does when it starts', () => {
        expect(watchStartedNotice(2)).toBe('Watching this region · checks every 2 min');
        expect(watchResultNotice(1, false)).toBe('Watch 1: something changed. Open it from the tray.');
        expect(watchResultNotice(3, true)).toBe('Watch 3: asking Claude failed and is paused. Open it from the tray to retry.');
    });
});

describe('runWatchRequest', () => {
    it('sends the pair with the Compare question and saves the answer to History', async () => {
        const answer = 'The build badge ① turned green.\n\n```marks\n1 image 2 [10, 10, 90, 40] Build badge\n```';
        const { deps, calls, unlistenedCount } = bridge({ answer });
        const r = await runWatchRequest(change, deps);

        const send = calls.find((c) => c.cmd === 'send_followup')!;
        expect(send.args!.requestId).toBe(500);
        expect(send.args!.model).toBe('sonnet');
        const sent = restoreConversation(send.args!.messagesJson as string);
        expect(sent).toHaveLength(1);
        const blocks = sent[0].content.map((b) => (b.type === 'image' ? b.source.data : b.text));
        // Two images, so forApi numbers them; before comes first.
        expect(blocks).toEqual(['Image 1:', 'BEFORE', 'Image 2:', 'AFTER', COMPARE_PROMPT]);
        expect(calls.some((c) => c.cmd === 'fit')).toBe(true);

        expect(r.failure).toBeNull();
        expect(r.captureId).toBe(41);
        expect(r.token).toBe(500);
        expect(r.messages).toHaveLength(2);
        const reply = r.messages[1];
        expect(reply.content[0]).toEqual({ type: 'text', text: 'The build badge ① turned green.' });
        expect(reply.marks?.[0]).toMatchObject({ n: 1, image: 2, label: 'Build badge' });
        expect(reply.receipt?.costUsd).toBe(0.0108);

        const save = calls.find((c) => c.cmd === 'save_capture')!;
        expect(save.args!.prompt).toBe(watchHistoryPrompt(2));
        expect(save.args!.screenshotThumb).toBe('thumb:AFTER');
        expect(save.args!.response).toBe('The build badge ① turned green.');
        expect(restoreConversation(save.args!.conversation as string)).toHaveLength(2);
        expect(unlistenedCount()).toBe(3);
    });

    it('keeps the failed request for the checkpoint card instead of throwing', async () => {
        const { deps, calls } = bridge({
            errorEvent: { code: 'overloaded', message: 'Claude is overloaded right now. Try again in a moment.' },
        });
        const r = await runWatchRequest(change, deps);
        expect(r.failure).toEqual({ code: 'overloaded', message: 'Claude is overloaded right now. Try again in a moment.' });
        expect(r.captureId).toBeNull();
        // The conversation ends in the user turn, so Retry can resend it.
        expect(r.messages).toHaveLength(1);
        expect(r.messages[0].role).toBe('user');
        expect(r.after).toBe('AFTER');
        expect(calls.some((c) => c.cmd === 'save_capture')).toBe(false);
    });

    it('turns a rejected command (no key) into a failure', async () => {
        const { deps } = bridge({ fail: { code: 'no_key', message: 'No API key is set.' } });
        const r = await runWatchRequest(change, deps);
        expect(r.failure).toEqual({ code: 'no_key', message: 'No API key is set.' });
    });

    it('does not hang when the command returns without a finished answer', async () => {
        const { deps } = bridge({ answer: 'partial', noDone: true });
        const r = await runWatchRequest(change, deps);
        expect(r.failure?.code).toBe('incomplete');
    });

    it('keeps the answer openable when History cannot save it', async () => {
        const { deps } = bridge({ answer: 'Changed.', saveFails: true });
        const r = await runWatchRequest(change, deps);
        expect(r.failure).toBeNull();
        expect(r.captureId).toBeNull();
        expect(r.saveError).toBe('database is locked');
        expect(r.messages).toHaveLength(2);
    });
});

describe('keepResult', () => {
    const res = (token: number): WatchResult => ({
        watchId: 1, token, messages: [], model: 'sonnet', captureId: null, failure: null, after: '', prompt: '',
    });

    it('keeps the newest few and replaces the same token', () => {
        let list: WatchResult[] = [];
        for (let t = 1; t <= MAX_KEPT_RESULTS + 2; t++) list = keepResult(list, res(t));
        expect(list.map((r) => r.token)).toEqual([3, 4, 5, 6, 7, 8]);
        list = keepResult(list, { ...res(5), captureId: 9 });
        expect(list.map((r) => r.token)).toEqual([3, 4, 6, 7, 8, 5]);
        expect(list.at(-1)!.captureId).toBe(9);
    });
});

describe('watchBlurs', () => {
    it('passes the E blurs as image pixels relative to the region, with the overlay cell', () => {
        const shapes = [
            { type: 'arrow' as const, x1: 0, y1: 0, x2: 10, y2: 10, color: '#f00' },
            { type: 'blur' as const, x: 10, y: 20, w: 100, h: 30 },
            { type: 'rect' as const, x: 1, y: 1, w: 5, h: 5, color: '#f00' },
        ];
        expect(watchBlurs(shapes, 1.5)).toEqual([{ x: 15, y: 30, width: 150, height: 45, cell: 18 }]);
        expect(watchBlurs(shapes, 1)).toEqual([{ x: 10, y: 20, width: 100, height: 30, cell: 12 }]);
    });

    it('cuts off what lies left of or above the region and drops what is fully outside', () => {
        const shapes = [
            { type: 'blur' as const, x: -20, y: -5, w: 50, h: 25 },
            { type: 'blur' as const, x: -40, y: 0, w: 30, h: 10 },
        ];
        expect(watchBlurs(shapes, 2)).toEqual([{ x: 0, y: 0, width: 60, height: 40, cell: 24 }]);
    });

    it('is empty without blurs', () => {
        expect(watchBlurs([], 1)).toEqual([]);
    });
});
