import { describe, it, expect, vi, beforeEach } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(async () => () => {}) }));

const { reportFault, faultTitle, errorText, hotkeyFault } = await import('./faults');
const { toasts } = await import('./stores/toast');
const { get } = await import('svelte/store');

describe('faultTitle', () => {
    it('is one sentence without a cause', () => {
        expect(faultTitle('History could not be loaded')).toBe('History could not be loaded.');
        expect(faultTitle('History could not be loaded', '')).toBe('History could not be loaded.');
    });

    it('adds the cause once, without a double period', () => {
        expect(faultTitle('The API key could not be saved', 'Access denied.')).toBe(
            'The API key could not be saved: Access denied.',
        );
        expect(faultTitle('Copy failed', new Error('no clipboard'))).toBe('Copy failed: no clipboard.');
    });

    it('keeps long causes short enough for a tray menu line', () => {
        const title = faultTitle('Failed', 'x'.repeat(500));
        expect(title.length).toBeLessThan(140);
        expect(title.endsWith('….')).toBe(true);
    });
});

describe('errorText', () => {
    it('reads strings, errors and failure objects', () => {
        expect(errorText('plain')).toBe('plain');
        expect(errorText({ code: 'x', message: 'from rust' })).toBe('from rust');
        expect(errorText(42)).toBe('');
        expect(errorText(null)).toBe('');
    });
});

describe('reportFault', () => {
    beforeEach(() => {
        invoke.mockReset();
        vi.spyOn(console, 'error').mockImplementation(() => {});
    });

    it('sends kind, sentence and action to the tray and shows a toast', async () => {
        invoke.mockResolvedValue(undefined);
        await reportFault('history-load', 'History could not be loaded.', 'open-history');
        expect(invoke).toHaveBeenCalledWith('report_fault', {
            kind: 'history-load',
            title: 'History could not be loaded.',
            action: 'open-history',
        });
        expect(get(toasts).some((t) => t.message === 'History could not be loaded.' && t.type === 'error')).toBe(true);
    });

    it('never throws, even when the backend is gone', async () => {
        invoke.mockRejectedValue('IPC down');
        await expect(reportFault('key-save', 'Not saved.', 'open-settings')).resolves.toBeUndefined();
    });
});

describe('hotkeyFault', () => {
    it('finds only the hotkey fault', () => {
        const list = [
            { id: 1, kind: 'history-save', title: 'a', action: 'open-history' as const },
            { id: 2, kind: 'hotkey', title: 'b', action: 'open-settings' as const },
        ];
        expect(hotkeyFault(list)?.id).toBe(2);
        expect(hotkeyFault([])).toBeUndefined();
    });
});
