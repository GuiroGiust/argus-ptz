// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.hoisted(() => {
  const memory = new Map<string, string>();
  const localStorage = {
    getItem: (key: string) => memory.get(key) ?? null,
    setItem: (key: string, value: string) => {
      memory.set(key, value);
    },
    removeItem: (key: string) => {
      memory.delete(key);
    },
    clear: () => {
      memory.clear();
    },
    key: () => null,
    get length() {
      return memory.size;
    },
  };
  vi.stubGlobal("window", { localStorage });
  vi.stubGlobal("localStorage", localStorage);
});

import { useUiStore } from "./ui-store";

beforeEach(() => {
  useUiStore.setState({
    theme: "dark",
    sidebarOpen: false,
    layoutMode: "pip",
    activeNav: "cameras",
    remapDialogOpen: false,
    ptzPanelSplitPct: 38,
    ptzSpeedScale: 0.5,
    heroGridOverlay: "none",
    heroMarginOverlay: "none",
  });
});

describe("ui store", () => {
  it("toggles and sets theme", () => {
    useUiStore.getState().toggleTheme();
    expect(useUiStore.getState().theme).toBe("light");
    useUiStore.getState().toggleTheme();
    expect(useUiStore.getState().theme).toBe("dark");
    useUiStore.getState().setTheme("light");
    expect(useUiStore.getState().theme).toBe("light");
  });

  it("sets sidebar, nav, and remap dialog", () => {
    useUiStore.getState().setSidebarOpen(true);
    useUiStore.getState().setActiveNav("hotkeys");
    useUiStore.getState().openRemapDialog();
    expect(useUiStore.getState().sidebarOpen).toBe(true);
    expect(useUiStore.getState().activeNav).toBe("hotkeys");
    expect(useUiStore.getState().remapDialogOpen).toBe(true);
    useUiStore.getState().closeRemapDialog();
    expect(useUiStore.getState().remapDialogOpen).toBe(false);
  });

  it("toggles layout through grid, pip, and list", () => {
    useUiStore.getState().setLayoutMode("grid");
    expect(useUiStore.getState().layoutMode).toBe("grid");
    useUiStore.getState().toggleLayoutMode();
    expect(useUiStore.getState().layoutMode).toBe("pip");
    useUiStore.getState().toggleLayoutMode();
    expect(useUiStore.getState().layoutMode).toBe("list");
    useUiStore.getState().toggleLayoutMode();
    expect(useUiStore.getState().layoutMode).toBe("grid");
  });

  it("rehydrates a persisted single layout as pip", async () => {
    localStorage.setItem(
      "argus-ui-store",
      JSON.stringify({
        state: {
          theme: "light",
          sidebarOpen: true,
          layoutMode: "single",
          activeNav: "hotkeys",
          ptzPanelSplitPct: 40,
          ptzSpeedScale: 0.4,
          heroGridOverlay: "thirds",
          heroMarginOverlay: "5",
        },
        version: 0,
      }),
    );

    await useUiStore.persist.rehydrate();

    expect(useUiStore.getState().layoutMode).toBe("pip");
    expect(useUiStore.getState().theme).toBe("light");
    expect(useUiStore.getState().activeNav).toBe("hotkeys");
    expect(useUiStore.getState().heroGridOverlay).toBe("thirds");

    const stored = JSON.parse(localStorage.getItem("argus-ui-store") ?? "{}") as {
      state?: { layoutMode?: string };
      version?: number;
    };
    expect(stored.state?.layoutMode).toBe("pip");
    expect(stored.version).toBe(1);
  });

  it("keeps a persisted grid layout on rehydrate", async () => {
    localStorage.setItem(
      "argus-ui-store",
      JSON.stringify({
        state: { layoutMode: "grid", theme: "dark" },
        version: 0,
      }),
    );

    await useUiStore.persist.rehydrate();

    expect(useUiStore.getState().layoutMode).toBe("grid");
  });

  it("clamps the PTZ split and speed scale", () => {
    useUiStore.getState().setPtzPanelSplitPct(10);
    expect(useUiStore.getState().ptzPanelSplitPct).toBe(22);
    useUiStore.getState().setPtzPanelSplitPct(90);
    expect(useUiStore.getState().ptzPanelSplitPct).toBe(70);
    useUiStore.getState().setPtzPanelSplitPct(40);
    expect(useUiStore.getState().ptzPanelSplitPct).toBe(40);

    useUiStore.getState().setPtzSpeedScale(0);
    expect(useUiStore.getState().ptzSpeedScale).toBe(0.05);
    useUiStore.getState().setPtzSpeedScale(2);
    expect(useUiStore.getState().ptzSpeedScale).toBe(1);
    useUiStore.getState().setPtzSpeedScale(0.25);
    expect(useUiStore.getState().ptzSpeedScale).toBe(0.25);
  });

  it("sets hero overlays", () => {
    useUiStore.getState().setHeroGridOverlay("thirds");
    useUiStore.getState().setHeroMarginOverlay("10");
    expect(useUiStore.getState().heroGridOverlay).toBe("thirds");
    expect(useUiStore.getState().heroMarginOverlay).toBe("10");
  });
});
