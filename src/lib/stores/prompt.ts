import { writable } from 'svelte/store';

export type ModelChoice = 'sonnet' | 'opus';

interface PromptState {
    text: string;
    model: ModelChoice;
    visible: boolean;
}

export const promptState = writable<PromptState>({
    text: '',
    model: 'sonnet',
    visible: false,
});

export function resetPrompt() {
    promptState.set({ text: '', model: 'sonnet', visible: false });
}
