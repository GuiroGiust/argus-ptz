/**
 * Keyboard hotkey helpers (EPIC-008).
 * Chord identity uses `KeyboardEvent.code`; display order is Ctrl → Alt → Shift → key.
 */

import { DEFAULT_ACTIONS } from "./constants";

export interface HotkeyChord {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  /** `KeyboardEvent.code` e.g. KeyQ, Digit1, F5, ArrowLeft */
  key: string;
}

/** Continuous PTZ hold actions (not in DEFAULT_ACTIONS). */
export const HOLD_ACTIONS = [
  "Pan Left",
  "Pan Right",
  "Tilt Up",
  "Tilt Down",
  "Zoom In",
  "Zoom Out",
] as const;

/** App-level actions handled in the frontend (never sent to dispatch_button_action). */
export const APP_ACTIONS = [
  "Layout Next",
  "Layout Grid",
  "Layout Pip",
  "Layout List",
  "Go to Cameras",
  "Go to Settings",
  "Go to Controller",
  "Go to Hotkeys",
  "Go to Advanced",
] as const;

export type AppAction = (typeof APP_ACTIONS)[number];

export function isAppAction(action: string): action is AppAction {
  return (APP_ACTIONS as readonly string[]).includes(action);
}

export type HoldAction = (typeof HOLD_ACTIONS)[number];

/**
 * Axis contribution while a hold action key is pressed.
 * Sign convention matches joystick / mouse: **+tilt = up**, **+pan = right**.
 */
export const HOLD_AXIS_MAP: Record<
  HoldAction,
  { pan?: number; tilt?: number; zoom?: number }
> = {
  "Pan Left": { pan: -1 },
  "Pan Right": { pan: 1 },
  "Tilt Up": { tilt: 1 },
  "Tilt Down": { tilt: -1 },
  "Zoom In": { zoom: 1 },
  "Zoom Out": { zoom: -1 },
};

export function isHoldAction(action: string): action is HoldAction {
  return (HOLD_ACTIONS as readonly string[]).includes(action);
}

/** Seed matching legacy `useKeyboardPtz` (codes, not `key`). */
export function defaultHotkeyBindings(): Record<string, HotkeyChord> {
  return {
    "Tilt Up": { ctrl: false, alt: false, shift: false, key: "ArrowUp" },
    "Tilt Down": { ctrl: false, alt: false, shift: false, key: "ArrowDown" },
    "Pan Left": { ctrl: false, alt: false, shift: false, key: "ArrowLeft" },
    "Pan Right": { ctrl: false, alt: false, shift: false, key: "ArrowRight" },
    "Zoom In": { ctrl: false, alt: false, shift: false, key: "PageUp" },
    "Zoom Out": { ctrl: false, alt: false, shift: false, key: "PageDown" },
  };
}

export function isModifierCode(code: string): boolean {
  return (
    code === "ControlLeft" ||
    code === "ControlRight" ||
    code === "AltLeft" ||
    code === "AltRight" ||
    code === "ShiftLeft" ||
    code === "ShiftRight" ||
    code === "MetaLeft" ||
    code === "MetaRight" ||
    code === "OSLeft" ||
    code === "OSRight"
  );
}

export function canonicalizeChord(chord: HotkeyChord): HotkeyChord | null {
  const key = chord.key.trim();
  if (!key || isModifierCode(key)) return null;
  return {
    ctrl: !!chord.ctrl,
    alt: !!chord.alt,
    shift: !!chord.shift,
    key,
  };
}

export function chordsEqual(a: HotkeyChord, b: HotkeyChord): boolean {
  return (
    a.ctrl === b.ctrl &&
    a.alt === b.alt &&
    a.shift === b.shift &&
    a.key === b.key
  );
}

