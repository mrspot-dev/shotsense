import { describe, it, expect } from "vitest";
import {
  appendUserTurn,
  appendAssistantTurn,
  turnHasImage,
  turnText,
  firstImage,
  serializeConversation,
  restoreConversation,
} from "./conversation";
import { templates } from "./stores/templates";

// A completed first exchange: user turn with screenshot 1 + assistant answer.
function firstExchange() {
  return appendAssistantTurn(
    appendUserTurn([], "what is this?", "IMG1"),
    "It is a login form.",
  );
}

describe("multi-screenshot append construction", () => {
  it("appends a second screenshot as a new user turn onto the live conversation", () => {
    const convo = firstExchange();
    const next = appendUserTurn(convo, "and here is page 2", "IMG2");

    // Grew by exactly one turn; the original array is untouched.
    expect(next).toHaveLength(convo.length + 1);
    expect(convo).toHaveLength(2);

    const last = next[next.length - 1];
    expect(last.role).toBe("user");
    expect(turnHasImage(last)).toBe(true);
    expect(turnText(last)).toBe("and here is page 2");
  });

  it("keeps both screenshots in order — image 1 first, image 2 in the new turn", () => {
    const convo = firstExchange();
    const next = appendUserTurn(convo, "compare", "IMG2");

    const images = next.flatMap((m) =>
      m.content.filter((b) => b.type === "image").map((b: any) => b.source.data),
    );
    expect(images).toEqual(["IMG1", "IMG2"]);
    // firstImage still resolves to the original screenshot (Save-button target).
    expect(firstImage(next)).toBe("IMG1");
  });

  it("round-trips a two-screenshot conversation through serialize/restore", () => {
    const convo = appendUserTurn(firstExchange(), "compare", "IMG2");
    expect(restoreConversation(serializeConversation(convo))).toEqual(convo);
  });

  it("appends a text-only follow-up when no new screenshot is added", () => {
    const convo = firstExchange();
    const next = appendUserTurn(convo, "why?");
    expect(turnHasImage(next[next.length - 1])).toBe(false);
  });
});

describe("compare-template plumbing", () => {
  const compare = templates.find((t) => t.label === "Compare");

  it("exposes a Compare template on numeric shortcut 6", () => {
    expect(compare).toBeDefined();
    expect(compare!.shortcut).toBe("6");
    // PromptBar maps key "6" to templates[6 - 1].
    expect(templates[parseInt("6", 10) - 1]).toBe(compare);
  });

  it("its prompt asks Claude to compare the two screenshots", () => {
    expect(compare!.prompt.toLowerCase()).toContain("two screenshots");
  });

  it("keeps all template shortcuts unique and sequential", () => {
    const shortcuts = templates.map((t) => t.shortcut);
    expect(new Set(shortcuts).size).toBe(shortcuts.length);
    expect(shortcuts).toEqual(templates.map((_, i) => String(i + 1)));
  });
});
