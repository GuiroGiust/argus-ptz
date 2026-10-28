# EPIC-008 — Keyboard Hotkey Mapping

**Status:** Implemented (operator polish verified)  
**Priority:** Medium  
**Estimated Effort:** 1–1.5 weeks  
**Dependencies:** EPIC-001 (keybind path exists as hardcoded fallback), EPIC-002 (action name SSOT / `dispatch_button_action`)  
**Last Updated:** 2026-07-17  
**Skills:** React + Zustand UI Engineer · Tauri Rust Architect  
**As-built:** [hotkeys-runtime.md](../architecture/hotkeys-runtime.md)  

## Description

Replace the fixed arrow/zoom keyboard fallback with a **dedicated Hotkeys view** where operators map any command from a large, categorized list to single keys or modifier combinations (`F1`, `1`, `Ctrl+Alt+Q`, `Shift+T`, etc.).

Defaults seed the former `useKeyboardPtz` map (arrows + PageUp/PageDown). Hard-coded hook removed; runtime is app-level `useHotkeys`.

## Explicitly out of scope

| Item | Home |
|------|------|
| Controller HID / Layer 1–2 remap | EPIC-002 |
| Mouse joystick | Existing PTZ panel |
| Global OS-level hooks when app unfocused | Optional later; MVP = focused Argus window |
| Chord sequences (press A then B) | Combinations = simultaneous modifiers only |

## User stories

### US-008-1: Hotkeys mapping view (primary)

**As a** camera operator  
**I want** a separate sidebar/nav view dedicated to keyboard hotkeys  
**So that** I can map a large set of commands without crowding Controller Remap.

**Acceptance Criteria:**
- [x] New nav section (e.g. **Hotkeys**) or clear entry under Controller that opens a **full-page** mapping UI (not a tiny dialog).
- [x] Commands listed in **categories** (same spirit as `DEFAULT_ACTIONS` / camera control groups), e.g.:
  - Camera select / next-prev  
  - Preset load / save  
  - PTZ discrete (focus, WB, AI lock, reset, speeds)  
  - Continuous PTZ (pan/tilt/zoom hold — optional if represented as hold-keys)  
  - App (layout, nav — optional later)  
- [x] Each row: **Action** · **Current binding** · **Record/Learn** · **Clear**.
- [x] Simple keys: letters, digits, F1–F12, arrows, PageUp/Down, Home/End, etc.
- [x] Combinations: **Ctrl**, **Shift**, **Alt** (Left/Right unified as modifier class) with a non-modifier key, e.g. `Ctrl+Alt+Q`, `Alt+1`, `Ctrl+Shift+T`.
- [x] Display string SSOT: human-readable chord like `Ctrl+Shift+T` (canonical order: Ctrl, Alt, Shift, then key).
- [x] Conflict detection: binding already used → warn and offer replace.
- [x] Persist to app data (e.g. `HotkeyBindings.json`) + load on startup.
- [x] Respect **PTZ input armed** (Main Cameras only, Remap closed) for camera-affecting actions — same gate as controller.
- [x] Ignore keys when focus is in `<input>` / `<textarea>` / contenteditable (existing keyboard PTZ rule).

**Tasks (sketch):**

| ID | Name | Effort |
|----|------|--------|
| **8.1.1** | Data model: `HotkeyChord` + `HotkeyBinding` (action → chord) serde + file IO | M |
| **8.1.2** | Commands: `get_hotkey_bindings`, `set_hotkey_binding`, `clear_hotkey_binding`, `reset_hotkey_defaults` | S |
| **8.1.3** | Global key listener (Rust or FE) → match chord → `execute_action` / PTZ hold | L |
| **8.1.4** | Hotkeys view UI: categorized list, record mode, conflicts | L |
| **8.1.5** | Seed defaults from current `useKeyboardPtz` map; migrate path | S |

---

### US-008-2: Runtime dispatch & hold semantics

**As a** system  
**I want** hotkeys to fire the same action pipeline as controller buttons  
**So that** remap and hotkeys stay consistent.

