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

// ---- src/components scan -------------------------------------------------

export interface ComponentReplySite {
  name: string;
  line: number;
}

interface Span {
  start: number;
  end: number;
  name: string;
}

const DECL_RE =
  /\b(?:async\s+)?function\s*\*?\s*([A-Za-z_$][\w$]*)\s*\(|\b(?:const|let)\s+([A-Za-z_$][\w$]*)\s*=|\b([A-Za-z_$][\w$]*)\s*:\s*(?:async\b|\()/g;

function isQuote(ch: string): boolean {
  return ch === "'" || ch === '"' || ch.charCodeAt(0) === 96;
}

/** Named function/arrow/method bodies: block bodies, plus expression-bodied arrows up to ";". */
function namedFunctionSpans(s: string): Span[] {
  const spans: Span[] = [];
  for (const m of s.matchAll(DECL_RE)) {
    let i = m.index + m[0].length;
    let paren = m[0].endsWith("(") ? 1 : 0;
    let arrow = false;
    let body = -1;
    for (; i < s.length; i += 1) {
      const ch = s[i];
      if (isQuote(ch)) {
        i = skipString(s, i) - 1;
      } else if (ch === "(") {
        paren += 1;
      } else if (ch === ")" && (paren -= 1) < 0) {
        break;
      } else if (paren <= 0 && ch === ";") {
        break;
      } else if (ch === "=" && s[i + 1] === ">") {
        arrow = true;
        body = i + 2;
      } else if (ch === "{" && (paren <= 0 || arrow)) {
        const end = scanBalanced(s, i, "{", "}");
        if (end !== -1) spans.push({ start: i, end, name: m[1] ?? m[2] ?? m[3] });
        break;
      }
    }
    if (!arrow || (i < s.length && s[i] === "{")) continue;
    if (body === -1 || i <= body) continue;
    // Expression body ends where the scan stopped (";" or enclosing close bracket).
    let j = body;
    let depth = 0;
    for (; j < s.length; j += 1) {
      const ch = s[j];
      if (isQuote(ch)) j = skipString(s, j) - 1;
      else if ("([{".includes(ch)) depth += 1;
      else if (")]}".includes(ch) && (depth === 0 || (depth -= 1) < 0)) break;
      else if (ch === ";" && depth === 0) break;
    }
    spans.push({ start: body, end: j, name: m[1] ?? m[2] ?? m[3] });
  }
  return spans;
}

function innermost<T extends { start: number; end: number }>(spans: T[], at: number): T | undefined {
  let best: T | undefined;
  for (const sp of spans) {
    if (sp.start < at && at < sp.end && (!best || sp.start > best.start)) best = sp;
  }
  return best;
}

const STATE_SETTER = "(?:set[A-Z]\\w*|upsert\\w*|apply[A-Z]\\w*|update[A-Z]\\w*|remove[A-Z]\\w*|patch[A-Z]\\w*)";
const SETTER_CALL = new RegExp("(^|[^\\w$.])" + STATE_SETTER + "\\s*\\(");
const MEMBER_SETTER_CALL = new RegExp("\\." + STATE_SETTER + "\\s*\\(");
const SETTER_REF = new RegExp("(^|\\.)" + STATE_SETTER + "$");
const GUARD = /\bisCurrent\s*\(|\bcancelled\b|\bmountedRef\b|(?:\b\w*(?:Gen|Seq|Epoch)\w*(?:\.current|\[[^\]]*\])?\s*(?:===|!==|==|!=)|(?:===|!==|==|!=)\s*\b\w*(?:Gen|Seq|Epoch)\w*(?:\.current|\[[^\]]*\])?)/;

function localBodies(s: string, spans: Span[]): Map<string, string> {
  const map = new Map<string, string>();
  for (const sp of spans) {
    const name = sp.name;
    map.set(name, (map.get(name) ?? "") + s.slice(sp.start, sp.end + 1));
  }
  return map;
}

function calledNames(text: string): string[] {
  return [...text.matchAll(/(?:^|[^\w$])([A-Za-z_$][\w$]*)\s*\(/g)].map((m) => m[1]);
}

function writesState(text: string, locals: Map<string, string>): boolean {
  if (isSetterReference(text) && SETTER_REF.test(text.trim())) return true;
  if (SETTER_CALL.test(text) || MEMBER_SETTER_CALL.test(text)) return true;
  return calledNames(text).some((n) => {
    const body = locals.get(n);
    return body !== undefined && (SETTER_CALL.test(body) || MEMBER_SETTER_CALL.test(body));
  });
}

function hasGuard(text: string, locals: Map<string, string>): boolean {
  if (GUARD.test(text)) return true;
  return calledNames(text).some((n) => {
    const body = locals.get(n);
    return body !== undefined && GUARD.test(body);
  });
}

function queryCallRe(names: ReadonlySet<string>): RegExp {
  const alt = [...names]
    .sort((a, b) => b.length - a.length)
    .map((n) => n.replace(/[$]/g, "\\$"))
    .join("|");
  return new RegExp("(^|[^\\w$])(?:[A-Za-z_$][\\w$]*\\.)*(?:" + alt + ")\\s*", "g");
}

function callParenAfterName(s: string, nameEnd: number): number {
  let j = nameEnd;
  while (j < s.length && /\s/.test(s[j])) j += 1;
  j = skipTypeArgs(s, j);
  while (j < s.length && /\s/.test(s[j])) j += 1;
  return s[j] === "(" ? j : -1;
}

function componentQueryNames(s: string, helpers: ReadonlySet<string>, spans: Span[]): Set<string> {
  const names = new Set<string>(helpers);
  names.add("invoke");
  const base = queryCallRe(names);
  for (const sp of spans) {
    const decl = s.lastIndexOf(sp.name, sp.start);
    const head = s.slice(Math.max(0, decl - 16), sp.start);
    if (!/\basync\b/.test(head)) continue;
    const body = s.slice(sp.start, sp.end + 1);
    base.lastIndex = 0;
    if (base.test(body)) names.add(sp.name);
  }
  return names;
}

function precededByAwait(s: string, at: number): boolean {
  let i = at - 1;
  while (i >= 0 && /\s/.test(s[i])) i -= 1;
  return i >= 4 && s.slice(i - 4, i + 1) === "await" && !isWordChar(s[i - 5]);
}

function isDeclaration(s: string, at: number): boolean {
  const before = s.slice(Math.max(0, at - 30), at);
  return /\bfunction\s*\*?\s*$/.test(before);
}

/** Blanks every catch (...) {...} and finally {...} clause, keeping line breaks. */
function blankCatchFinally(text: string): string {
  const chars = text.split("");
  const re = /\b(catch|finally)\b/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    if (isWordChar(text[m.index - 1])) continue;
    let i = m.index + m[0].length;
    while (i < text.length && /\s/.test(text[i])) i += 1;
    if (text[i] === "(") {
      const close = scanBalanced(text, i, "(", ")");
      if (close === -1) continue;
      i = close + 1;
      while (i < text.length && /\s/.test(text[i])) i += 1;
    }
    if (text[i] !== "{") continue;
    const end = scanBalanced(text, i, "{", "}");
    if (end === -1) continue;
    for (let k = m.index; k <= end; k += 1) {
      if (chars[k] !== "\n") chars[k] = " ";
    }
  }
  return chars.join("");
}

/** From the given index, index of the next await before end, or end. */
function nextAwaitIndex(s: string, start: number, end: number): number {
  const re = /\bawait\b/g;
  re.lastIndex = start;
  const m = re.exec(s);
  return m && m.index < end ? m.index : end;
}

/** Async Tauri query replies (.then or await) in a component that reach React state with no isCurrent(/cancelled/mountedRef/generation guard. */
export function findUnguardedComponentReplies(
  source: string,
  helperNames: ReadonlySet<string>,
): ComponentReplySite[] {
  const s = stripComments(source);
  const spans = namedFunctionSpans(s);
  const locals = localBodies(s, spans);
  const names = componentQueryNames(s, helperNames, spans);
  const re = queryCallRe(names);
  const asyncs = asyncBodies(s);
  const sites: ComponentReplySite[] = [];

  const nameAt = (at: number): string => {
    const sp = innermost(spans, at);
    return sp ? sp.name : "(anonymous)";
  };

  let m: RegExpExecArray | null;
  while ((m = re.exec(s)) !== null) {
    const start = m.index + m[1].length;
    const nameEnd = m.index + m[0].length;
    if (isWordChar(s[nameEnd])) continue;
    const open = callParenAfterName(s, nameEnd);
    if (open === -1 || isDeclaration(s, start)) continue;
    const close = scanBalanced(s, open, "(", ")");
    if (close === -1) continue;

    if (precededByAwait(s, start)) {
      const body = innermost(asyncs, start);
      if (!body) continue;
      const after = blankCatchFinally(s.slice(close + 1, nextAwaitIndex(s, close + 1, body.end)));
      if (writesState(after, locals) && !hasGuard(after, locals)) {
        sites.push({ name: nameAt(start), line: lineNumberAt(source, start) });
      }
      continue;
    }

    let k = close + 1;
    while (k < s.length && /\s/.test(s[k])) k += 1;
    if (s[k] === "." && s.startsWith("catch", k + 1)) {
      let c = k + 6;
      while (c < s.length && /\s/.test(s[c])) c += 1;
      const catchClose = s[c] === "(" ? scanBalanced(s, c, "(", ")") : -1;
      if (catchClose === -1) continue;
      k = catchClose + 1;
      while (k < s.length && /\s/.test(s[k])) k += 1;
    }
    if (s[k] !== "." || !s.startsWith("then", k + 1)) continue;
    let p = k + 5;
    while (p < s.length && /\s/.test(s[p])) p += 1;
    if (s[p] !== "(") continue;
    const thenClose = scanBalanced(s, p, "(", ")");
    if (thenClose === -1) continue;
    const arg = s.slice(p + 1, thenClose);
    if (writesState(arg, locals) && !hasGuard(arg, locals)) {
      sites.push({ name: nameAt(start), line: lineNumberAt(source, start) });
    }
  }
  return sites.sort((a, b) => a.line - b.line);
}

const componentSources = import.meta.glob<string>(["../components/**/*.{ts,tsx}"], {
  query: "?raw",
  import: "default",
  eager: true,
});

const tauriApiSources = import.meta.glob<string>(["../hooks/use-tauri.ts"], {
  query: "?raw",
  import: "default",
  eager: true,
});

const TAURI_HELPERS: ReadonlySet<string> = new Set(
  Object.values(tauriApiSources).flatMap((src) =>
    [...stripComments(src).matchAll(/\basync function\s+([A-Za-z_$][\w$]*)\s*\(/g)].map((m) => m[1]),
  ),
);

// Shrink-only: lower or delete an entry when its site gets guarded or removed.
const COMPONENT_REPLY_BASELINE: Record<string, { count: number; reason: string }> = {
  "../components/config/camera-config-dialog.tsx#handleSave": {
    count: 1,
    reason: "add_camera reply selects the created camera; only savingRef blocks overlap, no stale-reply check",
  },
  "../components/config/camera-config-dialog.tsx#handleDelete": {
    count: 1,
    reason: "remove_camera completion resets the form via setControlFormGen/selection setters, no stale-reply check",
  },
  "../components/config/control-connection-form.tsx#refreshSerialPorts": {
    count: 1,
    reason: "list_serial_ports reply written to state with no guard",
  },
  "../components/controller/controller-remap-dialog.tsx#handleByteProfileSaved": {
    count: 1,
    reason: "vendor profile reply written to state after byte mapper save, no guard",
  },
  "../components/controller/controller-remap-dialog.tsx#handleRerunWizard": {
    count: 1,
    reason: "vendor profile reply written to existingVendorProfile, no guard",
  },
  "../components/controller/controller-remap-dialog.tsx#ControllerRemapDialog": {
    count: 1,
    reason: "wizard onComplete writes the vendor profile reply to state, no guard",
  },
  "../components/monitoring/latency-dashboard.tsx#toggle": {
    count: 1,
    reason: "toggle reply sets enabled; it invalidates the mount-query guard but is not itself checked",
  },
  "../components/obs/obs-settings-panel.tsx#save": {
    count: 1,
    reason: "mutation reply; only sets the Saved status text",
  },
  "../components/obs/obs-settings-panel.tsx#test": {
    count: 1,
    reason: "test reply message written to status text, no guard",
  },
  "../components/ptz/preset-grid.tsx#handleAdd": {
    count: 1,
    reason: "clears the new-preset name after savePreset resolves, no guard",
  },
  "../components/ptz/preset-grid.tsx#handleDelete": {
    count: 1,
    reason: "drops the preset from the store after delete_preset resolves, no guard",
  },
  "../components/ptz/preset-grid.tsx#handleNewCenter": {
    count: 1,
    reason: "offset reply patched into the camera store, no guard",
  },
  "../components/ptz/preset-grid.tsx#handleClearOffset": {
    count: 1,
    reason: "resets the stored offset after clear_preset_offset resolves, no guard",
  },
};

function componentReplyCounts(): Record<string, ComponentReplySite[]> {
  const found: Record<string, ComponentReplySite[]> = {};
  for (const [path, source] of Object.entries(componentSources)) {
    if (path.endsWith(".test.ts") || path.endsWith(".test.tsx")) continue;
    for (const site of findUnguardedComponentReplies(source, TAURI_HELPERS)) {
      const key = path + "#" + site.name;
      (found[key] ??= []).push(site);
    }
  }
  return found;
}

describe("async Tauri replies in components are guarded against stale responses", () => {
  const found = componentReplyCounts();

  it("adds no unguarded component reply beyond the baseline", () => {
    const grew = Object.entries(found)
      .filter(([key, sites]) => sites.length > (COMPONENT_REPLY_BASELINE[key]?.count ?? 0))
      .map(
        ([key, sites]) =>
          key + " (line " + sites.map((x) => x.line).join(", ") + "): " + sites.length + " > " + (COMPONENT_REPLY_BASELINE[key]?.count ?? 0),
      );
    expect(
      grew,
      "Unguarded async Tauri reply in a component writes React state. Guard it with createLatestGuard() from src/lib/latest-request.ts (begin() before the call, check isCurrent(token) in the reply) or record it in COMPONENT_REPLY_BASELINE.",
    ).toEqual([]);
  });

  it("lowers the baseline when unguarded component replies are removed", () => {
    const shrank = Object.entries(COMPONENT_REPLY_BASELINE)
      .filter(([key, entry]) => (found[key]?.length ?? 0) < entry.count)
      .map(([key, entry]) => key + ": " + (found[key]?.length ?? 0) + " < " + entry.count);
    expect(
      shrank,
      "Unguarded component replies were removed. Lower or delete these entries in COMPONENT_REPLY_BASELINE in src/lib/invoke-reply-guard.test.ts.",
    ).toEqual([]);
  });
});

describe("findUnguardedComponentReplies", () => {
  const helpers: ReadonlySet<string> = new Set([
    "isPatrolRunning",
    "isLatencyMonitorRunning",
    "getObsSettings",
  ]);

  it("catches an unguarded helper reply passed straight to a setter", () => {
    const source = [
      "  useEffect(() => {",
      "    void isPatrolRunning().then(setRunning).catch(() => undefined);",
      "  }, [isPatrolRunning]);",
    ].join("\n");
    expect(findUnguardedComponentReplies(source, helpers)).toEqual([
      { name: "(anonymous)", line: 2 },
    ]);
  });

  it("catches a multiline helper .then(setEnabled)", () => {
    const source = ["    void isLatencyMonitorRunning()", "      .then(setEnabled)", '      .catch(() => undefined);'].join("\n");
    expect(findUnguardedComponentReplies(source, helpers).map((x) => x.line)).toEqual([1]);
  });

  it("catches an unguarded await invoke<T>(...) whose reply is set into state", () => {
    const source = [
      "  const refreshSerialPorts = useCallback(async () => {",
      "    setPortsLoading(true);",
      "    try {",
      '      const list = await invoke<SerialPortDto[]>("list_serial_ports");',
      "      setSerialPorts(list ?? []);",
      "    } finally {",
      "      setPortsLoading(false);",
      "    }",
      "  }, []);",
    ].join("\n");
    expect(findUnguardedComponentReplies(source, helpers)).toEqual([
      { name: "refreshSerialPorts", line: 4 },
    ]);
  });

  it("allows a .then callback guarded with isCurrent(", () => {
    const source = [
      "    void isLatencyMonitorRunning()",
      "      .then((running) => {",
      "        if (!cancelled && guard.isCurrent(token)) setEnabled(running);",
      "      })",
      '      .catch(() => undefined);',
    ].join("\n");
    expect(findUnguardedComponentReplies(source, helpers)).toEqual([]);
  });

  it("allows a .then callback guarded with cancelled", () => {
    const source = [
      "    void getObsSettings()",
      "      .then((s) => {",
      "        if (cancelled) return;",
      "        setDraft(s);",
      "      });",
    ].join("\n");
    expect(findUnguardedComponentReplies(source, helpers)).toEqual([]);
  });

  it("allows an awaited reply checked with mountedRef before setState", () => {
    const source = [
      "  const refresh = useCallback(async () => {",
      '    const m = await invoke<ProcessMemoryDto>("get_process_memory");',
      "    if (!mountedRef.current) return;",
      "    setMem(m);",
      "  }, []);",
    ].join("\n");
    expect(findUnguardedComponentReplies(source, helpers)).toEqual([]);
  });

  it("ignores commented-out unguarded replies", () => {
    const source = [
      "  // void isPatrolRunning().then(setRunning);",
      "  /* const list = await invoke<T[]>(\"list\"); setList(list); */",
      '  void isPatrolRunning().then((r) => { if (cancelled) setRunning(r); });',
    ].join("\n");
    expect(findUnguardedComponentReplies(source, helpers)).toEqual([]);
  });

  it("does not flag fire-and-forget calls or awaits that write no state", () => {
    const source = [
      '    invoke("set_camera_capture_mode", { cameraId }).catch(() => {});',
      "    const save = async () => {",
      '      await invoke("set_obs_settings", { settings });',
      "    };",
    ].join("\n");
    expect(findUnguardedComponentReplies(source, helpers)).toEqual([]);
  });
  it("flags an await whose only later Gen call is a setter (setControlFormGen)", () => {
    const source = [
      "  async function handleDelete() {",
      "    try {",
      "      await removeCamera(selectedCamera.id);",
      "      setControlFormGen((generation) => generation + 1);",
      "      setSelectedId(null);",
      "      setEditSource(emptyCameraSource());",
      "      setIsNew(true);",
      "    } finally {",
      "      setSaving(false);",
      "    }",
      "  }",
    ].join("\n");
    expect(findUnguardedComponentReplies(source, new Set(["removeCamera"]))).toEqual([
      { name: "handleDelete", line: 3 },
    ]);
  });

  it("allows an awaited reply checked by a generation comparison", () => {
    const source = [
      "  async function handleLoad(name: string) {",
      "    const gen = formGenRef.current;",
      "    const cp = await loadControllerProfile(name);",
      "    if (gen !== formGenRef.current) return;",
      "    setProfile(cp);",
      "  }",
    ].join("\n");
    expect(findUnguardedComponentReplies(source, new Set(["loadControllerProfile"]))).toEqual([]);
  });
});
