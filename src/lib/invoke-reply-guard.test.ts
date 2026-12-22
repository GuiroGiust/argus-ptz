import { describe, expect, it } from "vitest";
import { createLatestGuard } from "./latest-request";

const sources = {
  ...import.meta.glob<string>(["../hooks/**/*.{ts,tsx}"], {
    query: "?raw",
    import: "default",
    eager: true,
  }),
  ...import.meta.glob<string>(["../stores/**/*.{ts,tsx}"], {
    query: "?raw",
    import: "default",
    eager: true,
  }),
};

function stripComments(source: string): string {
  let out = "";
  let i = 0;
  let inSingle = false;
  let inDouble = false;
  let inTemplate = false;
  let inLineComment = false;
  let inBlockComment = false;
  let escaped = false;
  while (i < source.length) {
    const ch = source[i];
    const next = source[i + 1];
    if (inLineComment) {
      if (ch === "\n") {
        inLineComment = false;
        out += ch;
      } else {
        out += " ";
      }
      i += 1;
      continue;
    }
    if (inBlockComment) {
      if (ch === "*" && next === "/") {
        inBlockComment = false;
        out += "  ";
        i += 2;
      } else {
        out += ch === "\n" ? "\n" : " ";
        i += 1;
      }
      continue;
    }
    if (inSingle) {
      out += ch;
      if (escaped) {
        escaped = false;
      } else if (ch === "\\") {
        escaped = true;
      } else if (ch === "'") {
        inSingle = false;
      }
      i += 1;
      continue;
    }
    if (inDouble) {
      out += ch;
      if (escaped) {
        escaped = false;
      } else if (ch === "\\") {
        escaped = true;
      } else if (ch === '"') {
        inDouble = false;
      }
      i += 1;
      continue;
    }
    if (inTemplate) {
      out += ch;
      if (escaped) {
        escaped = false;
      } else if (ch === "\\") {
        escaped = true;
      } else if (ch === "`") {
        inTemplate = false;
      }
      i += 1;
      continue;
    }
    if (ch === "/" && next === "/") {
      inLineComment = true;
      out += "  ";
      i += 2;
      continue;
    }
    if (ch === "/" && next === "*") {
      inBlockComment = true;
      out += "  ";
      i += 2;
      continue;
    }
    if (ch === "'") {
      inSingle = true;
      out += ch;
      i += 1;
      continue;
    }
    if (ch === '"') {
      inDouble = true;
      out += ch;
      i += 1;
      continue;
    }
    if (ch === "`") {
      inTemplate = true;
      out += ch;
      i += 1;
      continue;
    }
    out += ch;
    i += 1;
  }
  return out;
}

function lineNumberAt(source: string, index: number): number {
  let line = 1;
  for (let i = 0; i < index; i += 1) {
    if (source[i] === "\n") line += 1;
  }
  return line;
}

function skipString(source: string, index: number): number {
  const quote = source[index];
  if (quote !== "'" && quote !== '"' && quote !== "`") return index;
  let i = index + 1;
  let escaped = false;
  while (i < source.length) {
    const ch = source[i];
    if (escaped) {
      escaped = false;
      i += 1;
      continue;
    }
    if (ch === "\\") {
      escaped = true;
      i += 1;
      continue;
    }
    if (ch === quote) {
      return i + 1;
    }
    i += 1;
  }
  return source.length;
}

function scanBalanced(
  source: string,
  openIndex: number,
  openChar: string,
  closeChar: string,
): number {
  let depth = 0;
  let i = openIndex;
  while (i < source.length) {
    const ch = source[i];
    if (ch === "'" || ch === '"' || ch === "`") {
      i = skipString(source, i);
      continue;
    }
    if (ch === openChar) depth += 1;
    if (ch === closeChar) {
      depth -= 1;
      if (depth === 0) return i;
    }
    i += 1;
  }
  return -1;
}

function skipTypeArgs(source: string, index: number): number {
  if (source[index] !== "<") return index;
  const end = scanBalanced(source, index, "<", ">");
  return end === -1 ? index : end + 1;
}

function isWordChar(ch: string | undefined): boolean {
  return ch !== undefined && /[A-Za-z0-9_$]/.test(ch);
}

