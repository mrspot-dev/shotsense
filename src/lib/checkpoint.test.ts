import { describe, it, expect } from "vitest";
import {
  nextRequestId,
  toFailure,
  failureNeedsSettings,
  canRetryWithFast,
  retryMessages,
  lastImage,
  checkpointShortcut,
  type ShortcutContext,
} from "./checkpoint";
import { createUserTurn, createAssistantTurn } from "./conversation";

describe("nextRequestId", () => {
  it("returns strictly increasing ids", () => {
    const a = nextRequestId();
    const b = nextRequestId();
    expect(b).toBeGreaterThan(a);
    expect(Number.isSafeInteger(b)).toBe(true);
  });
});

describe("toFailure", () => {
  it("keeps code and message from the Rust ApiFailure", () => {
    expect(toFailure({ code: "overloaded", message: "Anthropic's API is overloaded right now." })).toEqual({
      code: "overloaded",
      message: "Anthropic's API is overloaded right now.",
    });
  });

  it("wraps plain string errors", () => {
    expect(toFailure("command send_followup not found")).toEqual({
      code: "unknown",
      message: "command send_followup not found",
    });
  });

  it("falls back to a sentence for anything else", () => {
    expect(toFailure(undefined).message).toMatch(/\.$/);
    expect(toFailure({}).code).toBe("unknown");
    expect(toFailure(new Error("boom"))).toEqual({ code: "unknown", message: "boom" });
  });
});

describe("failure helpers", () => {
  it("sends key problems to Settings only", () => {
    expect(failureNeedsSettings("no_key")).toBe(true);
    expect(failureNeedsSettings("invalid_key")).toBe(true);
    expect(failureNeedsSettings("keychain")).toBe(true);
    expect(failureNeedsSettings("overloaded")).toBe(false);
  });

  it("offers Retry with Fast only after Deep", () => {
    expect(canRetryWithFast("opus")).toBe(true);
    expect(canRetryWithFast("sonnet")).toBe(false);
  });
});

describe("retryMessages", () => {
  it("resends a conversation that ends in the failed user turn", () => {
    const msgs = [createUserTurn("q", "IMG"), createAssistantTurn("a"), createUserTurn("follow")];
    expect(retryMessages(msgs)).toBe(msgs);
  });

  it("refuses an empty conversation or one that ends in an answer", () => {
    expect(retryMessages([])).toBeNull();
    expect(retryMessages([createUserTurn("q"), createAssistantTurn("a")])).toBeNull();
  });
});

describe("lastImage", () => {
  it("returns the most recent screenshot", () => {
    const msgs = [createUserTurn("q", "FIRST"), createAssistantTurn("a"), createUserTurn("more", "SECOND"), createUserTurn("text only")];
    expect(lastImage(msgs)).toBe("SECOND");
  });

  it("returns null without screenshots", () => {
    expect(lastImage([createUserTurn("q")])).toBeNull();
  });
});

describe("checkpointShortcut", () => {
  const base: ShortcutContext = { hasFailure: true, fastAvailable: true, textFocused: false, textValue: "" };

  it("does nothing without a failure", () => {
    expect(checkpointShortcut({ key: "Enter" }, { ...base, hasFailure: false })).toBeNull();
    expect(checkpointShortcut({ key: "f" }, { ...base, hasFailure: false })).toBeNull();
  });

  it("maps Enter to Retry and F to Retry with Fast", () => {
    expect(checkpointShortcut({ key: "Enter" }, base)).toBe("retry");
    expect(checkpointShortcut({ key: "f" }, base)).toBe("retry-fast");
    expect(checkpointShortcut({ key: "F", shiftKey: true }, base)).toBe("retry-fast");
  });

  it("leaves Enter to the follow-up field while it holds text", () => {
    expect(checkpointShortcut({ key: "Enter" }, { ...base, textFocused: true, textValue: "why?" })).toBeNull();
    expect(checkpointShortcut({ key: "Enter" }, { ...base, textFocused: true, textValue: "  " })).toBe("retry");
    expect(checkpointShortcut({ key: "Enter" }, { ...base, textFocused: false, textValue: "why?" })).toBe("retry");
  });

  it("never hijacks letters typed into a focused field", () => {
    expect(checkpointShortcut({ key: "f" }, { ...base, textFocused: true, textValue: "" })).toBeNull();
  });

  it("ignores modified keys, Shift+Enter and F when Fast is not offered", () => {
    expect(checkpointShortcut({ key: "Enter", ctrlKey: true }, base)).toBeNull();
    expect(checkpointShortcut({ key: "Enter", shiftKey: true }, base)).toBeNull();
    expect(checkpointShortcut({ key: "f", metaKey: true }, base)).toBeNull();
    expect(checkpointShortcut({ key: "f" }, { ...base, fastAvailable: false })).toBeNull();
  });
});
