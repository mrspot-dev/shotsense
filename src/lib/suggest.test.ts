import { afterEach, describe, expect, it, vi } from 'vitest';
import { classifyScreen, detectForeignLanguage, questionToSend, suggestFromText, DEFAULT_SUGGESTION } from './suggest';
import { templates } from '$lib/stores/templates';

const kind = (text: string, lang = 'en') => classifyScreen(text, lang).kind;

describe('classifyScreen', () => {
    it('finds errors in messages, type names and stack frames', () => {
        expect(kind("TypeError: Cannot read properties of undefined (reading 'map')")).toBe('error');
        expect(kind('    at render (app.js:12:5)')).toBe('error');
        expect(kind('Traceback (most recent call last):\n  File "main.py", line 3, in <module>')).toBe('error');
        expect(kind('npm ERR! code ENOENT\nnpm ERR! failed to open package.json')).toBe('error');
        expect(kind('Build failed with 3 errors')).toBe('error');
        expect(kind('Fehler beim Speichern der Datei')).toBe('error');
    });

    it('reads code that only handles errors as code, not as an error', () => {
        const code = [
            'try {',
            '  const data = await load();',
            '} catch (error) {',
            '  console.error(error.message);',
            "  throw new Error('load');",
            '}',
        ].join('\n');
        expect(kind(code)).toBe('code');
    });

    it('recognises code across languages', () => {
        expect(kind('def total(items):\n    s = 0\n    for i in items:\n        s += i\n    return s')).toBe('code');
        expect(kind('fn main() {\n    let x = 5;\n    println!("{}", x);\n}')).toBe('code');
        expect(kind('<div class="card">\n  <h2>Title</h2>\n</div>')).toBe('code');
    });

    it('sees rows of numbers as a table', () => {
        const table = ['Item Price Qty', 'Apple 1,20 € 3', 'Pear 0,90 € 12', 'Plum 2.50 € 7', 'Total 4.60 € 22'].join('\n');
        expect(kind(table)).toBe('table');
    });

    it('suggests a translation only for a language the user does not use', () => {
        const german = 'Die Datei wurde nicht gespeichert, weil sie von einem anderen Programm verwendet wird und ich sie nicht öffnen kann.';
        expect(classifyScreen(german, 'en-US')).toEqual({ kind: 'foreign', language: 'German' });
        expect(kind(german, 'de-DE')).not.toBe('foreign');
        expect(classifyScreen('東京都の天気は明日晴れるでしょう。気温は二十度です。', 'en')).toEqual({ kind: 'foreign', language: 'Japanese' });
    });

    it('calls long English text prose', () => {
        const prose = Array.from({ length: 8 }, () => 'The quarterly report shows that revenue grew while costs stayed flat.').join(' ');
        expect(kind(prose)).toBe('prose');
    });

    it('falls back to other for short or empty text', () => {
        expect(kind('')).toBe('other');
        expect(kind('Settings  Profile  Logout')).toBe('other');
    });
});

describe('detectForeignLanguage', () => {
    it('leaves English and short snippets alone', () => {
        expect(detectForeignLanguage('This is the file that you asked for and it is ready.')).toBeNull();
        expect(detectForeignLanguage('der die')).toBeNull();
    });

    it('names French and Spanish', () => {
        expect(detectForeignLanguage('Nous sommes heureux de vous annoncer que les inscriptions sont ouvertes pour une semaine.')).toBe('French');
        expect(detectForeignLanguage('El precio de los productos está por encima de las expectativas para una tienda pequeña.')).toBe('Spanish');
    });
});

describe('suggestFromText', () => {
    it('reuses the fixed templates where one fits', () => {
        expect(suggestFromText('').prompt).toBe(templates[0].prompt);
        expect(suggestFromText('const a = 1;\nconst b = 2;').prompt).toBe(templates[2].prompt);
        expect(DEFAULT_SUGGESTION.reason).toBe('');
    });

    it('labels an error with a reason', () => {
        const s = suggestFromText('error: could not compile `shotsense`');
        expect(s.label).toBe('Fix this error');
        expect(s.reason).toBe('error on screen');
    });
});

describe('questionToSend', () => {
    const OCR_NEVER = new Promise<never>(() => {});
    // Same shape as the prompt bar: OCR raced against a 1.5 s default.
    const waitLikeTheBar = () =>
        Promise.race([OCR_NEVER, new Promise<typeof DEFAULT_SUGGESTION>((r) => setTimeout(() => r(DEFAULT_SUGGESTION), 1500))]);

    afterEach(() => vi.useRealTimers());

    it('sends nothing when Escape closes the bar while Enter waits for OCR', async () => {
        vi.useFakeTimers();
        let closed = false;
        const send = vi.fn();
        const pending = questionToSend('', null, waitLikeTheBar, () => closed).then((q) => q && send(q));
        await vi.advanceTimersByTimeAsync(300);
        closed = true; // Escape after 300 ms
        await vi.advanceTimersByTimeAsync(1500);
        await pending;
        expect(send).not.toHaveBeenCalled();
    });

    it('sends the default after the wait when the bar stays open', async () => {
        vi.useFakeTimers();
        const pending = questionToSend('', null, waitLikeTheBar, () => false);
        await vi.advanceTimersByTimeAsync(1500);
        expect(await pending).toBe(DEFAULT_SUGGESTION.prompt);
    });

    it('sends typed text and a ready suggestion without waiting', async () => {
        const wait = vi.fn(waitLikeTheBar);
        expect(await questionToSend('  Why? ', null, wait, () => false)).toBe('Why?');
        expect(await questionToSend('', suggestFromText('Build failed'), wait, () => false)).toBe(suggestFromText('Build failed').prompt);
        expect(wait).not.toHaveBeenCalled();
    });
});
