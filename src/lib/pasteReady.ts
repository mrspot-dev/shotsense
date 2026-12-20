// Paste-ready answers: every code block and table in a rendered answer gets
// its own copy chip, so "Find the bug" or "Extract as table" ends with one
// click instead of selecting text out of a bubble. The chips are plain HTML
// inside the markdown output; ResponseOverlay handles their clicks.

import type { MarkedExtension } from 'marked';

export type CopyKind = 'code' | 'table';

/**
 * Raw HTML in an answer is shown as text. The answer can carry text from the
 * screenshot (prompt injection), and DOMPurify keeps class, style and data-*,
 * so real HTML could fake a code block whose chip copies hidden text. Only a
 * bare <br> (common inside table cells) stays a line break.
 */
export const rawHtmlAsText: MarkedExtension = {
    renderer: {
        html({ text }) {
            return /^<br\s*\/?>$/i.test(text.trim()) ? '<br>' : escapeHtml(text);
        },
    },
};

/** Links open in the external browser (ResponseOverlay); the text is rendered markdown, never raw source. */
export const externalLinks: MarkedExtension = {
    renderer: {
        link({ href, tokens }) {
            const target = escapeHtml(href);
            return `<a href="${target}" class="external-link" title="${target}">${this.parser.parseInline(tokens)}</a>`;
        },
    },
};

export function escapeHtml(s: string): string {
    return s
        .replace(/&/g, '&amp;')
        .replace(/</g, '&lt;')
        .replace(/>/g, '&gt;')
        .replace(/"/g, '&quot;')
        .replace(/'/g, '&#39;');
}

function chipHtml(kind: CopyKind, label: string, title: string): string {
    return `<button type="button" class="copy-chip" data-copy="${kind}" title="${title}">`
        + `<span class="chip-label">${label}</span></button>`;
}

/** A highlighted code block with a header: language on the left, copy chip on the right. */
export function codeBlockHtml(highlighted: string, language: string | undefined): string {
    const lang = language ? escapeHtml(language) : 'code';
    const cls = language ? ` ${escapeHtml(language)}` : '';
    return `<div class="code-block"><div class="block-head"><span class="block-lang">${lang}</span>`
        + chipHtml('code', 'Copy', 'Copy this code')
        + `</div><pre><code class="hljs${cls}">${highlighted}</code></pre></div>`;
}

/** Wraps every `<table>` in marked's output in a block with a "Copy for Excel" chip. */
export function wrapTables(html: string): string {
    if (!html.includes('<table')) return html;
    const head = `<div class="table-block"><div class="block-head"><span class="block-lang">table</span>`
        + chipHtml('table', 'Copy for Excel', 'Copy as tab-separated cells (pastes into Excel, Sheets, Numbers)')
        + `</div><div class="table-scroll">`;
    return html
        .replace(/<table(\s[^>]*)?>/g, m => head + m)
        .replace(/<\/table>/g, '</table></div></div>');
}

/** Minimal shape of an HTMLTableElement, so the extraction is testable without a DOM. */
export interface TableLike {
    rows: ArrayLike<{ cells: ArrayLike<{ textContent: string | null }> }>;
}

export function tableRows(table: TableLike): string[][] {
    return Array.from(table.rows, row => Array.from(row.cells, cell => cell.textContent ?? ''));
}

/** What a copy chip puts on the clipboard: the raw code, or the table as TSV. */
export function chipText(chip: HTMLElement): string {
    if (chip.dataset.copy === 'code') {
        return chip.closest('.code-block')?.querySelector('code')?.textContent ?? '';
    }
    if (chip.dataset.copy === 'table') {
        const table = chip.closest('.table-block')?.querySelector('table');
        return table ? tableToTsv(tableRows(table)) : '';
    }
    return '';
}

/**
 * Copies a chip's block and lets the chip confirm with "Copied" for a moment.
 * Returns false when there was nothing to copy; throws when the clipboard refuses.
 */
export async function copyFromChip(chip: HTMLElement): Promise<boolean> {
    const text = chipText(chip);
    if (!text) return false;
    await navigator.clipboard.writeText(text);
    const label = chip.querySelector('.chip-label');
    const original = label?.textContent ?? '';
    chip.classList.add('done');
    if (label) label.textContent = 'Copied';
    setTimeout(() => {
        chip.classList.remove('done');
        if (label) label.textContent = original;
    }, 1400);
    return true;
}

/** Tab-separated values: one line per row, tabs and line breaks inside a cell become spaces. */
export function tableToTsv(rows: string[][]): string {
    return rows
        .map(row => row.map(cell => cell.replace(/[\t\r\n]+/g, ' ').trim()).join('\t'))
        .join('\n');
}
