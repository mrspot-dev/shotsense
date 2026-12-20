import { describe, it, expect } from "vitest";
import { IS_MAC, DEFAULT_HOTKEY } from "./platform";

// In the node test environment there is no macOS userAgent, so IS_MAC must be
// false and the default hotkey must be the Windows/Linux binding. This locks in
// the platform-branching contract that the capture hotkey depends on.
describe("platform", () => {
  it("does not detect macOS outside a WKWebView", () => {
    expect(IS_MAC).toBe(false);
  });

  it("defaults to the Ctrl+Shift+S hotkey on non-mac platforms", () => {
    expect(DEFAULT_HOTKEY).toBe("Ctrl+Shift+S");
  });
});
