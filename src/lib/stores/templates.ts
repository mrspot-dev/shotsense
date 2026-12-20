export interface Template {
    label: string;
    prompt: string;
    shortcut: string;
}

/** Also sent directly by the D (Diff) key in the capture overlay. */
export const COMPARE_PROMPT = 'Compare the two screenshots in this conversation. What changed between the first and the second? List the differences.';

/** D during "+ Screenshot": the conversation may already hold several
 *  screenshots, so "the first and the second" would point at the wrong pair. */
export const COMPARE_LATEST_PROMPT = 'Compare this screenshot with the previous screenshot in this conversation. What changed? List the differences.';

export const templates: Template[] = [
    { label: 'What do you see?', prompt: 'What do you see in this screenshot?', shortcut: '1' },
    { label: 'Find the bug', prompt: 'Find the bug in this code screenshot. Explain what is wrong and how to fix it.', shortcut: '2' },
    { label: 'Explain this code', prompt: 'Explain this code in detail. What does it do and how does it work?', shortcut: '3' },
    { label: 'Extract as table', prompt: 'Extract all data from this screenshot and format it as a markdown table.', shortcut: '4' },
    { label: 'Image to Text', prompt: 'Extract all visible text from this screenshot exactly as it appears. Preserve formatting, line breaks, and structure. Output only the extracted text, nothing else.', shortcut: '5' },
    { label: 'Compare', prompt: COMPARE_PROMPT, shortcut: '6' },
];
