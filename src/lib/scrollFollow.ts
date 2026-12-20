// The response window follows a streaming answer only while the reader is at
// the bottom; scrolling up stops it until they are back (ResponseOverlay).

/** Distance in px from the end that still counts as "at the bottom". */
export const FOLLOW_SLACK = 32;

type ScrollBox = { scrollHeight: number; scrollTop: number; clientHeight: number };

export function isNearBottom(el: ScrollBox): boolean {
    return el.scrollHeight - el.scrollTop - el.clientHeight < FOLLOW_SLACK;
}

/** A question appended since the last look (follow-up, added screenshot) follows again. */
export function questionAdded(seenTurns: number, turns: { role: string }[]): boolean {
    return turns.length > seenTurns && turns[turns.length - 1]?.role === 'user';
}

/** Keys that scroll the answer up (the follow-up field is excluded by the caller). */
const UP_KEYS = new Set(['PageUp', 'ArrowUp', 'Home']);

/** Scrolling up can only leave the bottom when the answer overflows by more than the slack. */
function canLeaveBottom(el: ScrollBox): boolean {
    return el.scrollHeight - el.clientHeight >= FOLLOW_SLACK;
}

/**
 * Decides whether the window keeps following. Only the reader stops it: a wheel
 * or key up, or a scroll that moved the view up (scrollbar, touch) without the
 * content shrinking. Our own scroll to the end only ever moves down, so content
 * that grows between that scroll and its event (a re-rendered table row, a
 * loaded image) never stops following. Back at the bottom it follows again.
 */
export function createFollow() {
    let following = true;
    let lastTop = 0;
    let lastHeight = 0;
    return {
        get following() {
            return following;
        },
        resume() {
            following = true;
        },
        scroll(el: ScrollBox) {
            const movedUp = el.scrollTop < lastTop && el.scrollHeight >= lastHeight;
            if (movedUp && !isNearBottom(el)) following = false;
            else if (!movedUp && isNearBottom(el)) following = true;
            lastTop = el.scrollTop;
            lastHeight = el.scrollHeight;
        },
        wheel(el: ScrollBox, deltaY: number) {
            if (deltaY < 0 && canLeaveBottom(el)) following = false;
            else if (deltaY > 0 && isNearBottom(el)) following = true;
        },
        key(el: ScrollBox, key: string) {
            if (UP_KEYS.has(key) && canLeaveBottom(el)) following = false;
        },
    };
}