export function codeToLabel(code: string): string {
  switch (code) {
    case "ArrowUp":
      return "↑";
    case "ArrowDown":
      return "↓";
    case "ArrowLeft":
      return "←";
    case "ArrowRight":
      return "→";
    case "PageUp":
      return "PageUp";
    case "PageDown":
      return "PageDown";
    case "Escape":
      return "Esc";
    case "Backspace":
      return "Backspace";
    case "Enter":
      return "Enter";
    case "Space":
      return "Space";
    case "Tab":
      return "Tab";
    case "Home":
      return "Home";
    case "End":
      return "End";
    case "Insert":
      return "Insert";
    case "Delete":
      return "Delete";
    case "NumpadAdd":
      return "Num+";
    case "NumpadSubtract":
      return "Num-";
    case "NumpadMultiply":
      return "Num*";
    case "NumpadDivide":
      return "Num/";
    case "Equal":
      return "=";
    case "Minus":
      return "-";
    case "Comma":
      return ",";
    case "Period":
      return ".";
    case "Slash":
      return "/";
    case "Backslash":
      return "\\";
    case "Semicolon":
      return ";";
    case "Quote":
      return "'";
    case "BracketLeft":
      return "[";
    case "BracketRight":
      return "]";
    case "Backquote":
      return "`";
    default:
      break;
  }
  if (code.startsWith("Key") && code.length === 4) return code.slice(3);
  if (code.startsWith("Digit") && code.length === 6) return code.slice(5);
  if (code.startsWith("Numpad") && code.length === 7) return `Num${code.slice(6)}`;
  if (/^F\d{1,2}$/.test(code)) return code;
  return code;
}

/** Canonical display: `Ctrl+Alt+Shift+T`. */
export function formatChord(chord: HotkeyChord | null | undefined): string {
  if (!chord) return "";
  const parts: string[] = [];
  if (chord.ctrl) parts.push("Ctrl");
  if (chord.alt) parts.push("Alt");
  if (chord.shift) parts.push("Shift");
  parts.push(codeToLabel(chord.key));
  return parts.join("+");
}

/** Build chord from a keyboard event (ignores pure modifier keys). */
export function chordFromEvent(e: KeyboardEvent): HotkeyChord | null {
  if (isModifierCode(e.code)) return null;
  return canonicalizeChord({
    ctrl: e.ctrlKey || e.metaKey,
    alt: e.altKey,
    shift: e.shiftKey,
    key: e.code,
  });
}

/**
 * Build chord using **physical** modifier tracking (not only `e.shiftKey`).
 * Avoids cases where a Shift+ binding "eats" the plain key because event
 * modifier flags stay sticky across keydowns.
 */
export function chordFromEventWithMods(
  e: KeyboardEvent,
  mods: { ctrl: boolean; alt: boolean; shift: boolean },
): HotkeyChord | null {
  if (isModifierCode(e.code)) return null;
  return canonicalizeChord({
    ctrl: mods.ctrl,
    alt: mods.alt,
    shift: mods.shift,
    key: e.code,
  });
}

/** Update tracked modifiers from a keydown/keyup on modifier keys. */
export function applyModifierKeyState(
  mods: { ctrl: boolean; alt: boolean; shift: boolean },
  code: string,
  down: boolean,
): void {
  switch (code) {
    case "ControlLeft":
    case "ControlRight":
    case "MetaLeft":
    case "MetaRight":
    case "OSLeft":
    case "OSRight":
      mods.ctrl = down;
      break;
    case "AltLeft":
    case "AltRight":
      mods.alt = down;
      break;
    case "ShiftLeft":
    case "ShiftRight":
      mods.shift = down;
      break;
    default:
      break;
  }
}

export function findChordConflict(
  bindings: Record<string, HotkeyChord>,
  chord: HotkeyChord,
  exceptAction?: string,
): string | null {
  for (const [action, existing] of Object.entries(bindings)) {
    if (exceptAction && action === exceptAction) continue;
    if (chordsEqual(existing, chord)) return action;
  }
  return null;
}

