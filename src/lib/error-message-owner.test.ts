import { describe, expect, it } from "vitest";

const srcModules = import.meta.glob<string>(
  ["../**/*.{ts,tsx}", "!../**/*.test.ts", "!../**/*.test.tsx"],
  { query: "?raw", import: "default", eager: true },
);

const OWNER = "../lib/error-message.ts";
const OWNER_ALT = "./error-message.ts";
const ERRNAME = "(?:err|e|error|reason|ex|cause|caught)";
const PATTERNS = [
  new RegExp(`\\bString\\(\\s*${ERRNAME}\\s*!?\\s*\\)`, "g"),
  new RegExp(`\\$\\{\\s*${ERRNAME}\\s*\\}`, "g"),
  new RegExp(`\\b${ERRNAME}\\.toString\\(\\)`, "g"),
];

function offenders(): string[] {
  const out: string[] = [];
  for (const [path, source] of Object.entries(srcModules)) {
    if (path === OWNER || path === OWNER_ALT) continue;
    const lines = source.split("\n");
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      for (const pattern of PATTERNS) {
        pattern.lastIndex = 0;
        let m: RegExpExecArray | null;
        while ((m = pattern.exec(line)) !== null) {
          out.push(`${path}:${i + 1}: ${m[0]}`);
        }
      }
    }
  }
  return out.sort();
}

describe("caught errors have one string-conversion owner", () => {
  it("loads the expected source set", () => {
    const keys = Object.keys(srcModules);
    expect(keys.includes(OWNER) || keys.includes(OWNER_ALT)).toBe(true);
    expect(keys.length).toBeGreaterThan(10);
  });

  it("does not stringify caught errors ad hoc", () => {
    expect(
      offenders(),
      'Turn caught errors into text with getErrorMessage(err) from src/lib/error-message.ts, not String(err) or `${err}`: Tauri rejects invoke with an AppErrorDto object, so String(err) shows "[object Object]".',
    ).toEqual([]);
  });
});