function setterNameCalled(text: string): boolean {
  const callRe = /(^|[^\w$])(set[A-Z]\w*|upsert\w*|apply[A-Z]\w*|update[A-Z]\w*|remove[A-Z]\w*)\s*\(/;
  if (callRe.test(text)) return true;
  return /\.(set[A-Z]\w*|upsert\w*|apply[A-Z]\w*|update[A-Z]\w*|remove[A-Z]\w*)\s*\(/.test(text);
}

function isSetterReference(text: string): boolean {
  const trimmed = text.trim();
  if (trimmed.length === 0) return false;
  if (trimmed.includes("=>") || trimmed.includes("function")) return false;
  if (trimmed.includes("(") || trimmed.includes("{")) return false;
  return /(?:^|\.)(set[A-Z]\w*|upsert\w*|apply[A-Z]\w*|update[A-Z]\w*|remove[A-Z]\w*)$/.test(
    trimmed,
  );
}

function callbackAppliesSetter(callback: string): boolean {
  if (isSetterReference(callback)) return true;
  return setterNameCalled(callback);
}

export function findUnguardedInvokeReplies(source: string): number[] {
  const stripped = stripComments(source);
  const lines: number[] = [];
  let i = 0;
  while (i < stripped.length) {
    if (stripped.startsWith("invoke", i) && !isWordChar(stripped[i - 1]) && !isWordChar(stripped[i + 6])) {
      let j = i + 6;
      while (j < stripped.length && /\s/.test(stripped[j])) j += 1;
      j = skipTypeArgs(stripped, j);
      while (j < stripped.length && /\s/.test(stripped[j])) j += 1;
      if (stripped[j] !== "(") {
        i += 1;
        continue;
      }
      const invokeClose = scanBalanced(stripped, j, "(", ")");
      if (invokeClose === -1) {
        i += 1;
        continue;
      }
      let k = invokeClose + 1;
      while (k < stripped.length && /\s/.test(stripped[k])) k += 1;
      if (stripped[k] === "." && stripped.startsWith("catch", k + 1)) {
        let c = k + 6;
        while (c < stripped.length && /\s/.test(stripped[c])) c += 1;
        const catchClose = stripped[c] === "(" ? scanBalanced(stripped, c, "(", ")") : -1;
        if (catchClose === -1) {
          i = invokeClose + 1;
          continue;
        }
        k = catchClose + 1;
        while (k < stripped.length && /\s/.test(stripped[k])) k += 1;
      }
      if (stripped[k] !== "." || !stripped.startsWith("then", k + 1)) {
        i = invokeClose + 1;
        continue;
      }
      let p = k + 5;
      while (p < stripped.length && /\s/.test(stripped[p])) p += 1;
      if (stripped[p] !== "(") {
        i = invokeClose + 1;
        continue;
      }
      const thenClose = scanBalanced(stripped, p, "(", ")");
      if (thenClose === -1) {
        i += 1;
        continue;
      }
      const firstArg = stripped.slice(p + 1, thenClose);
      if (callbackAppliesSetter(firstArg) && !firstArg.includes("isCurrent(")) {
        lines.push(lineNumberAt(source, i));
      }
      i = thenClose + 1;
      continue;
    }
    i += 1;
  }
  return lines;
}

const BASELINE: Record<string, number> = {};

function counts(): Record<string, number> {
  const found: Record<string, number> = {};
  for (const [path, source] of Object.entries(sources)) {
    if (path.endsWith(".test.ts") || path.endsWith(".test.tsx")) continue;
    const n = findUnguardedInvokeReplies(source).length;
    if (n > 0) found[path] = n;
  }
  return found;
}

describe("invoke replies in hooks/stores are guarded against stale responses", () => {
  const found = counts();

  it("adds none beyond the baseline", () => {
    const grew = Object.entries(found)
      .filter(([path, n]) => n > (BASELINE[path] ?? 0))
      .map(([path, n]) => `${path}: ${n} > ${BASELINE[path] ?? 0}`);
    expect(
      grew,
      "Unguarded invoke(...).then(<setter>) reply. Guard the invoke reply with createLatestGuard() from src/lib/latest-request.ts (begin() before invoke, check isCurrent(token) in .then).",
    ).toEqual([]);
  });

  it("lowers the baseline when unguarded replies are removed", () => {
    const shrank = Object.entries(BASELINE)
      .filter(([path, n]) => (found[path] ?? 0) < n)
      .map(([path, n]) => `${path}: ${found[path] ?? 0} < ${n}`);
    expect(
      shrank,
      "Unguarded invoke replies were removed. Lower these numbers in BASELINE (or delete the entry) in src/lib/invoke-reply-guard.test.ts.",
    ).toEqual([]);
  });
});

describe("createLatestGuard", () => {
  it("returns increasing tokens and marks only the latest current", () => {
    const guard = createLatestGuard();
    const a = guard.begin();
    const b = guard.begin();
    expect(b).toBeGreaterThan(a);
    expect(guard.isCurrent(a)).toBe(false);
    expect(guard.isCurrent(b)).toBe(true);
  });

  it("invalidate makes the outstanding token not current", () => {
    const guard = createLatestGuard();
    const token = guard.begin();
    expect(guard.isCurrent(token)).toBe(true);
    guard.invalidate();
    expect(guard.isCurrent(token)).toBe(false);
  });

  it("a token from before begin is not current", () => {
    const guard = createLatestGuard();
    const before = 0;
    guard.begin();
    expect(guard.isCurrent(before)).toBe(false);
  });

  it("keeps instances independent", () => {
    const a = createLatestGuard();
    const b = createLatestGuard();
    const tokenA = a.begin();
    const tokenB = b.begin();
    a.invalidate();
    a.begin();
    expect(a.isCurrent(tokenA)).toBe(false);
    expect(b.isCurrent(tokenB)).toBe(true);
  });
});

describe("findUnguardedInvokeReplies", () => {
  it("flags an unguarded invoke().then callback that sets state", () => {
    const source = `invoke("x").then((v) => { setThing(v); })`;
    expect(findUnguardedInvokeReplies(source)).toEqual([1]);
  });

  it("flags a multiline typed invoke with setter in then", () => {
    const source = `invoke<T[]>("x")\n  .then((list) => {\n    setList(list);\n  })`;
    expect(findUnguardedInvokeReplies(source)).toEqual([1]);
  });

  it("flags a directly passed setter", () => {
    const source = `invoke("x").then(setThing)`;
    expect(findUnguardedInvokeReplies(source)).toEqual([1]);
  });

  it("does not flag a guarded callback", () => {
    const source = `.then((list) => { if (guard.isCurrent(token)) { setList(list); } })`;
    const wrapped = `invoke("x")${source}`;
    expect(findUnguardedInvokeReplies(wrapped)).toEqual([]);
  });

  it("ignores commented-out unguarded code", () => {
    const source = [
      `// invoke("x").then(setThing)`,
      `/* invoke("y").then((v) => { setOther(v); }) */`,
      `invoke("z").then((v) => { if (guard.isCurrent(t)) setOk(v); })`,
    ].join("\n");
    expect(findUnguardedInvokeReplies(source)).toEqual([]);
  });

  it("does not flag a then callback with no setter", () => {
    const source = `invoke("x").then((v) => console.log(v))`;
    expect(findUnguardedInvokeReplies(source)).toEqual([]);
  });

  it("counts two occurrences", () => {
    const source = [
      `invoke("a").then(setA)`,
      `invoke("b").then((v) => { setB(v); })`,
    ].join("\n");
    expect(findUnguardedInvokeReplies(source)).toEqual([1, 2]);
  });
});

export interface AsyncStoreSite {
  name: string;
  line: number;
}

interface AsyncBody {
  start: number;
  end: number;
  asyncIndex: number;
}

function asyncBodies(s: string): AsyncBody[] {
  const bodies: AsyncBody[] = [];
  const re = /\basync\b/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(s)) !== null) {
    const asyncIndex = m.index;
    if (isWordChar(s[asyncIndex - 1])) continue;
    let i = asyncIndex + 5;
    let paren = 0;
    let open = -1;
    while (i < s.length) {
      const ch = s[i];
      if (ch === "'" || ch === '"' || ch === "`") {
        i = skipString(s, i);
        continue;
      }
      if (ch === "(") paren += 1;
      if (ch === ")") paren -= 1;
      if (paren <= 0 && ch === ";") break;
      if (paren <= 0 && ch === "{") {
        open = i;
        break;
      }
      i += 1;
    }
    if (open === -1) continue;
    const end = scanBalanced(s, open, "{", "}");
    if (end === -1) continue;
    bodies.push({ start: open, end, asyncIndex });
  }
  return bodies;
}

