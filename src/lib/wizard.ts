// First-run wizard state machine — pure logic, no DOM/Tauri deps so it can be
// unit-tested in isolation. The Svelte component drives side effects (key save,
// key test, hotkey register) and reflects their outcome back via the reducers.

export type WizardStep = 'welcome' | 'apiKey' | 'hotkey' | 'done';

// Ordered list defines both the sequence and the forward/back navigation.
export const WIZARD_STEPS: readonly WizardStep[] = ['welcome', 'apiKey', 'hotkey', 'done'];

export interface WizardState {
    step: WizardStep;
    // API key was saved and passed the key test — required to leave the apiKey step.
    keyValidated: boolean;
    // User chose to use ShotSense with Claude Code only (C copies the path),
    // without an API key — also allows leaving the apiKey step.
    keySkipped?: boolean;
    // User confirmed the capture hotkey works — required to leave the hotkey step.
    hotkeyConfirmed: boolean;
}

export function initialWizardState(): WizardState {
    return { step: 'welcome', keyValidated: false, hotkeyConfirmed: false };
}

// Guard: may the user move forward from the current step?
export function canAdvance(state: WizardState): boolean {
    switch (state.step) {
        case 'welcome':
            return true;
        case 'apiKey':
            return state.keyValidated || state.keySkipped === true;
        case 'hotkey':
            return state.hotkeyConfirmed;
        case 'done':
            return false;
    }
}

export function isFirstStep(state: WizardState): boolean {
    return WIZARD_STEPS.indexOf(state.step) === 0;
}

export function isLastStep(state: WizardState): boolean {
    return WIZARD_STEPS.indexOf(state.step) === WIZARD_STEPS.length - 1;
}

// Advance one step if the guard allows it; otherwise return the state unchanged.
export function nextStep(state: WizardState): WizardState {
    if (!canAdvance(state)) return state;
    const idx = WIZARD_STEPS.indexOf(state.step);
    if (idx >= WIZARD_STEPS.length - 1) return state;
    return { ...state, step: WIZARD_STEPS[idx + 1] };
}

// Go back one step. Always allowed (no guard); no-op on the first step.
export function prevStep(state: WizardState): WizardState {
    const idx = WIZARD_STEPS.indexOf(state.step);
    if (idx <= 0) return state;
    return { ...state, step: WIZARD_STEPS[idx - 1] };
}

export function markKeyValidated(state: WizardState, validated: boolean): WizardState {
    return { ...state, keyValidated: validated };
}

export function markKeySkipped(state: WizardState, skipped: boolean): WizardState {
    return { ...state, keySkipped: skipped };
}

export function markHotkeyConfirmed(state: WizardState, confirmed: boolean): WizardState {
    return { ...state, hotkeyConfirmed: confirmed };
}
