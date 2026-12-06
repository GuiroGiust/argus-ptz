import { describe, expect, it } from "vitest";

const srcModules = import.meta.glob<string>(
  ["../**/*.{ts,tsx}", "!../**/*.test.ts", "!../**/*.test.tsx"],
  { query: "?raw", import: "default", eager: true },
);

const OWNER = "../hooks/use-tauri-event.ts";

const importsEventApi = (source: string) => /from\s+["']@tauri-apps\/api\/event["']/.test(source);

describe("Tauri event listeners have one owner", () => {
  it("only useTauriEvent imports @tauri-apps/api/event", () => {
    const offenders = Object.entries(srcModules)
      .filter(([, source]) => importsEventApi(source))
      .map(([path]) => path)
      .filter((p) => p !== OWNER)
      .sort();
    expect(
      offenders,
      "Do not call listen() from @tauri-apps/api/event here. Use useTauriEvent (src/hooks/use-tauri-event.ts), " +
        "or useControllerRawReport for controller-raw-report: they unlisten a listener that resolves after unmount.",
    ).toEqual([]);
  });
});
