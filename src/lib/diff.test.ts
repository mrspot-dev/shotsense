import { describe, it, expect } from "vitest";
import {
  createUserTurn,
  appendUserTurn,
  appendAssistantTurn,
  turnImageCount,
  turnText,
  firstImage,
  serializeConversation,
  restoreConversation,
} from "./conversation";
import { lastImage } from "./checkpoint";
import { templates, COMPARE_PROMPT, COMPARE_LATEST_PROMPT } from "./stores/templates";

// D (Diff) in the capture overlay: the earlier screenshot plus the new one,
// asked with the Compare template, as one ordinary user turn.
describe("Diff turn", () => {
  it("puts the older screenshot first, the new one second, the question last", () => {
    const turn = createUserTurn(COMPARE_PROMPT, ["BEFORE", "AFTER"]);
    expect(turn.role).toBe("user");
    expect(turn.content.map((b) => b.type)).toEqual(["image", "image", "text"]);
    expect(turn.content.slice(0, 2).map((b: any) => b.source.data)).toEqual(["BEFORE", "AFTER"]);
    expect(turnImageCount(turn)).toBe(2);
    expect(turnText(turn)).toBe(COMPARE_PROMPT);
  });

  it("asks the same question as the Compare template on shortcut 6", () => {
    expect(templates.find((t) => t.shortcut === "6")!.prompt).toBe(COMPARE_PROMPT);
  });

  it("asks about the latest pair when appended to a longer conversation", () => {
    expect(COMPARE_LATEST_PROMPT).toContain("previous screenshot");
    expect(COMPARE_LATEST_PROMPT).not.toContain("first and the second");
  });

  it("skips a missing image instead of sending an empty image block", () => {
    const turn = createUserTurn("q", [null, "AFTER"]);
    expect(turnImageCount(turn)).toBe(1);
    expect(createUserTurn("q", null).content).toEqual([{ type: "text", text: "q" }]);
  });

  it("keeps a single screenshot working as before", () => {
    expect(createUserTurn("q", "IMG")).toEqual(createUserTurn("q", ["IMG"]));
  });

  it("survives the history round-trip and allows follow-ups", () => {
    let convo = appendAssistantTurn([createUserTurn(COMPARE_PROMPT, ["BEFORE", "AFTER"])], "The badge turned green.");
    convo = restoreConversation(serializeConversation(convo));
    expect(convo).toHaveLength(2);
    const next = appendUserTurn(convo, "anything else?");
    expect(next).toHaveLength(3);
    // Save-button target on resume vs. the next Diff's base (newest shot).
    expect(firstImage(next)).toBe("BEFORE");
    expect(lastImage(next)).toBe("AFTER");
  });

  it("serializes image blocks with the marker get_latest_image filters on", () => {
    const json = serializeConversation([createUserTurn("q", "IMG")]);
    expect(json).toContain('"type":"image"');
  });
});
