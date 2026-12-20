// Conversation message helpers shared by the response overlay and history
// resume. Pure functions with no framework imports so they stay unit-testable
// in the node vitest environment.

import { parseReceipt, type AnswerReceipt } from './receipt';
import { parseMarks, type Mark } from './marks';

export interface ImageBlock {
    type: 'image';
    source: { type: string; media_type: string; data: string };
}

export interface TextBlock {
    type: 'text';
    text: string;
}

export type ContentBlock = ImageBlock | TextBlock;

export interface ConversationMessage {
    role: 'user' | 'assistant';
    content: ContentBlock[];
    /** Cost of a finished assistant turn. Stored with the conversation JSON;
     *  the backend ignores it when building the API request. */
    receipt?: AnswerReceipt;
    /** Places Claude pointed at in this answer (marks.ts). The text holds only
     *  the clean answer; forApi puts the block back for the API copy. */
    marks?: Mark[];
}

/** Build a user turn from a text prompt plus optional base64 PNG screenshots.
 *  Several screenshots (Diff: before, after) keep their order, ahead of the text. */
export function createUserTurn(text: string, images?: string | null | (string | null)[]): ConversationMessage {
    const content: ContentBlock[] = [];
    for (const data of Array.isArray(images) ? images : [images]) {
        if (data) content.push({ type: 'image', source: { type: 'base64', media_type: 'image/png', data } });
    }
    content.push({ type: 'text', text });
    return { role: 'user', content };
}

/** Build an assistant turn from the answer text (marks block already cut
 *  out), with its receipt and marks if any. */
export function createAssistantTurn(text: string, receipt?: AnswerReceipt | null, marks?: Mark[]): ConversationMessage {
    const turn: ConversationMessage = { role: 'assistant', content: [{ type: 'text', text }] };
    if (receipt) turn.receipt = receipt;
    if (marks?.length) turn.marks = marks;
    return turn;
}

export function appendUserTurn(
    messages: ConversationMessage[],
    text: string,
    imageBase64?: string | null,
): ConversationMessage[] {
    return [...messages, createUserTurn(text, imageBase64)];
}

export function appendAssistantTurn(
    messages: ConversationMessage[],
    text: string,
    receipt?: AnswerReceipt | null,
    marks?: Mark[],
): ConversationMessage[] {
    return [...messages, createAssistantTurn(text, receipt, marks)];
}

/** Concatenated text of every text block in a turn. */
export function turnText(message: ConversationMessage): string {
    return message.content
        .filter((b): b is TextBlock => b.type === 'text')
        .map((b) => b.text)
        .join('');
}

export function turnHasImage(message: ConversationMessage): boolean {
    return message.content.some((b) => b.type === 'image');
}

export function turnImageCount(message: ConversationMessage): number {
    return message.content.filter((b) => b.type === 'image').length;
}

/** First base64 image found in the conversation, or null. Used to restore the
 *  Save button target when resuming a conversation from history. */
export function firstImage(messages: ConversationMessage[]): string | null {
    for (const m of messages) {
        for (const b of m.content) {
            if (b.type === 'image') return b.source.data;
        }
    }
    return null;
}

export function serializeConversation(messages: ConversationMessage[]): string {
    return JSON.stringify(messages);
}

/** Parse a persisted conversation JSON string. Returns [] for anything that is
 *  not a well-formed array of role/content messages, so a corrupt or legacy row
 *  never crashes the overlay — it is simply treated as not resumable. */
export function restoreConversation(json: string | null | undefined): ConversationMessage[] {
    if (!json) return [];
    let parsed: unknown;
    try {
        parsed = JSON.parse(json);
    } catch {
        return [];
    }
    if (!Array.isArray(parsed)) return [];
    const out: ConversationMessage[] = [];
    for (const m of parsed) {
        if (!m || typeof m !== 'object') return [];
        const role = (m as { role?: unknown }).role;
        const content = (m as { content?: unknown }).content;
        if (role !== 'user' && role !== 'assistant') return [];
        if (!Array.isArray(content)) return [];
        const turn: ConversationMessage = { role, content: content as ContentBlock[] };
        // Turns saved before receipts existed simply have none.
        const receipt = role === 'assistant' ? parseReceipt((m as { receipt?: unknown }).receipt) : null;
        if (receipt) turn.receipt = receipt;
        const marks = role === 'assistant' ? parseMarks((m as { marks?: unknown }).marks) : [];
        if (marks.length) turn.marks = marks;
        out.push(turn);
    }
    return out;
}
