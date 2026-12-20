import { describe, it, expect } from 'vitest';
import {
    CAPTURE_TIMEOUT_MS,
    createCaptureGuard,
    timeoutTarget,
    timingEntry,
    triggerFrom,
    type CaptureAttempt,
    type GuardClock,
} from './captureGuard';

/** Manual clock: `advance` moves time and fires due timers in order. */
function fakeClock() {
    let now = 0;
    let nextId = 1;
    const timers = new Map<number, { at: number; fn: () => void }>();
    const clock: GuardClock = {
        now: () => now,
        setTimeout: (fn, ms) => {
            const id = nextId++;
            timers.set(id, { at: now + ms, fn });
            return id;
        },
        clearTimeout: (handle) => {
            timers.delete(handle as number);
        },
    };
    function advance(ms: number) {
        const end = now + ms;
        for (;;) {
            const due = [...timers.entries()].filter(([, t]) => t.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
            if (!due) break;
            timers.delete(due[0]);
            now = due[1].at;
            due[1].fn();
        }
        now = end;
    }
    return { clock, advance, pending: () => timers.size };
}

function setup() {
    const c = fakeClock();
    const guard = createCaptureGuard(c.clock);
    const timedOut: CaptureAttempt[] = [];
    const start = (trigger: Parameters<typeof guard.start>[0] = 'hotkey') =>
        guard.start(trigger, (a) => timedOut.push(a));
    return { ...c, guard, timedOut, start };
}

describe('capture guard', () => {
    it('normal capture: the freeze frame in time ends the watch without a timeout', () => {
        const { guard, timedOut, start, advance, pending } = setup();
        const token = start('tray');
        expect(guard.currentToken()).toBe(token);
        advance(2500);
        guard.phase(token, 'capture_fullscreen', 2301.4);
        const attempt = guard.finish(token);
        expect(attempt).not.toBeNull();
        expect(attempt!.phases).toEqual([['capture_fullscreen', 2301]]);
        expect(guard.currentToken()).toBeNull();
        expect(pending()).toBe(0);
        advance(60_000);
        expect(timedOut).toEqual([]);
        expect(timingEntry(attempt!, 'ok', 2500)).toEqual({
            trigger: 'tray',
            totalMs: 2500,
            phases: 'capture_fullscreen=2301ms',
            result: 'ok',
        });
    });

    it('a capture without freeze frame times out after 8 s, not before', () => {
        const { guard, timedOut, start, advance } = setup();
        const token = start();
        advance(CAPTURE_TIMEOUT_MS - 1);
        expect(timedOut).toHaveLength(0);
        expect(guard.isCurrent(token)).toBe(true);
        advance(1);
        expect(timedOut).toHaveLength(1);
        expect(timedOut[0].token).toBe(token);
        expect(guard.isCurrent(token)).toBe(false);
        expect(timingEntry(timedOut[0], 'timeout', CAPTURE_TIMEOUT_MS).totalMs).toBe(8000);
    });

    it('drops a result that arrives after the timeout', () => {
        const { guard, timedOut, start, advance } = setup();
        const token = start();
        guard.phase(token, 'hide', 150);
        advance(10_000);
        expect(timedOut).toHaveLength(1);
        // The late screenshot: not current, no log entry, no second timeout.
        expect(guard.isCurrent(token)).toBe(false);
        guard.phase(token, 'capture_fullscreen', 9850);
        expect(guard.finish(token)).toBeNull();
        expect(timedOut[0].phases).toEqual([['hide', 150]]);
        advance(60_000);
        expect(timedOut).toHaveLength(1);
    });

    it('a newer capture supersedes an older one and only it can time out', () => {
        const { guard, timedOut, start, advance } = setup();
        const first = start();
        advance(3000);
        const second = start('append');
        expect(guard.isCurrent(first)).toBe(false);
        expect(guard.finish(first)).toBeNull();
        advance(CAPTURE_TIMEOUT_MS - 1);
        expect(timedOut).toHaveLength(0);
        advance(1);
        expect(timedOut.map((a) => [a.token, a.trigger])).toEqual([[second, 'append']]);
    });

    it('expireIfStuck resets only a capture past the limit (throttled timer)', () => {
        const c = fakeClock();
        // A clock whose timers never fire, like a heavily throttled hidden window.
        const guard = createCaptureGuard({ ...c.clock, setTimeout: () => 0, clearTimeout: () => {} });
        const timedOut: CaptureAttempt[] = [];
        expect(guard.expireIfStuck()).toBe(false);
        const token = guard.start('hotkey', (a) => timedOut.push(a));
        c.advance(CAPTURE_TIMEOUT_MS);
        expect(guard.expireIfStuck()).toBe(false);
        c.advance(1);
        expect(guard.expireIfStuck()).toBe(true);
        expect(timedOut.map((a) => a.token)).toEqual([token]);
        expect(guard.isCurrent(token)).toBe(false);
        expect(guard.expireIfStuck()).toBe(false);
    });

    it('expireIfStuck leaves a capture alone once its freeze frame showed', () => {
        const { guard, timedOut, start, advance } = setup();
        const token = start();
        advance(1000);
        guard.finish(token);
        advance(20_000); // the user is still selecting a region
        expect(guard.expireIfStuck()).toBe(false);
        expect(timedOut).toHaveLength(0);
    });
});

describe('timeoutTarget', () => {
    it('resets only a capture that is still capturing', () => {
        expect(timeoutTarget('capturing', false)).toBe('idle');
        expect(timeoutTarget('capturing', true)).toBe('conversation');
        for (const mode of ['idle', 'prompting', 'loading', 'responding', 'settings', 'history', 'wizard']) {
            expect(timeoutTarget(mode, false)).toBeNull();
            expect(timeoutTarget(mode, true)).toBeNull();
        }
    });
});

describe('triggerFrom', () => {
    it('names the source from the Rust payload', () => {
        expect(triggerFrom('hotkey')).toBe('hotkey');
        expect(triggerFrom('tray')).toBe('tray');
        expect(triggerFrom('problem')).toBe('problem');
        expect(triggerFrom(null)).toBe('other');
        expect(triggerFrom(undefined)).toBe('other');
        expect(triggerFrom('anything')).toBe('other');
    });
});

describe('timingEntry', () => {
    it('lists the phases in order and never reports a negative total', () => {
        const attempt: CaptureAttempt = {
            token: 1,
            trigger: 'hotkey',
            startedAt: 100,
            phases: [['hide', 152], ['capture_fullscreen', 2301], ['rust', 2250], ['decode_draw', 95]],
        };
        expect(timingEntry(attempt, 'ok', 2812.6)).toEqual({
            trigger: 'hotkey',
            totalMs: 2713,
            phases: 'hide=152ms capture_fullscreen=2301ms rust=2250ms decode_draw=95ms',
            result: 'ok',
        });
        expect(timingEntry(attempt, 'error', 50).totalMs).toBe(0);
        expect(timingEntry({ ...attempt, phases: [] }, 'timeout', 8100).phases).toBe('');
    });
});
