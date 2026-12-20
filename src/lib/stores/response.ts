import { writable, get } from 'svelte/store';
import { invoke } from '@tauri-apps/api/core';
import { serializeConversation, type ConversationMessage } from '$lib/conversation';
import { nextRequestId, toFailure, type RequestFailure } from '$lib/checkpoint';
import { fitConversation, resizePng } from '$lib/vision';
import { forApi } from '$lib/marks';

export type { ConversationMessage, RequestFailure };

interface ResponseState {
    visible: boolean;
    /** Live streaming buffer for the in-progress assistant turn. Completed
     *  turns live in `conversationMessages`; this is flushed into a new
     *  assistant turn when the stream ends. After a failure it keeps the
     *  partial answer for the checkpoint card (never saved). */
    currentTurnText: string;
    streaming: boolean;
    /** Set when the last request ended without a finished answer. */
    error: RequestFailure | null;
    /** Id of the request whose events are accepted; null when none runs. */
    requestId: number | null;
    model: string;
    screenshot: string | null;
    position: { x: number; y: number };
    size: { width: number; height: number };
    conversationMessages: ConversationMessage[];
}

const STORAGE_KEY = 'shotsense-response-overlay';

function loadPersistedState(): Partial<ResponseState> {
    try {
        const saved = localStorage.getItem(STORAGE_KEY);
        if (saved) return JSON.parse(saved);
    } catch {}
    return {};
}

function createResponseStore() {
    const persisted = loadPersistedState();
    const store = writable<ResponseState>({
        visible: false,
        currentTurnText: '',
        streaming: false,
        error: null,
        requestId: null,
        model: 'sonnet',
        screenshot: null,
        position: persisted.position ?? { x: -1, y: -1 },
        size: persisted.size ?? { width: 520, height: 400 },
        conversationMessages: [],
    });

    store.subscribe(state => {
        try {
            localStorage.setItem(STORAGE_KEY, JSON.stringify({
                position: state.position,
                size: state.size,
            }));
        } catch {}
    });

    return store;
}

export const responseState = createResponseStore();

export function resetResponse() {
    responseState.update(s => ({
        ...s,
        visible: false,
        currentTurnText: '',
        streaming: false,
        error: null,
        requestId: null,
        screenshot: null,
        conversationMessages: [],
    }));
}

/** Sends `messages` (ending in a user turn) and makes it the active request.
 *  Chunks, done and error events are matched against the returned id. */
export async function sendConversation(messages: ConversationMessage[], model: string): Promise<void> {
    const requestId = nextRequestId();
    responseState.update(s => ({
        ...s,
        requestId,
        streaming: true,
        currentTurnText: '',
        error: null,
        model,
        conversationMessages: messages,
    }));
    try {
        // Only this copy is scaled to the size Claude sees; the conversation
        // keeps the originals, so Save, auto-save, clipboard and history get
        // full resolution. The sent size follows from the original via claudeSees.
        // forApi gives earlier answers their marks block back and numbers the
        // images when there are several (marks.ts).
        const fitted = await fitConversation(forApi(messages), resizePng);
        if (get(responseState).requestId !== requestId) return; // closed meanwhile
        await invoke('send_followup', {
            requestId,
            messagesJson: serializeConversation(fitted),
            model,
            maxTokens: 4096,
        });
    } catch (err) {
        // Rust also emits response-error; whichever arrives first wins.
        failRequest(requestId, toFailure(err));
    }
}

/** Ends the active request with a checkpoint. Ignored for stale requests. */
export function failRequest(requestId: number, failure: RequestFailure) {
    responseState.update(s =>
        s.requestId !== requestId ? s : { ...s, requestId: null, streaming: false, error: failure },
    );
}

/** Stops the running request (window closed). Late events are then ignored
 *  because the id no longer matches, so no partial text reaches history. */
export function cancelActiveRequest() {
    const { requestId } = get(responseState);
    if (requestId === null) return;
    responseState.update(s => ({ ...s, requestId: null, streaming: false }));
    invoke('cancel_request', { requestId }).catch(console.error);
}