**Acceptance Criteria:**
- [x] Discrete actions call shared `dispatch_button_action` / `ButtonActionService::execute_action` with exact `DEFAULT_ACTIONS` strings.
- [x] Hold keys for continuous pan/tilt/zoom (if mapped) use the same loop path as keyboard PTZ today (`set_manual_ptz_axes` / stop on release).
- [x] Modifier-only presses do not fire actions.
- [x] `tsc --noEmit` + unit tests for chord parse/canonicalize/conflict.

---

## UX sketch

```
┌ Sidebar: Cameras | Settings | Controller | Hotkeys | Advanced
└─────────────────────────────────────────────────────────────
  Hotkeys
  ┌ Filter [____________]  [Reset defaults]
  │
  │ ▼ Camera selection
  │   Select Camera 1     [ F1          ] [Record] [×]
  │   Select Camera 2     [ F2          ] …
  │   Camera Next         [ Ctrl+Tab    ] …
  │
  │ ▼ Presets
  │   Preset Load 1       [ 1           ] …
  │   Preset Save 1       [ Ctrl+1      ] …
  │
  │ ▼ Speed
  │   Default Speed Up    [ ] …
  │   Zoom Speed Up       [ ] …
```

Record mode: status “Press a key or combination…”; Esc cancels; Backspace clears.

## Architecture notes (as-built)

| Option | Notes |
|--------|--------|
| **FE keydown/keyup (chosen)** | Capture-phase on `window`; focused WebView only (MVP) |
| **Rust global shortcuts** | Deferred — only if background hotkeys required |

Canonical chord type (Rust/TS aligned):

```ts
interface HotkeyChord {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  key: string; // "KeyQ", "Digit1", "F5", "ArrowLeft" (KeyboardEvent.code preferred)
}
```

Display with `code` → label map (`KeyQ` → `Q`, `Digit1` → `1`). Order: Ctrl, Alt, Shift, key.

**Runtime rules (must keep):**

1. Modifiers from **physical** Shift/Ctrl/Alt latch (plain `1` + `Shift+1` coexist).  
2. Hold release by **`e.code` → action map** on keyup — never re-resolve from bindings.  
3. Hold axis signs: **+tilt = up** (same as joystick).  
4. Joystick does **not** handle arrow keys locally.

Full detail: [hotkeys-runtime.md](../architecture/hotkeys-runtime.md).

## Verification

1. Map `F1` → Select Camera 1; press F1 on Main Cameras → camera switches.  
2. Map `Ctrl+Shift+P` → Preset Load 1; combination works; Shift alone does not.  
3. Conflict: assign same chord twice → warning.  
4. Restart app → bindings restored.  
5. Open Remap / leave Cameras → hotkeys for PTZ/actions do not fire.  
6. Typing in a text field → hotkeys suppressed.  
7. Tap arrow once → stick moves and **returns to center on release** (no stick until tab-out).  
8. Bind `1` and `Shift+1` to different actions → both fire correctly.  
9. Tilt Up moves stick **up**; Tilt Down moves stick **down**.

## Relation to existing code

| Existing | Role after epic |
|----------|-----------------|
| `useKeyboardPtz` | **Removed** — defaults only |
| `useHotkeys` | App-level runtime |
| `DEFAULT_ACTIONS` | Action catalog SSOT for discrete rows |
| Hold action names | `Pan/Tilt/Zoom *` in `lib/hotkeys.ts` + Rust defaults |
| `ptz_input_armed` | Gate camera-affecting hotkeys |

## Post-ship polish (2026-07-17)

| Fix | Summary |
|-----|---------|
| Tilt polarity | `HOLD_AXIS_MAP` +tilt = up |
| Chord coexistence | Physical modifier latch + exact match |
| Sticky holds | Release by physical code map; capture-phase keyup |
| Joystick conflict | Removed SVG arrow key handlers |
| Connecting stuck | Related FE/backend connect status (re-select active camera) |

## Success definition

Operators manage all keyboard shortcuts in one categorized view, including multi-modifier chords, with persistence and the same action semantics as controller remap. **Operator verified** for hold release and plain vs Shift+ sibling chords.
