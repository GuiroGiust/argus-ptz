import { describe, expect, it } from "vitest";

const srcModules = import.meta.glob<string>(
  ["../**/*.{ts,tsx}", "!../**/*.test.ts", "!../**/*.test.tsx"],
  { query: "?raw", import: "default", eager: true },
);

const OWNER = "../hooks/use-tauri-event.ts";

// Shrink-only: delete an entry when its file moves to useTauriEvent. Never add one.
const LEGACY_DIRECT_LISTEN = [
  "../components/camera/camera-feed.tsx",
  "../components/config/video-test-preview.tsx",
  "../components/controller/controller-byte-mapper.tsx",
  "../components/controller/controller-remap-dialog.tsx",
];

const importsEventApi = (source: string) => /from\s+["']@tauri-apps\/api\/event["']/.test(source);

describe("Tauri event listeners have one owner", () => {
  const importers = Object.entries(srcModules)
    .filter(([, source]) => importsEventApi(source))
    .map(([path]) => path)
    .sort();

  it("only useTauriEvent imports @tauri-apps/api/event, bar the shrinking legacy list", () => {
    const offenders = importers.filter((p) => p !== OWNER && !LEGACY_DIRECT_LISTEN.includes(p));
    expect(
      offenders,
      "Do not call listen() from @tauri-apps/api/event here. Use useTauriEvent (src/hooks/use-tauri-event.ts), " +
        "or useControllerRawReport for controller-raw-report: they unlisten a listener that resolves after unmount.",
    ).toEqual([]);
  });

  it("the legacy list holds only files that still import it", () => {
    const stale = LEGACY_DIRECT_LISTEN.filter((p) => !importers.includes(p));
    expect(stale, "Remove these from LEGACY_DIRECT_LISTEN: they no longer import the event API.").toEqual([]);
  });
});
