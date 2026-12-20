import { writable } from 'svelte/store';

export interface CaptureRecord {
    id: number;
    screenshot_thumb: string;
    prompt: string;
    response: string;
    model: string;
    created_at: string;
    /** True when the row carries a full conversation JSON and can be resumed. */
    has_conversation: boolean;
}

interface HistoryState {
    visible: boolean;
    records: CaptureRecord[];
    searchQuery: string;
    selectedId: number | null;
}

export const historyState = writable<HistoryState>({
    visible: false,
    records: [],
    searchQuery: '',
    selectedId: null,
});
