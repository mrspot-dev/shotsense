import { describe, expect, it } from 'vitest';
import {
    circled,
    forApi,
    linkMarkRefs,
    markRect,
    markRectOnOriginal,
    marksBlock,
    parseMarkLine,
    splitMarks,
    turnShots,
    visibleWhileStreaming,
    type Mark,
} from './marks';
import {
    appendAssistantTurn,
    createUserTurn,
    restoreConversation,
    serializeConversation,
    turnText,
    type ConversationMessage,
} from './conversation';

const ANSWER = [
    'Click ① to save, then close the warning ②.',
    '',
    '```marks',
    '1 image 1 [120, 40, 380, 92] Save button',
    '2 image 1 [16, 300, 610, 344] Warning banner',
    '```',
].join('\n');

/** Feeds `raw` to the live view in chunks of `size` and returns every frame. */
function frames(raw: string, size: number): string[] {
    const out: string[] = [];
    for (let i = size; i < raw.length + size; i += size) out.push(visibleWhileStreaming(raw.slice(0, i)));
    return out;
}

describe('parseMarkLine', () => {
    it('reads the format the system prompt asks for', () => {
        // Same example line as SYSTEM_PROMPT in api.rs.
        expect(parseMarkLine('1 image 1 [120, 40, 380, 92] Save button')).toEqual({
            n: 1,
            image: 1,
            box: [120, 40, 380, 92],
            label: 'Save button',
        });
    });

    it('tolerates the usual variations', () => {
        expect(parseMarkLine('② [10,20,30,40] — "OK"')).toEqual({ n: 2, image: null, box: [10, 20, 30, 40], label: 'OK' });
        expect(parseMarkLine('3. Image 2: [1.5, 2, 3, 4]: Tab bar')?.image).toBe(2);
        expect(parseMarkLine('4) img #3 [0, 0, 5, 5]')).toEqual({ n: 4, image: 3, box: [0, 0, 5, 5], label: '' });
    });

    it('rejects broken lines', () => {
        expect(parseMarkLine('1 image 1 [120, 40, 380')).toBeNull();
        expect(parseMarkLine('Save button at the top')).toBeNull();
        expect(parseMarkLine('0 [1, 2, 3, 4] zero')).toBeNull();
        expect(parseMarkLine('21 [1, 2, 3, 4] too many')).toBeNull();
        expect(parseMarkLine('1 image 0 [1, 2, 3, 4] no image 0')).toBeNull();
    });
});

describe('splitMarks', () => {
    it('cuts the block out and keeps the marks', () => {
        const { text, marks } = splitMarks(ANSWER);
        expect(text).toBe('Click ① to save, then close the warning ②.');
        expect(marks.map((m) => m.n)).toEqual([1, 2]);
        expect(marks[1].box).toEqual([16, 300, 610, 344]);
    });

    it('leaves answers without a block untouched, ordinary code blocks included', () => {
        const plain = 'Use this:\n\n```js\nconst a = 1;\n```\n';
        expect(splitMarks(plain)).toEqual({ text: plain, marks: [] });
    });

    it('keeps text written after the block', () => {
        const { text, marks } = splitMarks('See ①.\n```marks\n1 [0, 0, 10, 10] A\n```\nDone.');
        expect(text).toBe('See ①.\nDone.');
        expect(marks).toHaveLength(1);
    });

    it('skips broken lines and keeps complete ones of an unclosed block', () => {
        const cutOff = 'See ① and ②.\n```marks\n1 image 1 [5, 5, 50, 50] One\nnot a mark\n2 image 1 [60, 6';
        const { text, marks } = splitMarks(cutOff);
        expect(text).toBe('See ① and ②.');
        expect(marks).toEqual([{ n: 1, image: 1, box: [5, 5, 50, 50], label: 'One' }]);
    });

    it('keeps the first mark of a number', () => {
        const { marks } = splitMarks('```marks\n1 [0, 0, 10, 10] First\n1 [5, 5, 9, 9] Again\n```');
        expect(marks).toEqual([{ n: 1, image: null, box: [0, 0, 10, 10], label: 'First' }]);
    });

    it('also accepts tildes and CRLF', () => {
        const { text, marks } = splitMarks('A ①\r\n~~~marks\r\n1 [0, 0, 10, 10] X\r\n~~~\r\n');
        expect(text).toBe('A ①');
        expect(marks).toHaveLength(1);
    });
});

