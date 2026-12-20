// Checkpoint helpers for a request that ended without a finished answer.
// Pure functions with no framework imports so they stay unit-testable in the
// node vitest environment.

import type { ConversationMessage } from './conversation';

/** Why a request failed, as sent by the Rust side (`ApiFailure`). */
export interface RequestFailure {
    code: string;
    message: string;
}

let lastRequestId = Date.now();

/** Unique id per request. Seeded from the clock so ids stay unique across a
 *  webview reload while an older request may still be emitting. */
export function nextRequestId(): number {
    lastRequestId += 1;
    return lastRequestId;
}

/** Normalizes an `invoke` rejection into a failure. The Rust commands reject
 *  with `{ code, message }`; IPC errors arrive as plain strings. */
export function toFailure(err: unknown): RequestFailure {
    if (err && typeof err === 'object') {
        const { code, message } = err as { code?: unknown; message?: unknown };
        if (typeof message === 'string' && message) {
            return { code: typeof code === 'string' && code ? code : 'unknown', message };
        }
    }
    if (typeof err === 'string' && err) return { code: 'unknown', message: err };
    return { code: 'unknown', message: 'The request failed for an unknown reason.' };
}

/** Codes where the fix lives in Settings (missing, rejected or unreadable key). */
export function failureNeedsSettings(code: string): boolean {
    return code === 'no_key' || code === 'invalid_key' || code === 'keychain';
}

/** "Retry with Fast" only differs from "Retry" when Deep was used. */
export function canRetryWithFast(model: string): boolean {
    return model !== 'sonnet';
}

/** Messages to resend on retry: the conversation must end in the user turn
 *  that failed. Null when there is nothing to retry. */
export function retryMessages(messages: ConversationMessage[]): ConversationMessage[] | null {
    if (messages.length === 0) return null;
    return messages[messages.length - 1].role === 'user' ? messages : null;
}

/** Most recent screenshot in the conversation, shown on the checkpoint card. */
export function lastImage(messages: ConversationMessage[]): string | null {
    for (let i = messages.length - 1; i >= 0; i--) {
        const blocks = messages[i].content;
        for (let j = blocks.length - 1; j >= 0; j--) {
            const b = blocks[j];
            if (b.type === 'image') return b.source.data;
        }
    }
    return null;
}

export type CheckpointAction = 'retry' | 'retry-fast';

export interface ShortcutKey {
    key: string;
    ctrlKey?: boolean;
    metaKey?: boolean;
    altKey?: boolean;
    shiftKey?: boolean;
}

export interface ShortcutContext {
    hasFailure: boolean;
    fastAvailable: boolean;
    /** A text field (the follow-up input) has keyboard focus. */
    textFocused: boolean;
    /** Current text of the focused field. */
    textValue: string;
}

/** Keyboard shortcut for the checkpoint card. Enter retries, F retries with
 *  Fast. Enter only acts while the focused field is empty (otherwise it sends
 *  the follow-up there); letter keys never act while a field has focus, so
 *  typing is never hijacked. */
export function checkpointShortcut(e: ShortcutKey, ctx: ShortcutContext): CheckpointAction | null {
    if (!ctx.hasFailure) return null;
    if (e.ctrlKey || e.metaKey || e.altKey) return null;
    if (e.key === 'Enter') {
        if (e.shiftKey) return null;
        if (ctx.textFocused && ctx.textValue.trim() !== '') return null;
        return 'retry';
    }
    if (ctx.textFocused) return null;
    if ((e.key === 'f' || e.key === 'F') && ctx.fastAvailable) return 'retry-fast';
    return null;
}
