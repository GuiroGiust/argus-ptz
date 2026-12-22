import { describe, expect, it } from "vitest";

const sources = import.meta.glob<string>(["../../src-tauri/src/**/*.rs"], {
  query: "?raw",
  import: "default",
  eager: true,
});

const FS_WRITE = /\bfs::write\s*\(/g;

// Shrink-only. Per-file count of non-test fs::write( calls under src-tauri/src/ when this ratchet landed.
// Lower a number when you remove one. New persisted writes go through crate::models::persist::write_atomic.
const BASELINE: Record<string, number> = {
  // write_atomic fallback when the rename fails (AV scan, OneDrive sync).
  "../../src-tauri/src/models/persist.rs": 1,
  // diagnostic discovery dump.
  "../../src-tauri/src/services/input_service_windows.rs": 1,
};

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
    // Raw string: r"...", r#"..."#, br#"..."#. Only when r/br starts a token.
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
      // Char literal ('a', '\'', '\u{1F600}'); otherwise a lifetime.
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

/** Index just past the cfg(test) module starting at the attribute `at`: its `}` or its `;`. */
function moduleEnd(src: string, at: number): number {
  const open = src.indexOf("{", at);
  const semi = src.indexOf(";", at);
  if (semi !== -1 && (open === -1 || semi < open)) return semi + 1;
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
    } else if (c === "{") depth++;
    else if (c === "}" && --depth === 0) return i + 1;
    i++;
  }
  return src.length;
}

/**
 * Comment-free production code with every #[cfg(test)] mod removed (braced body or mod x;).
 * Item-level #[cfg(test)] on fns/consts stays: hotkeys.rs has some before its write_atomic fallback.
 */
function productionCode(src: string): string {
  let code = stripComments(src);
  const attr = /^[ \t]*#\[cfg\(test\)\][ \t]*\n(?:[ \t]*#\[[^\n]*\][ \t]*\n)*[ \t]*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+/m;
  for (let m = attr.exec(code); m; m = attr.exec(code)) {
    code = code.slice(0, m.index) + "\n" + code.slice(moduleEnd(code, m.index + m[0].length));
  }
  return code;
}

function countFsWrites(src: string): number {
  return productionCode(src).match(FS_WRITE)?.length ?? 0;
}

const CORRUPT = /\.corrupt-/g;
const PERSIST_FILE = "../../src-tauri/src/models/persist.rs";

function countCorruptLiterals(src: string): number {
  return productionCode(src).match(CORRUPT)?.length ?? 0;
}

/** Non-persist Rust files whose non-test code contains a `.corrupt-` literal. persist.rs owns quarantine naming. */
function corruptOffenders(files: Record<string, string>): string[] {
  return Object.entries(files)
    .filter(([path]) => path !== PERSIST_FILE)
    .map(([path, src]) => ({ path, n: countCorruptLiterals(src) }))
    .filter(({ n }) => n > 0)
    .map(({ path, n }) => `${path}: ${n}`);
}

function counts(): Record<string, number> {
  const found: Record<string, number> = {};
  for (const [path, source] of Object.entries(sources)) {
    const n = countFsWrites(source);
    if (n > 0) found[path] = n;
  }
  return found;
}

