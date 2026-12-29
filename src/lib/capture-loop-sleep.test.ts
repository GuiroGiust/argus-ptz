import { describe, expect, it } from "vitest";

const sources = import.meta.glob<string>(["../../src-tauri/src/video/*_source.rs"], {
  query: "?raw",
  import: "default",
  eager: true,
});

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

function moduleEnd(src: string, at: number): number {
  const open = src.indexOf("{", at);
  const semi = src.indexOf(";", at);
  if (semi !== -1 && (open === -1 || semi < open)) return semi + 1;
  return matchingClose(src, open);
}

function productionCode(src: string): string {
  let code = stripComments(src);
  const attr = /^[ \t]*#\[cfg\(test\)\][ \t]*\n(?:[ \t]*#\[[^\n]*\][ \t]*\n)*[ \t]*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+/m;
  for (let m = attr.exec(code); m; m = attr.exec(code)) {
    code = code.slice(0, m.index) + "\n" + code.slice(moduleEnd(code, m.index + m[0].length));
  }
  return code;
}

function durationConsts(code: string): Record<string, number> {
  const found: Record<string, number> = {};
  const re =
    /\bconst\s+([A-Z][A-Z0-9_]*)\s*:\s*Duration\s*=\s*Duration::from_(millis|secs)\(\s*(\d+)/g;
  for (let m = re.exec(code); m; m = re.exec(code)) {
    const n = Number(m[3]);
    found[m[1]!] = m[2] === "secs" ? n * 1000 : n;
  }
  return found;
}

function sleepMs(arg: string, consts: Record<string, number>): number | null {
  const trimmed = arg.trim();
  const lit = /^Duration::from_(millis|secs)\(\s*(\d+)/.exec(trimmed);
  if (lit) {
    const n = Number(lit[2]);
    return lit[1] === "secs" ? n * 1000 : n;
  }
  if (/^[A-Z][A-Z0-9_]*$/.test(trimmed) && consts[trimmed] !== undefined) return consts[trimmed]!;
  return null;
}

function fnBodyRange(code: string, name: string): [number, number] | null {
  const re = new RegExp(`\\bfn\\s+${name}\\s*\\(`);
  const m = re.exec(code);
  if (!m) return null;
  const open = code.indexOf("{", m.index);
  if (open === -1) return null;
  return [open, matchingClose(code, open)];
}

function inRange(index: number, range: [number, number] | null): boolean {
  return range !== null && index >= range[0] && index < range[1];
}

/** Capture-thread / capture-loop regions: spawn closures and `fn capture_loop`. */
function captureLoopRanges(code: string): Array<[number, number]> {
  const ranges: Array<[number, number]> = [];
  const spawn = /\.spawn\s*\(\s*move\s*\|\|/g;
  for (let m = spawn.exec(code); m; m = spawn.exec(code)) {
    const open = code.indexOf("{", m.index);
    if (open === -1) continue;
    const end = matchingClose(code, open);
    const body = code.slice(open, end);
    if (/\bwhile\s+running\b/.test(body) || /\bsleep_interruptible\s*\(/.test(body)) {
      ranges.push([open, end]);
    }
  }
  const capture = fnBodyRange(code, "capture_loop");
  if (capture) ranges.push(capture);
  return ranges;
}

function enclosingThumbnail(code: string, index: number): boolean {
  const window = code.slice(Math.max(0, index - 240), index);
  return /\bthumbnail(?:_active)?\b/.test(window);
}

function isDownshiftSleep(arg: string, ms: number | null): boolean {
  return arg.trim() === "PEER_DOWNSHIFT_WAIT" || ms === 800;
}

/**
 * Long (>=100 ms) thread::sleep in a capture loop, except inside sleep_interruptible.
 * Thumbnail pacing and PEER_DOWNSHIFT waits are the call sites this guards.
 */
function offendersIn(src: string, path = "src"): string[] {
  const code = productionCode(src);
  const consts = durationConsts(code);
  const helper = fnBodyRange(code, "sleep_interruptible");
  const loops = captureLoopRanges(code);
  const offenders: string[] = [];
  const re = /\bthread::sleep\s*\(/g;
  for (let m = re.exec(code); m; m = re.exec(code)) {
    if (inRange(m.index, helper)) continue;
    const open = m.index + m[0].length - 1;
    const close = matchingClose(code, open);
    const arg = code.slice(open + 1, close - 1);
    const ms = sleepMs(arg, consts);
    if (ms !== null && ms < 100) continue;
    const inLoop = loops.some(([a, b]) => m.index >= a && m.index < b);
    const pacing = enclosingThumbnail(code, m.index) || isDownshiftSleep(arg, ms);
    if (!inLoop && !pacing) continue;
    if (ms === null && !pacing) continue;
    if (ms !== null && ms < 100) continue;
    // Existing reconnect / error-backoff waits are not thumbnail pacing or downshift.
    if (!pacing && (arg.trim() === "RECONNECT_DELAY" || ms === 200 || ms === 300)) continue;
    if (ms !== null && ms >= 100) {
      offenders.push(`${path}: thread::sleep(${arg.trim()})`);
    } else if (pacing) {
      offenders.push(`${path}: thread::sleep(${arg.trim()})`);
    }
  }
  return offenders;
}

function allOffenders(): string[] {
  return Object.entries(sources).flatMap(([path, src]) => offendersIn(src, path));
}

describe("capture loops do not thread::sleep 100ms or more", () => {
  it("scans the video source files", () => {
    expect(Object.keys(sources).length).toBeGreaterThan(0);
  });

  it("flags the old thumbnail-pacing thread::sleep", () => {
    const src = `
fn start() {
  thread::Builder::new().spawn(move || {
    while running.load(Ordering::SeqCst) {
      if thumbnail_active.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(500));
      }
    }
  });
}
`;
    expect(offendersIn(src).length).toBeGreaterThan(0);
  });

  it("flags the old downshift thread::sleep", () => {
    const src = `
const PEER_DOWNSHIFT_WAIT: Duration = Duration::from_millis(800);
fn start() {
  thread::Builder::new().spawn(move || {
    thread::sleep(PEER_DOWNSHIFT_WAIT);
    while running.load(Ordering::SeqCst) {}
  });
}
`;
    expect(offendersIn(src).length).toBeGreaterThan(0);
  });

  it("allows 10 ms slices inside sleep_interruptible and short capture polls", () => {
    const src = `
pub(crate) fn sleep_interruptible() {
  thread::sleep((deadline - now).min(SLEEP_SLICE));
}
fn start() {
  thread::Builder::new().spawn(move || {
    while running.load(Ordering::SeqCst) {
      thread::sleep(Duration::from_millis(10));
      sleep_interruptible(Duration::from_millis(500), &running, || false);
    }
  });
}
`;
    expect(offendersIn(src)).toEqual([]);
  });

  it("ignores long sleeps inside #[cfg(test)] modules and comments", () => {
    const src = `
fn start() {
  thread::Builder::new().spawn(move || {
    while running.load(Ordering::SeqCst) {}
  });
}
#[cfg(test)]
mod tests {
  fn t() { thread::sleep(Duration::from_millis(500)); }
}
`;
    expect(offendersIn(src)).toEqual([]);
    expect(offendersIn("fn start() { thread::Builder::new().spawn(move || { while running.load(Ordering::SeqCst) { /* thread::sleep(Duration::from_millis(500)); */ } }); }")).toEqual([]);
  });

  it("finds no long capture-loop sleeps outside sleep_interruptible", () => {
    expect(
      allOffenders(),
      "thread::sleep of 100 ms or more in a *_source.rs capture loop. Use sleep_interruptible so stop and yield can cancel thumbnail pacing and downshift waits.",
    ).toEqual([]);
  });
});
