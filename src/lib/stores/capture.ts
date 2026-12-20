import { writable } from 'svelte/store';

interface CaptureState {
    active: boolean;
    selecting: boolean;
    startX: number;
    startY: number;
    endX: number;
    endY: number;
    screenshot: string | null;
    /** Set before a capture to make D (Diff) compare against this image
     *  instead of the latest one in history ("+ Screenshot" in a conversation). */
    compareBase: string | null;
    /** Set with `screenshot` when the capture ended with D: the earlier
     *  screenshot to compare against (older first, `screenshot` second). */
    compareWith: string | null;
}

const initialState: CaptureState = {
    active: false,
    selecting: false,
    startX: 0,
    startY: 0,
    endX: 0,
    endY: 0,
    screenshot: null,
    compareBase: null,
    compareWith: null,
};

export const captureState = writable<CaptureState>(initialState);

export function resetCapture() {
    captureState.set({ ...initialState });
}
