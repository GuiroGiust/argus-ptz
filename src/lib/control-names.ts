/**
 * Control name helpers — axis / dpad / button labels use a single pattern:
 * uppercase tokens (L1, LT, X, DPAD_UP, DPAD_UP_LEFT).
 */

/** Normalize a control name for display and matching (trim + UPPERCASE). */
export function normalizeControlName(name: string): string {
  return name.trim().replace(/\s+/g, "_").toUpperCase();
}

/** True when two control names refer to the same control (case-insensitive). */
export function controlNamesEqual(a: string, b: string): boolean {
  if (!a || !b) return !a && !b;
  return normalizeControlName(a) === normalizeControlName(b);
}

/** Format currently pressed buttons for the Last Button readout (e.g. `L1+X`). */
export function formatPressedButtons(buttons: Iterable<string>): string {
  const list = Array.from(buttons)
    .map(normalizeControlName)
    .filter(Boolean);
  // Stable order for readability
  list.sort((a, b) => a.localeCompare(b));
  return list.join("+");
}

export interface ButtonMappingLike {
  action: string;
  primary_button: string;
  secondary_button: string | null;
}

/** Rows that only define combo modifiers — not fireable commands. */
function isFireableAction(action: string): boolean {
  return !action.startsWith("Combination Button");
}

/**
 * Resolve the action for the current pressed set.
 * - 0 or >2 buttons: no command (ignore 3+ including dpad)
 * - 1 button: solo mapping (primary only, no secondary)
 * - 2 buttons: combo mapping (primary+secondary in either order)
 */
export function resolveButtonCommand(
  pressed: Iterable<string>,
  mappings: ButtonMappingLike[],
): { action: string; chord: string } | null {
  const set = new Set(
    Array.from(pressed).map(normalizeControlName).filter(Boolean),
  );
  if (set.size === 0 || set.size > 2) return null;

  const list = Array.from(set).sort((a, b) => a.localeCompare(b));
  const fireable = mappings.filter((m) => isFireableAction(m.action));

  if (list.length === 1) {
    const b = list[0];
    const match = fireable.find((m) => {
      const p = normalizeControlName(m.primary_button);
      const s = m.secondary_button ? normalizeControlName(m.secondary_button) : "";
      return p === b && !s;
    });
    if (!match) return null;
    return { action: match.action, chord: b };
  }

  const [a, b] = list;
  const match = fireable.find((m) => {
    if (!m.secondary_button) return false;
    const p = normalizeControlName(m.primary_button);
    const s = normalizeControlName(m.secondary_button);
    return (p === a && s === b) || (p === b && s === a);
  });
  if (!match) return null;
  // Prefer Button1+Button2 display order from the mapping
  const p = normalizeControlName(match.primary_button);
  const s = normalizeControlName(match.secondary_button!);
  return { action: match.action, chord: `${p}+${s}` };
}

/** Normalize button mapping fields for storage / matching. */
export function normalizeButtonMapping<T extends ButtonMappingLike>(m: T): T {
  const secondary = m.secondary_button ? normalizeControlName(m.secondary_button) : "";
  return {
    ...m,
    primary_button: m.primary_button ? normalizeControlName(m.primary_button) : "",
    secondary_button: secondary || null,
  };
}
