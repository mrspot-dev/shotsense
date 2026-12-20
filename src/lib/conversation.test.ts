import { describe, it, expect } from "vitest";
import {
  createUserTurn,
  createAssistantTurn,
  appendUserTurn,
  appendAssistantTurn,
  turnText,
  turnHasImage,
  firstImage,
  serializeConversation,
  restoreConversation,
  type ConversationMessage,
} from "./conversation";

describe("createUserTurn", () => {
  it("builds a text-only turn when no image is given", () => {
    expect(createUserTurn("hello")).toEqual({
      role: "user",
      content: [{ type: "text", text: "hello" }],
    });
  });

  it("prepends an image block before the text when a screenshot is given", () => {
    const turn = createUserTurn("what is this?", "AAAA");
    expect(turn.content[0]).toEqual({
      type: "image",
      source: { type: "base64", media_type: "image/png", data: "AAAA" },
    });
    expect(turn.content[1]).toEqual({ type: "text", text: "what is this?" });
  });
});

describe("append helpers", () => {
  it("appendUserTurn returns a new array with the user turn at the end", () => {
    const base: ConversationMessage[] = [createAssistantTurn("hi")];
    const next = appendUserTurn(base, "follow up");
    expect(next).toHaveLength(2);
    expect(next[1]).toEqual(createUserTurn("follow up"));
    // Original array is untouched (immutability).
    expect(base).toHaveLength(1);
  });

  it("appendAssistantTurn returns a new array with the assistant turn at the end", () => {
    const base = appendUserTurn([], "prompt", "IMG");
    const next = appendAssistantTurn(base, "answer");
    expect(next).toHaveLength(2);
    expect(next[1]).toEqual({ role: "assistant", content: [{ type: "text", text: "answer" }] });
    expect(base).toHaveLength(1);
  });
});

describe("turn accessors", () => {
  it("turnText concatenates every text block", () => {
    const msg: ConversationMessage = {
      role: "assistant",
      content: [
        { type: "text", text: "part one " },
        { type: "text", text: "part two" },
      ],
    };
    expect(turnText(msg)).toBe("part one part two");
  });

  it("turnHasImage / firstImage detect the screenshot", () => {
    const withImg = createUserTurn("q", "PNG");
    const withoutImg = createUserTurn("q");
    expect(turnHasImage(withImg)).toBe(true);
    expect(turnHasImage(withoutImg)).toBe(false);
    expect(firstImage([withoutImg, withImg])).toBe("PNG");
    expect(firstImage([withoutImg])).toBeNull();
  });
});

describe("serialize / restore round-trip", () => {
  it("restores an identical conversation from its serialized form", () => {
    const original = appendAssistantTurn(
      appendUserTurn([], "look at this", "BASE64DATA"),
      "sure, here is what I see",
    );
    const restored = restoreConversation(serializeConversation(original));
    expect(restored).toEqual(original);
  });

  it("returns [] for null, empty, or malformed JSON (legacy rows)", () => {
    expect(restoreConversation(null)).toEqual([]);
    expect(restoreConversation("")).toEqual([]);
    expect(restoreConversation("not json")).toEqual([]);
    expect(restoreConversation("{}")).toEqual([]);
    expect(restoreConversation('[{"role":"bogus","content":[]}]')).toEqual([]);
    expect(restoreConversation('[{"role":"user"}]')).toEqual([]);
  });
});
