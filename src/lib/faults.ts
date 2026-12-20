// Frontend side of the fault channel (faults.rs). A fault is a problem that
// used to reach only the console: it shows in the tray ("Problems (n)") with
// one action until it is dismissed or the app restarts.

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { writable } from 'svelte/store';
import { toasts } from './stores/toast';

/** The one thing a fault offers to do about it. */
export type FaultAction = 'open-settings' | 'open-history' | 'capture-again';

export interface Fault {
    id: number;
    kind: string;
    title: string;
    action: FaultAction;
}

/** Open faults, kept current by `watchFaults`. */
export const faults = writable<Fault[]>([]);

const MAX_DETAIL = 120;

/** Plain text of an `invoke` rejection (string, Error or `{ message }`). */
export function errorText(err: unknown): string {
    if (typeof err === 'string') return err;
    if (err && typeof err === 'object' && typeof (err as { message?: unknown }).message === 'string') {
        return (err as { message: string }).message;
    }
    return '';
}

/** One sentence: what failed, then the short cause when there is one. */
export function faultTitle(what: string, err?: unknown): string {
    let detail = errorText(err).trim().replace(/\s+/g, ' ').replace(/\.+$/, '');
    if (!detail) return `${what}.`;
    if (detail.length > MAX_DETAIL) detail = `${detail.slice(0, MAX_DETAIL - 1)}…`;
    return `${what}: ${detail}.`;
}

/** Reports a fault to the tray and shows it as a toast. Never throws, so it
 *  is safe inside any catch block. */
export async function reportFault(kind: string, title: string, action: FaultAction): Promise<void> {
    console.error(`[fault ${kind}] ${title}`);
    toasts.show(title, 'error');
    try {
        await invoke('report_fault', { kind, title, action });
    } catch (err) {
        console.error('Could not report the fault to the tray:', err);
    }
}

/** The open hotkey fault, if any (Settings explains it next to the hotkey). */
export function hotkeyFault(list: Fault[]): Fault | undefined {
    return list.find((f) => f.kind === 'hotkey');
}

/** Loads the open faults and follows changes. Returns the unlisten function. */
export async function watchFaults(): Promise<() => void> {
    const unlisten = await listen<Fault[]>('faults-changed', (event) => faults.set(event.payload));
    try {
        faults.set(await invoke<Fault[]>('get_faults'));
    } catch (err) {
        console.error('Could not load open faults:', err);
    }
    return unlisten;
}