function awaitInvokeIndexes(s: string, from: number, to: number): number[] {
  const out: number[] = [];
  const re = /\bawait\s+invoke\b/g;
  re.lastIndex = from;
  let m: RegExpExecArray | null;
  while ((m = re.exec(s)) !== null && m.index < to) {
    let j = m.index + m[0].length;
    while (j < to && /\s/.test(s[j])) j += 1;
    j = skipTypeArgs(s, j);
    while (j < to && /\s/.test(s[j])) j += 1;
    if (s[j] === "(") out.push(m.index);
  }
  return out;
}

function asyncFunctionName(s: string, body: AsyncBody): string {
  const before = s.slice(Math.max(0, body.asyncIndex - 80), body.start);
  const method = /([A-Za-z_$][\w$]*)\s*:\s*async\b[^{]*$/.exec(before);
  if (method) return method[1];
  const decl = /\basync\s+function\s*\*?\s*([A-Za-z_$][\w$]*)/.exec(before);
  if (decl) return decl[1];
  return "(anonymous)";
}

/** Async functions/methods that `await invoke(...)` (also `await invoke<T>(...)`) and call `set(`, with no `isCurrent(` in the same function. Comments are ignored. */
export function findUnguardedAsyncStoreInvokes(source: string): AsyncStoreSite[] {
  const s = stripComments(source);
  const bodies = asyncBodies(s);
  const sites: AsyncStoreSite[] = [];
  const seen = new Set<number>();
  for (const at of awaitInvokeIndexes(s, 0, s.length)) {
    let inner: AsyncBody | undefined;
    for (const b of bodies) {
      if (b.start < at && at < b.end && (!inner || b.start > inner.start)) inner = b;
    }
    if (!inner || seen.has(inner.start)) continue;
    seen.add(inner.start);
    const body = s.slice(inner.start, inner.end + 1);
    if (!/(^|[^\w$.])set\s*\(/.test(body)) continue;
    if (/\bisCurrent\s*\(/.test(body)) continue;
    sites.push({ name: asyncFunctionName(s, inner), line: lineNumberAt(source, inner.asyncIndex) });
  }
  return sites;
}

const storeSources = import.meta.glob<string>(["../stores/**/*.ts"], {
  query: "?raw",
  import: "default",
  eager: true,
});

// Shrink-only: lower or delete an entry when its site gets guarded or removed.
const STORE_ASYNC_BASELINE: Record<string, { count: number; reason: string }> = {
  "../stores/controller-store.ts#setActiveProfile": {
    count: 1,
    reason: "command reply; writes the caller's own args, applies no loaded list",
  },
  "../stores/discovery-store.ts#startScan": {
    count: 1,
    reason: "guarded by its own scanEpoch check instead of isCurrent",
  },
  "../stores/discovery-store.ts#stopScan": {
    count: 1,
    reason: "only clears scanning after stop; applies no reply data",
  },
  "../stores/hotkey-store.ts#setBinding": {
    count: 1,
    reason: "mutation reply; calls loadGuard.invalidate() so stale loads are dropped",
  },
  "../stores/hotkey-store.ts#clearBinding": {
    count: 1,
    reason: "mutation reply; calls loadGuard.invalidate() so stale loads are dropped",
  },
  "../stores/hotkey-store.ts#resetDefaults": {
    count: 1,
    reason: "mutation reply; calls loadGuard.invalidate() so stale loads are dropped",
  },
};

function storeAsyncCounts(): Record<string, AsyncStoreSite[]> {
  const found: Record<string, AsyncStoreSite[]> = {};
  for (const [path, source] of Object.entries(storeSources)) {
    if (path.endsWith(".test.ts")) continue;
    for (const site of findUnguardedAsyncStoreInvokes(source)) {
      const key = `${path}#${site.name}`;
      (found[key] ??= []).push(site);
    }
  }
  return found;
}

describe("async store methods that await invoke and set state are guarded against stale replies", () => {
  const found = storeAsyncCounts();

  it("adds no unguarded async store invoke beyond the baseline", () => {
    const grew = Object.entries(found)
      .filter(([key, sites]) => sites.length > (STORE_ASYNC_BASELINE[key]?.count ?? 0))
      .map(
        ([key, sites]) =>
          `${key} (line ${sites.map((x) => x.line).join(", ")}): ${sites.length} > ${STORE_ASYNC_BASELINE[key]?.count ?? 0}`,
      );
    expect(
      grew,
      "Unguarded async store method awaits invoke(...) then set(...). Guard it with createLatestGuard() from src/lib/latest-request.ts (begin() before await, check isCurrent(token) after).",
    ).toEqual([]);
  });

  it("lowers the baseline when unguarded async store invokes are removed", () => {
    const shrank = Object.entries(STORE_ASYNC_BASELINE)
      .filter(([key, entry]) => (found[key]?.length ?? 0) < entry.count)
      .map(([key, entry]) => `${key}: ${found[key]?.length ?? 0} < ${entry.count}`);
    expect(
      shrank,
      "Unguarded async store invokes were removed. Lower or delete these entries in STORE_ASYNC_BASELINE in src/lib/invoke-reply-guard.test.ts.",
    ).toEqual([]);
  });
});

describe("findUnguardedAsyncStoreInvokes", () => {
  it("catches an unguarded await invoke(...) followed by set(", () => {
    const source = [
      "const store = {",
      "  load: async () => {",
      '    const v = await invoke("x");',
      "    set((state) => {",
      "      state.v = v;",
      "    });",
      "  },",
      "};",
    ].join("\n");
    expect(findUnguardedAsyncStoreInvokes(source)).toEqual([{ name: "load", line: 2 }]);
  });

  it("catches a generic await invoke<T>(...) followed by set(", () => {
    const source = [
      "async function refresh() {",
      '  const list = await invoke<string[]>("list");',
      "  set({ list });",
      "}",
    ].join("\n");
    expect(findUnguardedAsyncStoreInvokes(source)).toEqual([{ name: "refresh", line: 1 }]);
  });

  it("allows a method guarded with isCurrent(", () => {
    const source = [
      "  load: async () => {",
      "    const token = guard.begin();",
      '    const v = await invoke("x");',
      "    if (!guard.isCurrent(token)) return;",
      "    set({ v });",
      "  },",
    ].join("\n");
    expect(findUnguardedAsyncStoreInvokes(source)).toEqual([]);
  });

  it("ignores commented-out await invoke(", () => {
    const source = [
      "  load: async () => {",
      '    // const v = await invoke("x");',
      '    /* const w = await invoke<T>("y"); */',
      "    set({ done: true });",
      "  },",
    ].join("\n");
    expect(findUnguardedAsyncStoreInvokes(source)).toEqual([]);
  });

  it("does not flag await invoke without set(, or set( without await invoke", () => {
    const source = [
      '  ping: async () => { await invoke("ping"); },',
      "  reset: async () => { set({ v: 0 }); },",
      '  sync: () => { invoke("x"); set({ v: 1 }); },',
    ].join("\n");
    expect(findUnguardedAsyncStoreInvokes(source)).toEqual([]);
  });

  it("does not treat member calls or setTimeout as set(", () => {
    const source = [
      "  load: async () => {",
      '    const v = await invoke("x");',
      "    cache.set(v);",
      "    setTimeout(() => {}, 0);",
      "  },",
    ].join("\n");
    expect(findUnguardedAsyncStoreInvokes(source)).toEqual([]);
  });

  it("reports only the unguarded sibling next to a guarded method", () => {
    const source = [
      "  load: async () => {",
      "    const token = guard.begin();",
      '    const v = await invoke<T>("x");',
      "    if (!guard.isCurrent(token)) return;",
      "    set({ v });",
      "  },",
      "  save: async () => {",
      '    const v = await invoke("y");',
      "    set({ v });",
      "  },",
    ].join("\n");
    expect(findUnguardedAsyncStoreInvokes(source)).toEqual([{ name: "save", line: 7 }]);
  });
});
