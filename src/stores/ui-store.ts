import { create } from "zustand";
import { immer } from "zustand/middleware/immer";
import { persist } from "zustand/middleware";

export type Theme = "dark" | "light";
export type LayoutMode = "grid" | "pip" | "list";

/** Title-bar order. A stored "single" is not a mode; it migrates to pip. */
export const LAYOUT_CYCLE: readonly LayoutMode[] = ["grid", "pip", "list"];

export function nextLayoutMode(mode: LayoutMode): LayoutMode {
  const index = LAYOUT_CYCLE.indexOf(mode);
  return LAYOUT_CYCLE[(index + 1) % LAYOUT_CYCLE.length] ?? "grid";
}

/** grid / pip / list stay; "single" and anything else become pip. */
export function normalizeLayoutMode(mode: unknown): LayoutMode {
  if (mode === "grid" || mode === "pip" || mode === "list") return mode;
  return "pip";
}
export type NavSection = "cameras" | "settings" | "controller" | "hotkeys" | "advanced";
export type GridOverlay = "none" | "thirds" | "phi" | "triangle";
export type MarginOverlay = "none" | "5" | "10" | "15";

interface UiState {
  theme: Theme;
  sidebarOpen: boolean;
  layoutMode: LayoutMode;
  activeNav: NavSection;
  remapDialogOpen: boolean;
  /** Joystick column width % on the right of the PTZ dock (left = presets). Clamped 22–70. */
  ptzPanelSplitPct: number;
  /** Main Cameras Speed bar (0.05–1); mirrors backend `ui_ptz_speed_scale`. */
  ptzSpeedScale: number;
  /** Hero camera grid overlay type. */
  heroGridOverlay: GridOverlay;
  /** Hero camera margin/safe-area overlay percentage. */
  heroMarginOverlay: MarginOverlay;
}

interface UiActions {
  toggleTheme: () => void;
  setTheme: (theme: Theme) => void;
  setSidebarOpen: (open: boolean) => void;
  setLayoutMode: (mode: LayoutMode) => void;
  toggleLayoutMode: () => void;
  setActiveNav: (section: NavSection) => void;
  openRemapDialog: () => void;
  closeRemapDialog: () => void;
  setPtzPanelSplitPct: (pct: number) => void;
  setPtzSpeedScale: (scale: number) => void;
  setHeroGridOverlay: (overlay: GridOverlay) => void;
  setHeroMarginOverlay: (overlay: MarginOverlay) => void;
}

type UiStore = UiState & UiActions;

function normalizePersistedLayout(persisted: unknown): object {
  if (!persisted || typeof persisted !== "object") return {};
  const state = persisted as { layoutMode?: unknown };
  return { ...state, layoutMode: normalizeLayoutMode(state.layoutMode) };
}

export const useUiStore = create<UiStore>()(
  persist(
    immer((set) => ({
      theme: "dark",
      sidebarOpen: false,
      layoutMode: "pip" as LayoutMode,
      activeNav: "cameras" as NavSection,
      remapDialogOpen: false,
      ptzPanelSplitPct: 38,
      ptzSpeedScale: 0.5,
      heroGridOverlay: "none" as GridOverlay,
      heroMarginOverlay: "none" as MarginOverlay,

      toggleTheme: () =>
        set((state) => {
          state.theme = state.theme === "dark" ? "light" : "dark";
        }),

      setTheme: (theme) =>
        set((state) => {
          state.theme = theme;
        }),

      setSidebarOpen: (open) =>
        set((state) => {
          state.sidebarOpen = open;
        }),

      setLayoutMode: (mode) =>
        set((state) => {
          state.layoutMode = mode;
        }),

      toggleLayoutMode: () =>
        set((state) => {
          state.layoutMode = nextLayoutMode(state.layoutMode);
        }),

      setActiveNav: (section) =>
        set((state) => {
          state.activeNav = section;
        }),

      openRemapDialog: () =>
        set((state) => {
          state.remapDialogOpen = true;
        }),

      closeRemapDialog: () =>
        set((state) => {
          state.remapDialogOpen = false;
        }),

      setPtzPanelSplitPct: (pct) =>
        set((state) => {
          state.ptzPanelSplitPct = Math.min(70, Math.max(22, pct));
        }),

      setPtzSpeedScale: (scale) =>
        set((state) => {
          state.ptzSpeedScale = Math.min(1, Math.max(0.05, scale));
        }),

      setHeroGridOverlay: (overlay) =>
        set((state) => {
          state.heroGridOverlay = overlay;
        }),

      setHeroMarginOverlay: (overlay) =>
        set((state) => {
          state.heroMarginOverlay = overlay;
        }),
    })),
    {
      name: "argus-ui-store",
      // Avoid blocking first paint on localStorage read; App rehydrates after mount.
      skipHydration: true,
      // v1 drops "single". Older saves are version 0, so migrate rewrites them.
      version: 1,
      migrate: (persisted) => normalizePersistedLayout(persisted),
      merge: (persisted, current) => ({
        ...current,
        ...normalizePersistedLayout(persisted),
      }),
      partialize: (state) => ({
        theme: state.theme,
        sidebarOpen: state.sidebarOpen,
        layoutMode: state.layoutMode,
        activeNav: state.activeNav,
        ptzPanelSplitPct: state.ptzPanelSplitPct,
        ptzSpeedScale: state.ptzSpeedScale,
        heroGridOverlay: state.heroGridOverlay,
        heroMarginOverlay: state.heroMarginOverlay,
      }),
    },
  ),
);
