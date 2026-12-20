/**
 * Links rendered into the response overlay come from model output about an
 * arbitrary screenshot, so they are untrusted input. Only plain web URLs are
 * handed to the OS opener — `file:`, `javascript:`, `data:` and friends stay
 * blocked even if they ever survive the HTML sanitizer.
 */
export function isSafeExternalUrl(href: string): boolean {
    try {
        const protocol = new URL(href).protocol;
        return protocol === 'http:' || protocol === 'https:';
    } catch {
        // Relative or malformed — nothing we can hand to an external browser.
        return false;
    }
}
