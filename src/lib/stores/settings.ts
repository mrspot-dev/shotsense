import { writable } from 'svelte/store';
import { DEFAULT_HOTKEY } from '$lib/utils/platform';
import { clampWatchMinutes, WATCH_DEFAULT_MINUTES } from '$lib/watch';

interface SettingsState {
    visible: boolean;
    hotkey: string;
    defaultModel: 'sonnet' | 'opus';
    hasApiKey: boolean;
    screenshotPath: string;
    autoSaveScreenshots: boolean;
    historyLimit: number;
    autoDeleteDays: number;
    wizardCompleted: boolean;
    /** Minutes between two checks of a watched region (X in the overlay). */
    watchMinutes: number;
}

const STORAGE_KEY = 'shotsense-settings';

function loadSettings(): Partial<SettingsState> {
    try {
        const saved = localStorage.getItem(STORAGE_KEY);
        if (saved) return JSON.parse(saved);
    } catch {}
    return {};
}

function createSettingsStore() {
    const persisted = loadSettings();
    const store = writable<SettingsState>({
        visible: false,
        hotkey: persisted.hotkey ?? DEFAULT_HOTKEY,
        defaultModel: persisted.defaultModel ?? 'sonnet',
        hasApiKey: false,
        screenshotPath: persisted.screenshotPath ?? '',
        autoSaveScreenshots: persisted.autoSaveScreenshots ?? false,
        historyLimit: persisted.historyLimit ?? 50,
        autoDeleteDays: persisted.autoDeleteDays ?? 0,
        wizardCompleted: persisted.wizardCompleted ?? false,
        watchMinutes: clampWatchMinutes(persisted.watchMinutes ?? WATCH_DEFAULT_MINUTES),
    });

    store.subscribe(state => {
        try {
            localStorage.setItem(STORAGE_KEY, JSON.stringify({
                hotkey: state.hotkey,
                defaultModel: state.defaultModel,
                screenshotPath: state.screenshotPath,
                autoSaveScreenshots: state.autoSaveScreenshots,
                historyLimit: state.historyLimit,
                autoDeleteDays: state.autoDeleteDays,
                wizardCompleted: state.wizardCompleted,
                watchMinutes: state.watchMinutes,
            }));
        } catch {}
    });

    return store;
}

export const settingsState = createSettingsStore();
