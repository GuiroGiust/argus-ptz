import { describe, expect, it } from "vitest";

const sources = import.meta.glob<string>(["../../src-tauri/src/commands/**/*.rs"], {
  query: "?raw",
  import: "default",
  eager: true,
});

const STOP_CALL = /\bstop_taken_session\s*\(|\.source\.stop\s*\(|\bstop_session\s*\(/g;

const isIdent = (c: string | undefined) => c !== undefined && /[A-Za-z0-9_]/.test(c);

/** Removes Rust line and (nested) block comments, keeping string, raw-string and char literals. */
function stripComments(src: string): string {
  let out = "";
  let i = 0;
  while (i < src.length) {
    const c = src[i];
    const next = src[i + 1];
    if (c === "/" && next === "/") {
      while (i < src.length && src[i] !== "\n") i++;
      continue;
    }
    if (c === "/" && next === "*") {
      let depth = 1;
      i += 2;
      while (i < src.length && depth > 0) {
        if (src[i] === "/" && src[i + 1] === "*") {
          depth++;
          i += 2;
        } else if (src[i] === "*" && src[i + 1] === "/") {
          depth--;
          i += 2;
        } else {
          if (src[i] === "\n") out += "\n";
          i++;
        }
      }
      out += " ";
      continue;
    }
    const raw = /^(?:b?r)(#*)"/.exec(src.slice(i, i + 16));
    if (raw && !isIdent(src[i - 1])) {
      const end = src.indexOf('"' + raw[1], i + raw[0].length);
      const stop = end === -1 ? src.length : end + 1 + raw[1].length;
      out += src.slice(i, stop);
      i = stop;
      continue;
    }
    if (c === '"' || ((c === "b" || c === "c") && next === '"' && !isIdent(src[i - 1]))) {
      const start = i;
      if (c !== '"') i++;
      i++;
      while (i < src.length && src[i] !== '"') i += src[i] === "\\" ? 2 : 1;
      i++;
      out += src.slice(start, i);
      continue;
    }
    if (c === "'") {
      const ch = /^'(?:\\(?:u\{[0-9A-Fa-f]+\}|x[0-9A-Fa-f]{2}|.)|[^\\'])'/.exec(src.slice(i, i + 12));
      if (ch) {
        out += ch[0];
        i += ch[0].length;
        continue;
      }
    }
    out += c;
    i++;
  }
  return out;
}

function skipTrivia(src: string, i: number): number {
  while (i < src.length && /\s/.test(src[i]!)) i++;
  return i;
}

/** Index just past the matching closer for `{`/`(`/`[` at `open`. */
function matchingClose(src: string, open: number): number {
  const pairs: Record<string, string> = { "{": "}", "(": ")", "[": "]" };
  const openCh = src[open];
  const closeCh = openCh ? pairs[openCh] : undefined;
  if (!openCh || !closeCh) return src.length;
  let depth = 0;
  let i = open;
  while (i < src.length) {
    const c = src[i];
    if (c === '"' || (c === "r" && /^r#*"/.test(src.slice(i, i + 8)) && !isIdent(src[i - 1]))) {
      const raw = /^r(#*)"/.exec(src.slice(i, i + 8));
      if (raw) {
        const end = src.indexOf('"' + raw[1], i + raw[0].length);
        i = end === -1 ? src.length : end + 1 + raw[1].length;
        continue;
      }
      i++;
      while (i < src.length && src[i] !== '"') i += src[i] === "\\" ? 2 : 1;
    } else if (c === "'") {
      const ch = /^'(?:\\(?:u\{[0-9A-Fa-f]+\}|x[0-9A-Fa-f]{2}|.)|[^\\'])'/.exec(src.slice(i, i + 12));
      if (ch) i += ch[0].length - 1;
    } else if (c === openCh) depth++;
    else if (c === closeCh && --depth === 0) return i + 1;
    i++;
  }
  return src.length;
}

/** Index just past the cfg(test) module starting at the attribute `at`: its `}` or its `;`. */
function moduleEnd(src: string, at: number): number {
  const open = src.indexOf("{", at);
  const semi = src.indexOf(";", at);
  if (semi !== -1 && (open === -1 || semi < open)) return semi + 1;
  return matchingClose(src, open);
}

/** Comment-free production code with every #[cfg(test)] mod removed. */
function productionCode(src: string): string {
  let code = stripComments(src);
  const attr = /^[ \t]*#\[cfg\(test\)\][ \t]*\n(?:[ \t]*#\[[^\n]*\][ \t]*\n)*[ \t]*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+/m;
  for (let m = attr.exec(code); m; m = attr.exec(code)) {
    code = code.slice(0, m.index) + "\n" + code.slice(moduleEnd(code, m.index + m[0].length));
  }
  return code;
}

type FnItem = { name: string; isAsync: boolean; bodyStart: number; bodyEnd: number };

function listFns(code: string): FnItem[] {
  const fns: FnItem[] = [];
  const re = /\b(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)/g;
  for (let m = re.exec(code); m; m = re.exec(code)) {
    const headerStart = m.index;
    const isAsync = /\basync\s+fn\b/.test(code.slice(headerStart, headerStart + m[0].length));
    let i = headerStart + m[0].length;
    i = skipTrivia(code, i);
    if (code[i] === "<") {
      let depth = 0;
      while (i < code.length) {
        if (code[i] === "<") depth++;
        else if (code[i] === ">" && --depth === 0) {
          i++;
          break;
        }
        i++;
      }
      i = skipTrivia(code, i);
    }
    if (code[i] !== "(") continue;
    i = matchingClose(code, i);
    i = skipTrivia(code, i);
    if (code.startsWith("->", i)) {
      i += 2;
      while (i < code.length && code[i] !== "{") i++;
    }
    i = skipTrivia(code, i);
    if (code[i] !== "{") continue;
    const bodyEnd = matchingClose(code, i);
    fns.push({ name: m[1]!, isAsync, bodyStart: i, bodyEnd });
  }
  return fns;
}

/** Ranges of spawn_blocking closure bodies (block or single expression) inside `src`. */
function spawnBlockingRanges(src: string): Array<[number, number]> {
  const ranges: Array<[number, number]> = [];
  const re = /\bspawn_blocking\s*\(/g;
  for (let m = re.exec(src); m; m = re.exec(src)) {
    const open = m.index + m[0].length - 1;
    const close = matchingClose(src, open);
    const inner = src.slice(open + 1, close - 1);
    const closure = /(?:move\s*)?\|[^|]*\|/.exec(inner);
    if (!closure) continue;
    let i = open + 1 + closure.index + closure[0].length;
    i = skipTrivia(src, i);
    if (src[i] === "{") {
      ranges.push([i, matchingClose(src, i)]);
    } else {
      ranges.push([i, close - 1]);
    }
  }
  return ranges;
}

function inRanges(index: number, ranges: Array<[number, number]>): boolean {
  return ranges.some(([a, b]) => index >= a && index < b);
}

function stopCallIndexes(src: string): number[] {
  const found: number[] = [];
  STOP_CALL.lastIndex = 0;
  for (let m = STOP_CALL.exec(src); m; m = STOP_CALL.exec(src)) found.push(m.index);
  return found;
}

function blockingStopHelpers(code: string, fns: FnItem[]): Set<string> {
  const helpers = new Set<string>();
  for (const fn of fns) {
    const body = code.slice(fn.bodyStart, fn.bodyEnd);
    const ranges = spawnBlockingRanges(body);
    if (stopCallIndexes(body).some((i) => !inRanges(i, ranges))) helpers.add(fn.name);
  }
  return helpers;
}

function helperCallIndexes(body: string, helpers: Set<string>): number[] {
  const found: number[] = [];
  for (const name of helpers) {
    const re = new RegExp(`\\b${name}\\s*\\(`, "g");
    for (let m = re.exec(body); m; m = re.exec(body)) found.push(m.index);
  }
  return found;
}

/** Violations: async fn stop calls (direct or via a same-file helper) outside spawn_blocking. */
function offendersIn(src: string, path = "src"): string[] {
  const code = productionCode(src);
  const fns = listFns(code);
  const helpers = blockingStopHelpers(code, fns);
  const offenders: string[] = [];
  for (const fn of fns.filter((f) => f.isAsync)) {
    const body = code.slice(fn.bodyStart, fn.bodyEnd);
    const ranges = spawnBlockingRanges(body);
    for (const i of stopCallIndexes(body)) {
      if (!inRanges(i, ranges)) offenders.push(`${path}::${fn.name} stop call`);
    }
    for (const i of helperCallIndexes(body, helpers)) {
      if (!inRanges(i, ranges)) offenders.push(`${path}::${fn.name} helper stop`);
    }
  }
  return offenders;
}

function allOffenders(): string[] {
  return Object.entries(sources).flatMap(([path, src]) => offendersIn(src, path));
}

describe("async command capture stop runs off the runtime", () => {
  it("scans the command sources", () => {
    expect(Object.keys(sources).length).toBeGreaterThan(0);
  });

  it("flags a direct stop_taken_session call in an async fn", () => {
    const src = "async fn update_camera() { stop_taken_session(session); }\n";
    expect(offendersIn(src)).toEqual(["src::update_camera stop call"]);
  });

  it("flags .source.stop() and stop_session( in an async fn", () => {
    expect(offendersIn("async fn a() { session.source.stop(); }")).toEqual(["src::a stop call"]);
    expect(offendersIn("async fn b() { vm.stop_session(id); }")).toEqual(["src::b stop call"]);
  });

  it("allows those calls inside a spawn_blocking closure", () => {
    const block = "async fn a() { tokio::task::spawn_blocking(move || { stop_taken_session(s); }).await; }\n";
    const expr = "async fn b() { tokio::task::spawn_blocking(move || stop_taken_session(s)).await; }\n";
    expect(offendersIn(block)).toEqual([]);
    expect(offendersIn(expr)).toEqual([]);
  });

  it("flags an async fn that calls a same-file helper which stops on the caller thread", () => {
    const src =
      "fn update_camera_in() { stop_taken_session(session); }\nasync fn update_camera() { update_camera_in(); }\n";
    expect(offendersIn(src)).toEqual(["src::update_camera helper stop"]);
  });

  it("allows an async fn that runs that helper inside spawn_blocking", () => {
    const src =
      "fn update_camera_in() { stop_taken_session(session); }\nasync fn update_camera() { tokio::task::spawn_blocking(move || update_camera_in()).await; }\n";
    expect(offendersIn(src)).toEqual([]);
  });

  it("ignores stop calls inside #[cfg(test)] modules and comments", () => {
    const src =
      "async fn a() {}\n#[cfg(test)]\nmod tests {\n  async fn t() { stop_taken_session(s); }\n}\n";
    expect(offendersIn(src)).toEqual([]);
    expect(offendersIn("async fn a() { /* stop_taken_session(s); */ }\n")).toEqual([]);
  });

  it("finds no capture stop on the async runtime (baseline 0)", () => {
    expect(
      allOffenders(),
      "async fn in src-tauri/src/commands called stop_taken_session(, .source.stop() or stop_session( outside spawn_blocking. Run the stop (or the _in body) in spawn_blocking like disconnect_camera.",
    ).toEqual([]);
  });
});
