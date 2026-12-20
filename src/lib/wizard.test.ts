import { describe, it, expect } from "vitest";
import {
  WIZARD_STEPS,
  initialWizardState,
  canAdvance,
  isFirstStep,
  isLastStep,
  nextStep,
  prevStep,
  markKeyValidated,
  markHotkeyConfirmed,
  markKeySkipped,
  type WizardState,
} from "./wizard";

describe("keyless mode (use with Claude Code only)", () => {
  it("skipping the key lets the apiKey step advance without a validated key", () => {
    const base: WizardState = { step: "apiKey", keyValidated: false, hotkeyConfirmed: false };
    expect(canAdvance(base)).toBe(false);
    const skipped = markKeySkipped(base, true);
    expect(canAdvance(skipped)).toBe(true);
    expect(nextStep(skipped).step).toBe("hotkey");
  });

  it("skipping does not bypass the hotkey confirmation", () => {
    const s: WizardState = { step: "hotkey", keyValidated: false, keySkipped: true, hotkeyConfirmed: false };
    expect(canAdvance(s)).toBe(false);
  });

  it("taking the skip back blocks the apiKey step again", () => {
    const base: WizardState = { step: "apiKey", keyValidated: false, hotkeyConfirmed: false };
    expect(canAdvance(markKeySkipped(markKeySkipped(base, true), false))).toBe(false);
  });
});

describe("initial state", () => {
  it("starts on welcome with no guards satisfied", () => {
    expect(initialWizardState()).toEqual({
      step: "welcome",
      keyValidated: false,
      hotkeyConfirmed: false,
    });
  });

  it("welcome is the first step and done is the last", () => {
    expect(isFirstStep(initialWizardState())).toBe(true);
    expect(isLastStep({ step: "done", keyValidated: true, hotkeyConfirmed: true })).toBe(true);
  });
});

describe("canAdvance guards", () => {
  it("welcome always advances", () => {
    expect(canAdvance(initialWizardState())).toBe(true);
  });

  it("apiKey blocks until the key is validated", () => {
    const base: WizardState = { step: "apiKey", keyValidated: false, hotkeyConfirmed: false };
    expect(canAdvance(base)).toBe(false);
    expect(canAdvance(markKeyValidated(base, true))).toBe(true);
  });

  it("hotkey blocks until the hotkey is confirmed", () => {
    const base: WizardState = { step: "hotkey", keyValidated: true, hotkeyConfirmed: false };
    expect(canAdvance(base)).toBe(false);
    expect(canAdvance(markHotkeyConfirmed(base, true))).toBe(true);
  });

  it("done never advances", () => {
    expect(canAdvance({ step: "done", keyValidated: true, hotkeyConfirmed: true })).toBe(false);
  });
});

describe("nextStep", () => {
  it("moves welcome -> apiKey", () => {
    expect(nextStep(initialWizardState()).step).toBe("apiKey");
  });

  it("refuses to leave apiKey without a validated key", () => {
    const blocked: WizardState = { step: "apiKey", keyValidated: false, hotkeyConfirmed: false };
    expect(nextStep(blocked)).toBe(blocked);
    expect(nextStep(blocked).step).toBe("apiKey");
  });

  it("refuses to leave hotkey without confirmation", () => {
    const blocked: WizardState = { step: "hotkey", keyValidated: true, hotkeyConfirmed: false };
    expect(nextStep(blocked).step).toBe("hotkey");
  });

  it("runs the full happy path to done", () => {
    let s = initialWizardState();
    s = nextStep(s); // welcome -> apiKey
    s = markKeyValidated(s, true);
    s = nextStep(s); // apiKey -> hotkey
    s = markHotkeyConfirmed(s, true);
    s = nextStep(s); // hotkey -> done
    expect(s.step).toBe("done");
  });

  it("never advances past the last step", () => {
    const done: WizardState = { step: "done", keyValidated: true, hotkeyConfirmed: true };
    expect(nextStep(done).step).toBe("done");
  });
});

describe("prevStep", () => {
  it("moves apiKey -> welcome", () => {
    const s: WizardState = { step: "apiKey", keyValidated: true, hotkeyConfirmed: false };
    expect(prevStep(s).step).toBe("welcome");
  });

  it("is a no-op on the first step", () => {
    const s = initialWizardState();
    expect(prevStep(s)).toBe(s);
  });

  it("back navigation is not gated by guards", () => {
    const s: WizardState = { step: "hotkey", keyValidated: false, hotkeyConfirmed: false };
    expect(prevStep(s).step).toBe("apiKey");
  });
});

describe("WIZARD_STEPS ordering", () => {
  it("is the canonical four-step sequence", () => {
    expect([...WIZARD_STEPS]).toEqual(["welcome", "apiKey", "hotkey", "done"]);
  });
});
