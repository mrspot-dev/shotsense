/**
 * Reads the room: a guess at the question the user is about to type, made
 * from the text Windows OCR finds in the capture. Runs locally, costs nothing,
 * and only proposes. Enter on an empty prompt bar sends the guess, typing
 * replaces it, and shortcuts 1-6 keep their fixed templates.
 */
import { templates } from '$lib/stores/templates';

export type ScreenKind = 'error' | 'code' | 'table' | 'foreign' | 'prose' | 'other';

export interface Suggestion {
    kind: ScreenKind;
    label: string;
    prompt: string;
    /** Why this was picked, shown muted next to the label ("error on screen"). */
    reason: string;
}

const WORD = /[\p{L}\p{N}']+/gu;

// Words that only appear when something went wrong. Identifier uses
// (`console.error(`, `catch (error)`, `new Error(`) are excluded by the
// look-arounds (also `error.message`), so code that merely handles errors
// still reads as code.
const ERROR_WORD = /(?<![.\w$])(error|fatal|traceback|panicked|exception|failed|errno|fehler|erreur)(?![\w()=]|\.\w)/i;
const ERROR_TYPE = /\b\w*(Error|Exception):/;
const STACK_FRAME = /^\s*at \S.*\(.*:\d+(:\d+)?\)\s*$|^\s*File ".*", line \d+/;

const CODE_LINE = new RegExp(
    [
        String.raw`[{};]\s*$`,
        String.raw`=>`,
        String.raw`^\s*(def|class|function|const|let|var|import|export|from|return|if|elif|else|for|while|switch|case|try|catch|public|private|protected|static|fn|pub|use|impl|struct|enum|package|func|#include|#define)\b`,
        String.raw`<\/?[a-z][\w-]*(\s[^>]*)?>`,
        String.raw`^\s*(\/\/|\/\*|\*\s|#\s)`,
        String.raw`(===|!==|==|!=|\+=|-=|&&|\|\||::|->)`,
        String.raw`\b\w+\.\w+\(`,
    ].join('|'),
);

const NUMBER = /(?<![\p{L}])[-+$€£¥]?\d[\d.,:/]*%?(?![\p{L}])/gu;

const SCRIPTS: [RegExp, string][] = [
    [/[぀-ヿ]/g, 'Japanese'],
    [/[가-힯]/g, 'Korean'],
    [/[一-鿿]/g, 'Chinese'],
    [/[Ѐ-ӿ]/g, 'Russian'],
    [/[؀-ۿ]/g, 'Arabic'],
    [/[֐-׿]/g, 'Hebrew'],
    [/[Ͱ-Ͽ]/g, 'Greek'],
    [/[฀-๿]/g, 'Thai'],
    [/[ऀ-ॿ]/g, 'Hindi'],
];

/** ISO 639-1 code per language name, to skip the user's own language. */
const LANG_CODES: Record<string, string> = {
    Japanese: 'ja', Korean: 'ko', Chinese: 'zh', Russian: 'ru', Arabic: 'ar', Hebrew: 'he',
    Greek: 'el', Thai: 'th', Hindi: 'hi', German: 'de', French: 'fr', Spanish: 'es',
    Italian: 'it', Portuguese: 'pt', Dutch: 'nl', English: 'en',
};

// Frequent words that are distinctive for one language (shared ones like
// "de" or "la" are left out so they cannot tip a close call).
const STOPWORDS: Record<string, string[]> = {
    English: ['the', 'and', 'is', 'are', 'of', 'to', 'with', 'this', 'that', 'you', 'for', 'was', 'not', 'have', 'it'],
    German: ['der', 'die', 'das', 'und', 'ist', 'nicht', 'mit', 'sich', 'auf', 'für', 'ein', 'eine', 'wird', 'sind', 'auch', 'oder', 'wie', 'ich', 'sie', 'wir'],
    French: ['le', 'les', 'et', 'est', 'une', 'du', 'pour', 'dans', 'pas', 'sur', 'avec', 'qui', 'vous', 'nous', 'sont', 'mais', 'cette', 'aux'],
    Spanish: ['el', 'los', 'las', 'y', 'es', 'una', 'por', 'con', 'para', 'del', 'su', 'pero', 'como', 'más', 'está', 'muy', 'también'],
    Italian: ['il', 'di', 'che', 'è', 'per', 'non', 'sono', 'della', 'gli', 'questo', 'anche', 'nel', 'alla', 'come', 'più'],
    Portuguese: ['os', 'não', 'em', 'um', 'uma', 'com', 'para', 'você', 'são', 'mais', 'isso', 'também', 'pelo', 'muito', 'ao'],
    Dutch: ['het', 'een', 'en', 'van', 'niet', 'op', 'zijn', 'voor', 'met', 'dat', 'ook', 'maar', 'wordt', 'deze', 'naar'],
};

/** Language of `text` when it is clearly not English, else null. */
export function detectForeignLanguage(text: string): string | null {
    const letters = (text.match(/\p{L}/gu) || []).length;
    if (letters < 8) return null;
    for (const [re, name] of SCRIPTS) {
        const hits = (text.match(re) || []).length;
        if (hits / letters >= 0.3) return name;
    }
    const words = (text.toLowerCase().match(WORD) || []);
    if (words.length < 6) return null;
    const counts = Object.fromEntries(
        Object.entries(STOPWORDS).map(([lang, list]) => [lang, words.filter((w) => list.includes(w)).length]),
    );
    let best = '';
    for (const lang of Object.keys(counts)) {
        if (lang !== 'English' && (best === '' || counts[lang] > counts[best])) best = lang;
    }
    if (counts[best] >= 3 && counts[best] > counts.English * 1.5) return best;
    return null;
}

/** What kind of screen the OCR text describes. `userLang` is a BCP 47 tag
 *  (navigator.language); text in that language is never "foreign". */
export function classifyScreen(text: string, userLang = 'en'): { kind: ScreenKind; language?: string } {
    const lines = text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
    if (lines.length === 0) return { kind: 'other' };

    if (lines.some((l) => ERROR_WORD.test(l) || ERROR_TYPE.test(l) || STACK_FRAME.test(l))) {
        return { kind: 'error' };
    }

    const codeLines = lines.filter((l) => CODE_LINE.test(l)).length;
    if (codeLines >= 2 && codeLines / lines.length >= 0.3) return { kind: 'code' };

    const numericLines = lines.filter((l) => (l.match(NUMBER) || []).length >= 2).length;
    if (numericLines >= 3 && numericLines / lines.length >= 0.4) return { kind: 'table' };

    const language = detectForeignLanguage(text);
    const own = userLang.toLowerCase().split('-')[0];
    if (language && LANG_CODES[language] !== own) return { kind: 'foreign', language };

    const words = (text.match(WORD) || []).length;
    if (words >= 60) return { kind: 'prose' };

    return { kind: 'other' };
}

const byShortcut = (s: string) => templates.find((t) => t.shortcut === s)!;

/** The fallback when nothing was read (no text, no OCR on this machine). */
export const DEFAULT_SUGGESTION: Suggestion = {
    kind: 'other',
    label: byShortcut('1').label,
    prompt: byShortcut('1').prompt,
    reason: '',
};

export function suggestionFor(kind: ScreenKind, language?: string): Suggestion {
    switch (kind) {
        case 'error':
            return {
                kind,
                label: 'Fix this error',
                prompt: 'Explain this error and how to fix it. Start with the most likely cause, then give the concrete fix.',
                reason: 'error on screen',
            };
        case 'code':
            return { kind, label: byShortcut('3').label, prompt: byShortcut('3').prompt, reason: 'code on screen' };
        case 'table':
            return { kind, label: byShortcut('4').label, prompt: byShortcut('4').prompt, reason: 'numbers in rows' };
        case 'foreign':
            return {
                kind,
                label: 'Translate to English',
                prompt: 'Translate all text in this screenshot into English. Keep the structure, and point out anything that does not translate cleanly.',
                reason: `${language ?? 'foreign'} text`,
            };
        case 'prose':
            return {
                kind,
                label: 'Summarize',
                prompt: 'Summarize the text in this screenshot. Lead with the key point, then a few short bullets.',
                reason: 'a lot of text',
            };
        default:
            return DEFAULT_SUGGESTION;
    }
}

export function suggestFromText(text: string, userLang = 'en'): Suggestion {
    const { kind, language } = classifyScreen(text, userLang);
    return suggestionFor(kind, language);
}

/** The question Enter sends: the typed text, else the suggestion, waiting for
 *  a slow OCR run through `wait`. null when the bar was closed (Escape, Save)
 *  while waiting: nothing is sent then, because every send is a paid request. */
export async function questionToSend(
    typed: string,
    ready: Suggestion | null,
    wait: () => Promise<Suggestion>,
    closed: () => boolean,
): Promise<string | null> {
    const question = typed.trim() || (ready ?? (await wait())).prompt;
    return closed() ? null : question;
}