describe('visibleWhileStreaming', () => {
    it('never shows any part of the block, whatever the chunk size', () => {
        for (const size of [1, 2, 3, 7, 16, 41]) {
            for (const frame of frames(ANSWER, size)) {
                expect(frame).not.toMatch(/`|marks|\[\d|Save button/);
            }
        }
    });

    it('ends on the clean text', () => {
        expect(frames(ANSWER, 5).at(-1)).toBe('Click ① to save, then close the warning ②.');
    });

    it('holds a fence opener split across chunks until its line is known', () => {
        expect(visibleWhileStreaming('Look at ①.\n``')).toBe('Look at ①.');
        expect(visibleWhileStreaming('Look at ①.\n```mar')).toBe('Look at ①.');
        expect(visibleWhileStreaming('Look at ①.\n```marks')).toBe('Look at ①.');
        expect(visibleWhileStreaming('Look at ①.\n```marks\n1 [1')).toBe('Look at ①.');
    });

    it('lets ordinary code blocks through once their opening line is known', () => {
        expect(visibleWhileStreaming('Run:\n```py')).toBe('Run:\n```py');
        expect(visibleWhileStreaming('Run:\n```\nls -la\n')).toBe('Run:\n```\nls -la');
    });

    it('shows text that follows a closed block', () => {
        expect(visibleWhileStreaming('A ①\n```marks\n1 [0, 0, 1, 1] x\n```\nMore')).toBe('A ①\nMore');
    });
});

describe('markRect', () => {
    const sent = { width: 1456, height: 819 };

    it('scales sent-image pixels back onto the original', () => {
        expect(markRect([100, 50, 200, 150], sent, { width: 2912, height: 1638 })).toEqual({ x: 200, y: 100, w: 200, h: 200 });
    });

    it('orders swapped corners', () => {
        expect(markRect([200, 150, 100, 50], sent, sent)).toEqual({ x: 100, y: 50, w: 100, h: 100 });
    });

    it('clamps a box that sticks out and drops one fully outside', () => {
        expect(markRect([1400, 800, 1600, 900], sent, sent)).toEqual({ x: 1400, y: 800, w: 56, h: 19 });
        expect(markRect([-20, -10, 30, 40], sent, sent)).toEqual({ x: 0, y: 0, w: 30, h: 40 });
        expect(markRect([1500, 10, 1600, 40], sent, sent)).toBeNull();
        expect(markRect([10, 10, 10, 40], sent, sent)).toBeNull();
    });

    it('uses the size Claude saw for originals above its limits', () => {
        // 3840x2160 is sent as 2576x1449 (vision.test.ts); a box over the whole
        // sent image covers the whole original.
        const r = markRectOnOriginal([0, 0, 2576, 1449], { width: 3840, height: 2160 });
        expect(r).toEqual({ x: 0, y: 0, w: 3840, h: 2160 });
        // Small captures are sent as they are.
        expect(markRectOnOriginal([10, 20, 30, 40], { width: 800, height: 600 })).toEqual({ x: 10, y: 20, w: 20, h: 20 });
    });
});

describe('turnShots', () => {
    const mark = (n: number, image: number | null): Mark => ({ n, image, box: [0, 0, 10, 10], label: `m${n}` });

    it('puts each mark on the image it names, counted across the conversation', () => {
        // D compare: two images in the first turn, a third from "+ Screenshot".
        let messages: ConversationMessage[] = [createUserTurn('Compare', ['BEFORE', 'AFTER'])];
        messages = appendAssistantTurn(messages, 'Changed ① ②', null, [mark(1, 1), mark(2, 2)]);
        messages = [...messages, createUserTurn('And now?', 'THIRD')];
        messages = appendAssistantTurn(messages, 'Here ③, ①', null, [mark(3, 3), mark(1, 1), mark(4, 7)]);

        expect(turnShots(messages, 1)).toEqual([
            { imageNo: 1, image: 'BEFORE', marks: [mark(1, 1)] },
            { imageNo: 2, image: 'AFTER', marks: [mark(2, 2)] },
        ]);
        // Image 7 does not exist: dropped. Sorted by image number.
        expect(turnShots(messages, 3)).toEqual([
            { imageNo: 1, image: 'BEFORE', marks: [mark(1, 1)] },
            { imageNo: 3, image: 'THIRD', marks: [mark(3, 3)] },
        ]);
    });

    it('gives a mark without image number to the latest image before the turn', () => {
        let messages: ConversationMessage[] = [createUserTurn('Q', 'ONE')];
        messages = appendAssistantTurn(messages, 'A', null, [mark(1, null)]);
        messages = [...messages, createUserTurn('Q2', 'TWO')];
        messages = appendAssistantTurn(messages, 'B', null, [mark(1, null)]);
        expect(turnShots(messages, 1)[0].image).toBe('ONE');
        expect(turnShots(messages, 3)[0].image).toBe('TWO');
    });

    it('is empty for turns without marks', () => {
        const messages = appendAssistantTurn([createUserTurn('Q', 'ONE')], 'A');
        expect(turnShots(messages, 1)).toEqual([]);
    });
});

describe('forApi', () => {
    const marks: Mark[] = [{ n: 1, image: 1, box: [120, 40, 380, 92], label: 'Save button' }];

    it('gives an earlier answer its block back and leaves the stored turn clean', () => {
        const stored = [
            ...appendAssistantTurn([createUserTurn('Q', 'IMG')], 'Click ①.', null, marks),
            createUserTurn('Bigger?'),
        ];
        const sent = forApi(stored);
        expect(turnText(sent[1])).toBe('Click ①.\n\n```marks\n1 image 1 [120, 40, 380, 92] Save button\n```');
        expect(sent[1].marks).toBeUndefined();
        expect(turnText(stored[1])).toBe('Click ①.');
        // Read back by the same parser, the block gives the same marks.
        expect(splitMarks(turnText(sent[1]))).toEqual({ text: 'Click ①.', marks });
        // The question with its image is labelled like every image.
        expect(sent[0].content.map((b) => b.type)).toEqual(['text', 'image', 'text']);
        expect(sent[0].content[0]).toEqual({ type: 'text', text: 'Image 1:' });
        // Turns without images or marks are passed through as they are.
        expect(sent[2]).toBe(stored[2]);
    });

    it('labels every image, also a single one', () => {
        const sent = forApi([createUserTurn('What is this?', 'IMG')]);
        expect(sent[0].content).toEqual([
            { type: 'text', text: 'Image 1:' },
            { type: 'image', source: { type: 'base64', media_type: 'image/png', data: 'IMG' } },
            { type: 'text', text: 'What is this?' },
        ]);
    });

    it('sends earlier turns unchanged when a follow-up adds a screenshot (prompt cache prefix)', () => {
        const first = [createUserTurn('What is this?', 'A')];
        const second = [...appendAssistantTurn(first, 'Click ①.', null, marks), createUserTurn('Bigger?')];
        const third = [...appendAssistantTurn(second, 'Done.'), createUserTurn('And this one?', 'B')];
        const sentFirst = forApi(first);
        const sentSecond = forApi(second);
        const sentThird = forApi(third);
        expect(sentSecond.slice(0, 1)).toEqual(sentFirst);
        expect(sentThird.slice(0, 3)).toEqual(sentSecond);
        expect(turnText(sentThird[4])).toBe('Image 2:And this one?');
    });

    it('labels every image once the conversation has two or more', () => {
        const stored = [
            createUserTurn('Compare', ['A', 'B']),
            ...appendAssistantTurn([], 'Changed'),
            createUserTurn('Now', 'C'),
        ];
        const texts = forApi(stored).flatMap((m) =>
            m.content.map((b) => (b.type === 'text' ? b.text : `<${b.source.data}>`)),
        );
        expect(texts).toEqual(['Image 1:', '<A>', 'Image 2:', '<B>', 'Compare', 'Changed', 'Image 3:', '<C>', 'Now']);
    });

    it('serialises marks like the receipt, and old conversations stay readable', () => {
        const stored = appendAssistantTurn([createUserTurn('Q', 'IMG')], 'Click ①.', null, marks);
        expect(restoreConversation(serializeConversation(stored))[1].marks).toEqual(marks);
        const legacy = '[{"role":"user","content":[{"type":"text","text":"q"}]},{"role":"assistant","content":[{"type":"text","text":"a"}]}]';
        expect(restoreConversation(legacy)[1].marks).toBeUndefined();
        const broken = '[{"role":"user","content":[]},{"role":"assistant","content":[{"type":"text","text":"a"}],"marks":[{"n":1,"box":[1,2]},"x",{"n":2,"image":null,"box":[1,2,3,4],"label":"ok"}]}]';
        expect(restoreConversation(broken)[1].marks).toEqual([{ n: 2, image: null, box: [1, 2, 3, 4], label: 'ok' }]);
    });
});

describe('linkMarkRefs', () => {
    const marks: Mark[] = [{ n: 1, image: 1, box: [0, 0, 1, 1], label: 'x' }];

    it('wraps known numbers in text, not in attributes or code', () => {
        const html = '<p title="①">Press ① or ②</p><pre><code>①</code></pre><p><code>①</code> ①</p>';
        expect(linkMarkRefs(html, marks)).toBe(
            '<p title="①">Press <span class="mark-ref" data-mark="1" tabindex="0">①</span> or ②</p>' +
                '<pre><code>①</code></pre><p><code>①</code> <span class="mark-ref" data-mark="1" tabindex="0">①</span></p>',
        );
    });

    it('changes nothing without marks', () => {
        expect(linkMarkRefs('<p>①</p>', [])).toBe('<p>①</p>');
    });
});

describe('circled and marksBlock', () => {
    it('round-trips', () => {
        expect(circled(1)).toBe('①');
        expect(circled(20)).toBe('⑳');
        expect(marksBlock([{ n: 2, image: null, box: [1, 2, 3, 4], label: '' }])).toBe('```marks\n2 [1, 2, 3, 4]\n```');
    });
});
