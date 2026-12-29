import { describe, expect, it } from "vitest";

const sources = import.meta.glob<string>(["../../src-tauri/src/**/*.rs"], {
  query: "?raw",
  import: "default",
  eager: true,
});

// Shrink-only. Remaining production callers that save cameras while holding the manager lock.
const BASELINE: Record<string, number> = {
  "../../src-tauri/src/commands/video_commands.rs": 1,
};

const MUTATOR = /(?:\.|CameraManager::)\s*(?:add_camera|update_camera|remove_camera|set_active_camera|clear_active_camera)\s*\(/g;

/** Replaces comments and string/char literals with spaces, preserving newlines. */
function codeOnly(src: string): string {
  let out = "";
  let i = 0;
  const blank = (end: number) => {
    out += src.slice(i, end).replace(/[^\n]/g, " ");
    i = end;
  };
  while (i < src.length) {
    const rest = src.slice(i);
    if (rest.startsWith("//")) {
      const end = src.indexOf("\n", i);
      blank(end < 0 ? src.length : end);
      continue;
    }
    if (rest.startsWith("/*")) {
      let depth = 1;
      let j = i + 2;
      while (j < src.length && depth > 0) {
        if (src.startsWith("/*", j)) {
          depth++;
          j += 2;
        } else if (src.startsWith("*/", j)) {
          depth--;
          j += 2;
        } else j++;
      }
      blank(j);
      continue;
    }
    const boundary = i === 0 || !/[A-Za-z0-9_]/.test(src[i - 1]);
    const raw = boundary ? /^(?:b?r)(#*)"/.exec(src.slice(i, i + 16)) : null;
    if (raw) {
      const close = '"' + raw[1];
      const end = src.indexOf(close, i + raw[0].length);
      blank(end < 0 ? src.length : end + close.length);
      continue;
    }
    if (src[i] === '"') {
      let j = i + 1;
      while (j < src.length && src[j] !== '"') j += src[j] === "\\" ? 2 : 1;
      blank(Math.min(src.length, j + 1));
      continue;
    }
    if (src[i] === "'") {
      const ch = /^'(?:\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^\\'])'/.exec(src.slice(i, i + 12));
      if (ch) {
        blank(i + ch[0].length);
        continue;
      }
    }
    out += src[i++];
  }
  return out;
}

function countSyncMutators(src: string): number {
  let code = codeOnly(src);
  const attr = /#\[cfg\(test\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:mod|fn)\s+\w+/g;
  let m: RegExpExecArray | null;
  while ((m = attr.exec(code))) {
    let j = attr.lastIndex;
    let parens = 0;
    while (j < code.length) {
      const c = code[j];
      if (c === "(" || c === "[") parens++;
      else if (c === ")" || c === "]") parens--;
      else if (parens === 0 && (c === "{" || c === ";")) break;
      j++;
    }
    if (code[j] === "{") {
      let depth = 0;
      for (; j < code.length; j++) {
        if (code[j] === "{") depth++;
        else if (code[j] === "}" && --depth === 0) break;
      }
    }
    const end = Math.min(code.length, j + 1);
    code = code.slice(0, m.index) + code.slice(m.index, end).replace(/[^\n]/g, " ") + code.slice(end);
    attr.lastIndex = end;
  }
  return code.match(MUTATOR)?.length ?? 0;
}

describe("production synchronous camera mutator calls only shrink", () => {
  it("counts synchronous calls and ignores deferred calls, comments, and tests", () => {
    expect(
      countSyncMutators(
        "mgr.add_camera(a); mgr\n .update_camera(b); mgr.remove_camera(&id);\n" +
          "mgr.set_active_camera(id); CameraManager::clear_active_camera(mgr);\n" +
          "mgr.update_camera_deferred(c); // mgr.add_camera(d)\n" +
          "#[cfg(test)]\nfn helper() { mgr.add_camera(e); }\n" +
          "#[cfg(test)]\nmod tests { fn t() { mgr.remove_camera(&id); } }\n",
      ),
    ).toBe(5);
  });

  it("matches the remaining baseline", () => {
    expect(Object.keys(sources).length).toBeGreaterThan(0);
    const found: Record<string, number> = {};
    for (const [path, src] of Object.entries(sources)) {
      const n = countSyncMutators(src);
      if (n > 0) found[path] = n;
    }
    expect(
      found,
      "Use deferred camera mutators and save the snapshot after releasing the manager lock. Lower BASELINE when synchronous calls are removed.",
    ).toEqual(BASELINE);
  });
});
