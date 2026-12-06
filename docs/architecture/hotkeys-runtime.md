# Hotkeys runtime (EPIC-008) — as-built

**Status:** Implemented (2026-07)  
**Epic:** [EPIC-008-Keyboard-Hotkeys.md](../epics/EPIC-008-Keyboard-Hotkeys.md)  
**Spec:** SPECIFICATION-TAURI.md §6.6  

## Goal

User-configurable keyboard chords for continuous PTZ holds and discrete camera actions, same semantics as Controller Remap where applicable.

## Data

| Item | Detail |
|------|--------|
| File | `{app_data}/HotkeyBindings.json` |
| Shape | `{ version: 1, bindings: { [action]: HotkeyChord } }` |
| Chord | `{ ctrl, alt, shift, key }` — `key` = `KeyboardEvent.code` (e.g. `ArrowUp`, `Digit1`, `KeyQ`) |
| Display | Ctrl → Alt → Shift → label (`KeyQ` → `Q`) |

### Hold actions (not in `DEFAULT_ACTIONS`)

`Pan Left/Right`, `Tilt Up/Down`, `Zoom In/Out`

Axis signs match joystick/mouse: **+pan = right**, **+tilt = up**, **+zoom = in**.

### Discrete actions

Exact strings from `DEFAULT_ACTIONS` / `dispatch_button_action`.

### Defaults

| Action | Chord |
|--------|--------|
| Tilt Up | `ArrowUp` |
| Tilt Down | `ArrowDown` |
| Pan Left | `ArrowLeft` |
| Pan Right | `ArrowRight` |
| Zoom In | `PageUp` |
| Zoom Out | `PageDown` |

## IPC (Rust)

| Command | Behavior |
|---------|----------|
| `get_hotkey_bindings` | Load file or defaults |
| `set_hotkey_binding` | Assign chord; **replace** other action if same chord |
| `clear_hotkey_binding` | Remove one action |
| `reset_hotkey_defaults` | Write defaults to disk |

Model/tests: `src-tauri/src/models/hotkeys.rs`  
Commands: `src-tauri/src/commands/hotkey_commands.rs`

## Frontend runtime (`useHotkeys`)

Mounted in `App.tsx` (always on).

| Concern | Behavior |
|---------|----------|
| Capture | `window` **capture** phase keydown/keyup |
| Modifiers | **Physical latch** from Shift/Ctrl/Alt keydown/keyup (not sticky `e.shiftKey` alone) so plain `1` and `Shift+1` coexist |
| Match | Exact chord (`ctrl/alt/shift/key`); bindings normalized with `canonicalizeChord` |
| Discrete | `dispatch_button_action` on keydown (no repeat). A rejection pushes one toast (`getErrorMessage`, kind `error`). Hold-axis invokes stay silent (they repeat every 50 ms). |
| Hold | `set_manual_ptz_axes` on interval (~50 ms); **release by physical `code` map** on keyup — never re-lookup bindings |
| Safety | Clear holds on `blur` + `visibilitychange` (hidden) |
| Gates | Backend `ptz_input_armed` (Main Cameras, Remap closed); skip when focus in input/textarea/contenteditable |
| Record mode | Hotkeys panel owns capture; runtime no-ops while `recordingAction` set |

### Hold release (important)

```text
keydown → heldByCode.set(e.code, action) → start interval
keyup   → heldByCode.delete(e.code)     → pushAxes or clear_manual_ptz_axes
```

Do **not** resolve action from bindings on keyup (breaks when the same `code` exists under multiple modifier chords).

### Joystick

`JoystickPreview` mouse/pointer only. Arrow keys are **not** handled locally (avoids double-drive with global holds).

## UI

- Nav section **Hotkeys**
- Categorized list, filter, Record / Clear / Reset defaults
- Conflict: warn + **Replace** before overwriting the other action’s chord

## Related

- PTZ path: [ptz-active-camera-path.md](./ptz-active-camera-path.md)
- Connect status (re-select active camera): FE `connectCamera` skips optimistic Connecting when already Connected/Streaming; backend re-emits status when probe is skipped
