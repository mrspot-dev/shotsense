import { describe, it, expect } from "vitest";
import { isSafeExternalUrl } from "./url";

describe("isSafeExternalUrl", () => {
    it("allows plain web URLs", () => {
        expect(isSafeExternalUrl("https://example.com/docs?q=1#top")).toBe(true);
        expect(isSafeExternalUrl("http://example.com")).toBe(true);
    });

    it("allows uppercase schemes — URL normalizes them", () => {
        expect(isSafeExternalUrl("HTTPS://example.com")).toBe(true);
    });

    it("blocks script, file and data schemes", () => {
        expect(isSafeExternalUrl("javascript:alert(1)")).toBe(false);
        expect(isSafeExternalUrl("JaVaScRiPt:alert(1)")).toBe(false);
        expect(isSafeExternalUrl("file:///C:/Windows/System32/calc.exe")).toBe(false);
        expect(isSafeExternalUrl("data:text/html,<script>alert(1)</script>")).toBe(false);
        expect(isSafeExternalUrl("vbscript:msgbox(1)")).toBe(false);
    });

    it("blocks leading-whitespace smuggling", () => {
        expect(isSafeExternalUrl("  javascript:alert(1)")).toBe(false);
        expect(isSafeExternalUrl("\njavascript:alert(1)")).toBe(false);
    });

    it("blocks relative and malformed hrefs", () => {
        expect(isSafeExternalUrl("/settings")).toBe(false);
        expect(isSafeExternalUrl("#anchor")).toBe(false);
        expect(isSafeExternalUrl("")).toBe(false);
        expect(isSafeExternalUrl("not a url")).toBe(false);
    });
});
