import { describe, it, expect, vi, beforeEach } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(async () => () => {}) }));

/** Base64 of a PNG signature plus IHDR header for the given size (no pixels). */
function pngHeader(width: number, height: number): string {
    const bytes = [
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a,
        0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52,
        (width >>> 24) & 255, (width >>> 16) & 255, (width >>> 8) & 255, width & 255,
        (height >>> 24) & 255, (height >>> 16) & 255, (height >>> 8) & 255, height & 255,
        8, 6, 0, 0, 0,
    ];
    return btoa(String.fromCharCode(...bytes));
}

// The browser resizer needs a canvas; stand in with a header of the target size.
vi.mock('$lib/vision', async (importOriginal) => ({
    ...(await importOriginal<typeof import('$lib/vision')>()),
    resizePng: async (_data: string, size: { width: number; height: number }) => pngHeader(size.width, size.height),
}));

const { sendConversation, responseState } = await import('./response');
const { appendAssistantTurn, appendUserTurn, createUserTurn, firstImage, restoreConversation, serializeConversation } =
    await import('$lib/conversation');
const { lastImage, retryMessages } = await import('$lib/checkpoint');
const { claudeSees, pngSize } = await import('$lib/vision');
const { get } = await import('svelte/store');

type Messages = ReturnType<typeof createUserTurn>[];
const receipt = { model: 'claude-opus-5', inputTokens: 1, outputTokens: 2, cacheReadTokens: 0, cacheWriteTokens: 0, costUsd: 0.1, costWithoutCacheUsd: 0.1 };

const sizes = (messages: Messages) =>
    messages
        .flatMap((m) => m.content)
        .map((b) => (b.type === 'image' ? pngSize(b.source.data) : null))
        .filter(Boolean);
/** Image sizes in the last send_followup payload, i.e. what went to the API. */
const sentSizes = () => {
    const call = invoke.mock.calls.filter((c) => c[0] === 'send_followup').at(-1);
    return sizes(JSON.parse((call![1] as { messagesJson: string }).messagesJson));
};
const stored = () => get(responseState).conversationMessages;

const ORIGINAL = { width: 3840, height: 2160 };
const SENT = claudeSees(ORIGINAL.width, ORIGINAL.height);

beforeEach(() => {
    invoke.mockReset();
    invoke.mockResolvedValue(null);
});

describe('sendConversation: sent copy vs stored conversation', () => {
    it('sends a downscaled copy and keeps the original in the conversation', async () => {
        const messages = [createUserTurn('q', pngHeader(ORIGINAL.width, ORIGINAL.height))];
        await sendConversation(messages, 'claude-opus-5');

        expect(SENT).toEqual({ width: 2576, height: 1449 });
        expect(sentSizes()).toEqual([SENT]);
        expect(stored()).toBe(messages);
        expect(pngSize(firstImage(stored())!)).toEqual(ORIGINAL); // Save, auto-save, history row
    });

    it('Save after "+ Screenshot" keeps the original size of both screenshots', async () => {
        let messages: Messages = [createUserTurn('q', pngHeader(ORIGINAL.width, ORIGINAL.height))];
        await sendConversation(messages, 'claude-opus-5');
        messages = appendAssistantTurn(stored(), 'answer', receipt);
        messages = appendUserTurn(messages, 'q2', pngHeader(ORIGINAL.width, ORIGINAL.height));
        await sendConversation(messages, 'claude-opus-5');

        expect(sentSizes()).toEqual([SENT, SENT]);
        expect(sizes(stored())).toEqual([ORIGINAL, ORIGINAL]);
        expect(pngSize(firstImage(stored())!)).toEqual(ORIGINAL);
        expect(pngSize(lastImage(stored())!)).toEqual(ORIGINAL);
        // The history row is serialized from the stored conversation.
        expect(sizes(restoreConversation(serializeConversation(stored())))).toEqual([ORIGINAL, ORIGINAL]);
    });

    it('downscales full-size images resumed from history on follow-ups and retries, without storing the copy', async () => {
        const resumed = restoreConversation(
            serializeConversation(appendAssistantTurn([createUserTurn('old', pngHeader(ORIGINAL.width, ORIGINAL.height))], 'a', receipt)),
        );
        await sendConversation(appendUserTurn(resumed, 'follow-up'), 'claude-sonnet-5');
        expect(sentSizes()).toEqual([SENT]);
        expect(sizes(stored())).toEqual([ORIGINAL]);

        await sendConversation(retryMessages(stored())!, 'claude-sonnet-5');
        expect(sentSizes()).toEqual([SENT]);
        expect(sizes(stored())).toEqual([ORIGINAL]);
    });

    it('a D compare pair goes out downscaled and stays full size', async () => {
        const pair = [pngHeader(ORIGINAL.width, ORIGINAL.height), pngHeader(1920, 1080)];
        await sendConversation([createUserTurn('compare', pair)], 'claude-opus-5');
        expect(sentSizes()).toEqual([SENT, { width: 1920, height: 1080 }]);
        expect(sizes(stored())).toEqual([ORIGINAL, { width: 1920, height: 1080 }]);
    });
});
