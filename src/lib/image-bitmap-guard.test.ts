import { describe, expect, it } from "vitest";

const srcModules = import.meta.glob<string>(
  ["../**/*.{ts,tsx}", "!../**/*.test.ts", "!../**/*.test.tsx"],
  { query: "?raw", import: "default", eager: true },
);

const CREATE_BITMAP_RE = /createImageBitmap\s*\(/;

/** Drop block and line comments so commented-out calls do not count. */
export function stripComments(source: string): string {
  return source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/.*$/gm, "");
}

function findMatchingBrace(source: string, openIndex: number): number {
  let depth = 0;
  for (let i = openIndex; i < source.length; i++) {
    const ch = source[i];
    if (ch === "{") depth++;
    else if (ch === "}") {
      depth--;
      if (depth === 0) return i;
    }
  }
  return -1;
}

function findMatchingParenBackwards(source: string, closeIndex: number): number {
  let depth = 0;
  for (let i = closeIndex; i >= 0; i--) {
    const ch = source[i];
    if (ch === ")") depth++;
    else if (ch === "(") {
      depth--;
      if (depth === 0) return i;
    }
  }
  return -1;
}

function isFunctionOpenBrace(source: string, braceIndex: number): boolean {
  const before = source.slice(0, braceIndex).trimEnd();
  if (before.endsWith("=>")) return true;

  // `) {` or `) : RetType {` (method/function), but not control flow.
  const parenIdx = before.lastIndexOf(")");
  if (parenIdx === -1) return false;
  const afterParen = before.slice(parenIdx + 1).trim();
  const isReturnType =
    afterParen === "" || afterParen.startsWith(":") || /^[\w<>\[\]|&\s.,?:]+$/.test(afterParen);
  if (!isReturnType) return false;

  const openParen = findMatchingParenBackwards(before, parenIdx);
  if (openParen === -1) return false;
  const beforeParen = before.slice(0, openParen).trimEnd();
  const kw = beforeParen.match(/(\w+)\s*$/)?.[1];
  if (kw && ["if", "for", "while", "switch", "catch"].includes(kw)) return false;
  return true;
}

function findEnclosingFunctionBody(
  source: string,
  callIndex: number,
): { start: number; end: number } | null {
  let depth = 0;
  for (let i = callIndex - 1; i >= 0; i--) {
    const ch = source[i];
    if (ch === "}") depth++;
    else if (ch === "{") {
      if (depth === 0) {
        if (isFunctionOpenBrace(source, i)) {
          const end = findMatchingBrace(source, i);
          if (end === -1 || end < callIndex) return null;
          return { start: i, end };
        }
        // Plain block/object literal: call is inside it; keep scanning outside.
        continue;
      }
      depth--;
    }
  }
  return null;
}

export function findUnguardedBitmapCalls(source: string): string[] {
  const stripped = stripComments(source);
  const reasons: string[] = [];
  for (const match of stripped.matchAll(new RegExp(CREATE_BITMAP_RE.source, "g"))) {
    const callIndex = match.index ?? -1;
    if (callIndex < 0) continue;
    const fn = findEnclosingFunctionBody(stripped, callIndex);
    if (!fn) {
      reasons.push(`createImageBitmap at ${callIndex} has no enclosing function body`);
      continue;
    }
    const body = stripped.slice(fn.start, fn.end + 1);
    const callOffset = callIndex - fn.start;
    const beforeCall = body.slice(0, callOffset);
    const afterCall = body.slice(callOffset);

    const busyCheck = /if\s*\([^)]*[bB]usy[^)]*\)\s*return/.test(beforeCall);
    if (!busyCheck) reasons.push(`call at ${callIndex} missing busy guard return`);

    const hiddenCheck = /if\s*\(\s*document\.hidden\s*\)/.test(beforeCall);
    if (!hiddenCheck) reasons.push(`call at ${callIndex} missing document.hidden early return`);

    const setBusy = beforeCall.match(/\b(\w*[bB]usy\w*)\s*=\s*true\b/);
    if (!setBusy) {
      reasons.push(`call at ${callIndex} missing busy=true before call`);
      continue;
    }
    const busyName = setBusy[1];

    const finallyRe = new RegExp(
      `\\.finally\\s*\\([\\s\\S]*?\\b${busyName}\\s*=\\s*false\\b[\\s\\S]*?\\)`,
    );
    if (!finallyRe.test(afterCall)) {
      reasons.push(`call at ${callIndex} missing finally that sets ${busyName}=false`);
    }

    const thenHasClose = /\.then\s*\([\s\S]*?\.close\s*\([\s\S]*?\)/.test(afterCall);
    if (!thenHasClose) {
      reasons.push(`call at ${callIndex} missing then callback that calls close()`);
    }
  }
  return reasons;
}

const callers = Object.entries(srcModules)
  .filter(([, source]) => CREATE_BITMAP_RE.test(stripComments(source)))
  .map(([path]) => path)
  .sort();

describe("image bitmap decoding is single-flight and closes stale bitmaps", () => {
  it("detects the expected createImageBitmap callers", () => {
    expect(callers).toEqual(
      expect.arrayContaining([
        "../components/camera/camera-feed.tsx",
        "../components/config/video-test-preview.tsx",
      ]),
    );
  });

  for (const path of callers) {
    it(`${path} guards every createImageBitmap call site`, () => {
      expect(findUnguardedBitmapCalls(srcModules[path])).toEqual([]);
    });
  }

  it("flags an unguarded call but accepts a guarded one (and ignores block comments)", () => {
    const guarded = `
      const onmessage = () => {
        if (jpegDecodeBusy) return;
        if (document.hidden) { pending = blob; return; }
        jpegDecodeBusy = true;
        createImageBitmap(blob)
          .then((bm) => { bm.close(); })
          .catch(() => {})
          .finally(() => { jpegDecodeBusy = false; });
      };
    `;
    const unguarded = `
      function bad() {
        createImageBitmap(blob).then((bm) => console.log(bm));
      }
    `;
    const commented = `
      function nope() {
        /* createImageBitmap(blob) */
      }
    `;
    expect(findUnguardedBitmapCalls(guarded)).toEqual([]);
    const withoutHidden = guarded.replace(
      "if (document.hidden) { pending = blob; return; }",
      "",
    );
    expect(
      findUnguardedBitmapCalls(withoutHidden).some((r) =>
        r.includes("document.hidden"),
      ),
    ).toBe(true);
    expect(findUnguardedBitmapCalls(unguarded).length).toBeGreaterThan(0);
    expect(findUnguardedBitmapCalls(commented)).toEqual([]);
    expect(findUnguardedBitmapCalls(`${guarded}\n${unguarded}`).length).toBeGreaterThan(0);
  });
});
