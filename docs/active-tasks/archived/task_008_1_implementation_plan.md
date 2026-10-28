# Implementation Plan — task_008_1

## Approach

1. **Rust model + file IO** — `HotkeyChord` (ctrl/alt/shift + `code`), `HotkeyBindingsFile` in app data `HotkeyBindings.json`. Defaults = continuous PTZ from legacy keyboard map.
2. **Tauri commands** — get / set (with conflict replace) / clear / reset defaults. No AppState lock needed (file + FE cache).
3. **FE runtime** — App-level `useHotkeys`: match chord → hold axes (`set_manual_ptz_axes`) or `dispatch_button_action`. Skip inputs, Esc/Backspace in record mode handled by UI only.
4. **UI** — Full-page Hotkeys nav: filter, categories (hold + DEFAULT_ACTIONS groups), record, clear, reset.
5. **Remove** hard-coded `useKeyboardPtz` from PTZ panel; keep module only if still referenced as docs, else delete.

## Chord rules

- Canonical order for display: Ctrl, Alt, Shift, then key label from `code`.
- Modifier-only (ControlLeft, ShiftLeft, …) never bind/fire.
- Conflict: one chord → at most one action; set replaces prior owner.
