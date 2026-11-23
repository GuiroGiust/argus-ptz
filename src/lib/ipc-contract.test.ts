import { describe, expect, it } from "vitest";
import libRs from "../../src-tauri/src/lib.rs?raw";
import eventsRs from "../../src-tauri/src/events.rs?raw";
import { COMMANDS, EVENTS } from "./constants";

/**
 * `ui-ptz-speed-changed` is frontend-only. Rust never emits it; known, tracked separately.
 */
const EVENTS_WITHOUT_RUST_CONST = ["ui-ptz-speed-changed"] as const;

/** Non-test `src/` sources. Rust files stay read-only and are imported with `?raw`. */
const srcModules = import.meta.glob<string>(
  ["../**/*.{ts,tsx}", "!../**/*.test.ts", "!../**/*.test.tsx"],
  { query: "?raw", import: "default", eager: true },
);

function registeredCommands(source: string): Set<string> {
  const block = source.match(/generate_handler!\s*\[([\s\S]*?)\]/);
  if (!block) {
    throw new Error("generate_handler![ ... ] not found in lib.rs");
  }
  const names = new Set<string>();
  for (const rawLine of block[1].split("\n")) {
    const line = rawLine.replace(/\/\/.*$/, "").trim().replace(/,$/, "");
    if (!line) continue;
    const name = line.split("::").pop();
    if (name && /^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) {
      names.add(name);
    }
  }
  if (names.size === 0) {
    throw new Error("generate_handler![ ... ] parsed zero command names");
  }
  return names;
}

function rustEventValues(source: string): Set<string> {
  const values = new Set<string>();
  const re = /pub const\s+[A-Za-z0-9_]+\s*:\s*&str\s*=\s*"([^"]+)"/g;
  for (const match of source.matchAll(re)) {
    values.add(match[1]);
  }
  if (values.size === 0) {
    throw new Error('no `pub const X: &str = "x"` values parsed from events.rs');
  }
  return values;
}

function invokeLiterals(modules: Record<string, string>): string[] {
  const names = new Set<string>();
  const re = /invoke\s*(?:<[^>\n]*>)?\s*\(\s*"([^"]+)"/g;
  for (const [path, source] of Object.entries(modules)) {
    if (/\.test\.tsx?$/.test(path)) continue;
    for (const match of source.matchAll(re)) {
      names.add(match[1]);
    }
  }
  return [...names];
}

describe("IPC contract", () => {
  const commands = registeredCommands(libRs);
  const rustEvents = rustEventValues(eventsRs);
  const invokes = invokeLiterals(srcModules);

  it("registers every COMMANDS value in generate_handler!", () => {
    const missing = Object.values(COMMANDS).filter((name) => !commands.has(name));
    expect(missing).toEqual([]);
  });

  it("matches every EVENTS value to a Rust const, except the allow-list", () => {
    const allowed = new Set<string>(EVENTS_WITHOUT_RUST_CONST);
    const missing = Object.values(EVENTS).filter(
      (name) => !allowed.has(name) && !rustEvents.has(name),
    );
    expect(missing).toEqual([]);
    for (const name of EVENTS_WITHOUT_RUST_CONST) {
      expect(Object.values(EVENTS)).toContain(name);
      expect(rustEvents.has(name)).toBe(false);
    }
  });

  it("registers every invoke string literal from non-test src files", () => {
    expect(Object.keys(srcModules).length).toBeGreaterThan(0);
    expect(invokes.length).toBeGreaterThan(0);
    const missing = invokes.filter((name) => !commands.has(name));
    expect(missing).toEqual([]);
  });
});
