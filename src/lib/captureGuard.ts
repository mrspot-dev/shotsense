// Watchdog for the capture start. A capture that has not shown its freeze
// frame (or failed) within CAPTURE_TIMEOUT_MS is abandoned: the page resets to
// a clean state, and whatever the abandoned capture delivers later is dropped
// because its token is no longer current. Every capture also leaves one line
// in the local timing log (capture_log.rs).

import { invoke } from '@tauri-apps/api/core';

export const CAPTURE_TIMEOUT_MS = 8000;
export const CAPTURE_SLOW_TITLE = 'Capture took too long – press the hotkey again.';

/** Where a capture was started, for the timing log. */
export type CaptureTrigger = 'hotkey' | 'tray' | 'problem' | 'append' | 'other';
export type CaptureResult = 'ok' | 'timeout' | 'error';

export interface CaptureAttempt {
    token: number;
    trigger: CaptureTrigger;
    startedAt: number;
    /** Phase durations in ms, in the order they were recorded. */
    phases: [string, number][];
}

export interface GuardClock {
    now(): number;
    setTimeout(fn: () => void, ms: number): unknown;
    clearTimeout(handle: unknown): void;
}

const realClock: GuardClock = {
    now: () => performance.now(),
    setTimeout: (fn, ms) => setTimeout(fn, ms),
    clearTimeout: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
};

/** The `trigger-capture` payload: Rust names the hotkey, tray or a Problems entry. */
export function triggerFrom(payload: unknown): CaptureTrigger {
    return payload === 'hotkey' || payload === 'tray' || payload === 'problem' ? payload : 'other';
}

export function createCaptureGuard(clock: GuardClock = realClock, timeoutMs = CAPTURE_TIMEOUT_MS) {
    let current: { attempt: CaptureAttempt; onTimeout: (a: CaptureAttempt) => void } | null = null;
    let timer: unknown = null;
    let nextToken = 1;

    function disarm() {
        if (timer !== null) clock.clearTimeout(timer);
        timer = null;
    }

    function expire() {
        const entry = current!;
        disarm();
        current = null;
        entry.onTimeout(entry.attempt);
    }

    return {
        /** Starts watching a new capture (an older one is dropped) and returns its token. */
        start(trigger: CaptureTrigger, onTimeout: (attempt: CaptureAttempt) => void): number {
            disarm();
            const attempt: CaptureAttempt = { token: nextToken++, trigger, startedAt: clock.now(), phases: [] };
            current = { attempt, onTimeout };
            timer = clock.setTimeout(() => {
                timer = null;
                if (current?.attempt === attempt) expire();
            }, timeoutMs);
            return attempt.token;
        },

        /** Token of the capture still waiting for its freeze frame, if any. */
        currentToken(): number | null {
            return current?.attempt.token ?? null;
        },

        /** False once the capture was abandoned, finished or superseded. */
        isCurrent(token: number): boolean {
            return current?.attempt.token === token;
        },

        /** Records how long one step of the current capture took. */
        phase(token: number, name: string, ms: number) {
            if (current?.attempt.token === token) current.attempt.phases.push([name, Math.round(ms)]);
        },

        /** Ends the watch (freeze frame shown or capture failed). Returns the
         *  attempt for the timing log, or null when it was already abandoned. */
        finish(token: number): CaptureAttempt | null {
            if (current?.attempt.token !== token) return null;
            const { attempt } = current;
            disarm();
            current = null;
            return attempt;
        },

        /** A capture past the limit without a freeze frame: abandons it now
         *  (its timeout handler runs) and returns true. Covers a timer that a
         *  hidden window throttled. */
        expireIfStuck(): boolean {
            if (!current || clock.now() - current.attempt.startedAt <= timeoutMs) return false;
            expire();
            return true;
        },

        now(): number {
            return clock.now();
        },
    };
}

export type CaptureGuard = ReturnType<typeof createCaptureGuard>;

/** The one guard of the app: started by the page, checked by the overlay. */
export const captureGuard = createCaptureGuard();

/** Where a timed-out capture leaves the app: a "+ Screenshot" capture goes
 *  back to its conversation, any other to idle. Null when the capture already
 *  ended another way (cancelled, or the mode moved on): nothing to reset. */
export function timeoutTarget(mode: string, append: boolean): 'conversation' | 'idle' | null {
    if (mode !== 'capturing') return null;
    return append ? 'conversation' : 'idle';
}

/** Arguments of `log_capture_timing` for a finished or abandoned attempt. */
export function timingEntry(attempt: CaptureAttempt, result: CaptureResult, now: number) {
    return {
        trigger: attempt.trigger,
        totalMs: Math.max(0, Math.round(now - attempt.startedAt)),
        phases: attempt.phases.map(([name, ms]) => `${name}=${ms}ms`).join(' '),
        result,
    };
}

/** Writes the attempt to the timing log. Fire-and-forget: never throws, never waits. */
export function logCaptureTiming(attempt: CaptureAttempt, result: CaptureResult, now = captureGuard.now()) {
    try {
        invoke('log_capture_timing', timingEntry(attempt, result, now)).catch(() => {});
    } catch {
        // No log is better than a capture that fails because of it.
    }
}