describe("non-test fs::write( calls in src-tauri/src only shrink", () => {
  const found = counts();

  it("scans the Rust sources", () => {
    expect(Object.keys(sources).length).toBeGreaterThan(0);
  });

  it("counts bare fs::write( and std::fs::write(", () => {
    expect(countFsWrites("fs::write(p, b)?;")).toBe(1);
    expect(countFsWrites("std::fs::write (&p, b)?;")).toBe(1);
    expect(countFsWrites("myfs::write(p, b)?; fs::write_all(p);")).toBe(0);
  });

  it("ignores matches inside the #[cfg(test)] module", () => {
    const src = "fn a() { std::fs::write(p, b); }\n#[cfg(test)]\nmod tests {\n  fn t() { std::fs::write(p, b); }\n}\n";
    expect(countFsWrites(src)).toBe(1);
  });

  it("keeps production code after a #[cfg(test)] module, including mod x;", () => {
    const src = "#[cfg(test)]\nmod send_asserts;\n#[cfg(test)]\nmod tests {\n  fn t() { let s = \"}\"; fs::write(p, b); }\n}\nfn save() { std::fs::write(p, b); }\n";
    expect(countFsWrites(src)).toBe(1);
  });

  it("keeps production code after an item-level #[cfg(test)]", () => {
    const src = "#[cfg(test)]\npub fn helper() {}\nfn save() { std::fs::write(p, b); }\n";
    expect(countFsWrites(src)).toBe(1);
  });

  it("ignores matches inside // and /* */ comments", () => {
    expect(countFsWrites("// fs::write(p, b)\nlet x = 1; // std::fs::write(p, b)")).toBe(0);
    expect(countFsWrites("/* fs::write(p, b) /* nested */ std::fs::write(p, b) */\nfs::write(p, b);")).toBe(1);
  });

  it("does not treat // inside a string literal as a comment", () => {
    expect(countFsWrites('let u = "http://x"; fs::write(p, b);')).toBe(1);
    expect(countFsWrites("let q = '\"'; fs::write(p, b); // c")).toBe(1);
  });

  it("adds none beyond the baseline", () => {
    const grew = Object.entries(found)
      .filter(([path, n]) => n > (BASELINE[path] ?? 0))
      .map(([path, n]) => `${path}: ${n} > ${BASELINE[path] ?? 0}`);
    expect(
      grew,
      "Direct fs::write( in non-test Rust code. Use crate::models::persist::write_atomic instead of fs::write( for persisted files.",
    ).toEqual([]);
  });

  it("lowers the baseline when fs::write calls are removed", () => {
    const shrank = Object.entries(BASELINE)
      .filter(([path, n]) => (found[path] ?? 0) < n)
      .map(([path, n]) => `${path}: ${found[path] ?? 0} < ${n}`);
    expect(
      shrank,
      "fs::write( calls were removed. Lower these numbers in BASELINE (or delete the entry) in src/lib/fs-write-ratchet.test.ts.",
    ).toEqual([]);
  });
});

describe("non-test .corrupt- quarantine literals live only in models/persist.rs", () => {
  it("rejects .corrupt- in a non-persist file", () => {
    const files = { "../../src-tauri/src/models/hotkeys.rs": 'let b = format!("{base}.corrupt-{secs}");' };
    expect(corruptOffenders(files)).toEqual(["../../src-tauri/src/models/hotkeys.rs: 1"]);
    expect(countCorruptLiterals('name.starts_with("HotkeyBindings.json.corrupt-")')).toBe(1);
  });

  it("ignores .corrupt- inside #[cfg(test)] modules", () => {
    const src = '#[cfg(test)]\nmod tests {\n  fn t() { assert!(n.starts_with("x.json.corrupt-")); }\n}\n';
    expect(countCorruptLiterals(src)).toBe(0);
    expect(corruptOffenders({ "../../src-tauri/src/services/obs_service.rs": src })).toEqual([]);
  });

  it("ignores .corrupt- inside // and /* */ comments", () => {
    expect(countCorruptLiterals("/// renamed aside with a .corrupt-<unix_secs>\nfn a() {}")).toBe(0);
    expect(countCorruptLiterals("/* .corrupt- /* nested */ .corrupt- */\nfn a() {}")).toBe(0);
  });

  it("allows .corrupt- in src-tauri/src/models/persist.rs", () => {
    expect(sources[PERSIST_FILE]).toBeDefined();
    expect(countCorruptLiterals(sources[PERSIST_FILE] ?? "")).toBeGreaterThan(0);
    expect(corruptOffenders({ [PERSIST_FILE]: 'let c = format!("{base}.corrupt-{secs}");' })).toEqual([]);
  });

  it("finds no .corrupt- outside persist.rs", () => {
    expect(
      corruptOffenders(sources),
      "Non-test .corrupt- quarantine literal outside src-tauri/src/models/persist.rs. Use crate::models::persist (quarantine_corrupt_file / corrupt_backup_path) instead of building .corrupt- names yourself.",
    ).toEqual([]);
  });
});