/**
 * Exact-match action for a chord. Coerces booleans so IPC/JSON quirks cannot
 * make `shift: false` fail to match a plain key when a Shift+ sibling exists.
 */
export function matchActionForChord(
  bindings: Record<string, HotkeyChord>,
  pressed: HotkeyChord,
): string | undefined {
  const want = chordKey(pressed);
  for (const [action, chord] of Object.entries(bindings)) {
    const c = canonicalizeChord(chord);
    if (!c) continue;
    if (chordKey(c) === want) return action;
  }
  return undefined;
}

/** Reverse lookup: chord key string → action (for O(1) match use map). */
export function buildChordLookup(
  bindings: Record<string, HotkeyChord>,
): Map<string, string> {
  const map = new Map<string, string>();
  for (const [action, chord] of Object.entries(bindings)) {
    const c = canonicalizeChord(chord);
    if (!c) continue;
    map.set(chordKey(c), action);
  }
  return map;
}

export function chordKey(chord: HotkeyChord): string {
  return `${chord.ctrl ? 1 : 0}${chord.alt ? 1 : 0}${chord.shift ? 1 : 0}:${chord.key}`;
}

export interface HotkeyCategory {
  label: string;
  actions: readonly string[];
}

/** Categorized list for the Hotkeys panel. */
export const HOTKEY_CATEGORIES: readonly HotkeyCategory[] = [
  {
    label: "Continuous PTZ",
    actions: HOLD_ACTIONS,
  },
  {
    label: "Camera selection",
    actions: [
      "Select Camera 1",
      "Select Camera 2",
      "Select Camera 3",
      "Select Camera 4",
      "Select Camera 5",
      "Select Camera 6",
      "Select Camera 7",
      "Select Camera 8",
      "Camera Next",
      "Camera Previous",
    ],
  },
  {
    label: "Presets",
    actions: [
      "Preset Load 1",
      "Preset Load 2",
      "Preset Load 3",
      "Preset Load 4",
      "Preset Load 5",
      "Preset Load 6",
      "Preset Load 7",
      "Preset Load 8",
      "Preset Save 1",
      "Preset Save 2",
      "Preset Save 3",
      "Preset Save 4",
      "Preset Save 5",
      "Preset Save 6",
      "Preset Save 7",
      "Preset Save 8",
    ],
  },
  {
    label: "Focus",
    actions: ["Focus Near", "Focus Far", "Auto Focus"],
  },
  {
    label: "Exposure",
    actions: ["Exposure Up", "Exposure Down", "Auto Exposure"],
  },
  {
    label: "White balance",
    actions: [
      "White Balance One Shot",
      "White Balance 3200K",
      "White Balance 4300K",
      "White Balance 5600K",
      "White Balance 6500K",
    ],
  },
  {
    label: "AI / tracking",
    actions: [
      "AI Mode Off",
      "AI Mode Normal Tracking",
      "AI Mode Upper Body",
      "AI Mode Group",
      "Tracking Mode Headroom",
      "Tracking Mode Standard",
      "Tracking Mode Motion",
      "AI Lock On",
      "AI Lock Off",
    ],
  },
  {
    label: "Other",
    actions: [
      "Reset Camera Position",
      "Default Speed Up",
      "Default Speed Down",
      "Zoom Speed Up",
      "Zoom Speed Down",
    ],
  },
  {
    label: "App",
    actions: APP_ACTIONS,
  },
] as const;

/** All assignable hotkey action names. */
export const ALL_HOTKEY_ACTIONS: readonly string[] = [
  ...HOLD_ACTIONS,
  ...DEFAULT_ACTIONS,
  ...APP_ACTIONS,
];

export function isTextEntryTarget(target: EventTarget | null): boolean {
  if (!target || !(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;
  if (target.isContentEditable) return true;
  return !!target.closest("[contenteditable='true']");
}
