import { getCurrentWindow } from "@tauri-apps/api/window";

type UnlistenFn = () => void;

export type WindowApi = {
  minimize: () => Promise<void>;
  toggleMaximize: () => Promise<void>;
  close: () => Promise<void>;
  isMaximized: () => Promise<boolean>;
  onResized: (cb: () => void) => Promise<UnlistenFn>;
};

function createFallback(): WindowApi {
  return {
    minimize: async () => {},
    toggleMaximize: async () => {},
    close: async () => {},
    isMaximized: async () => false,
    onResized: async () => {
      const noop = () => {};
      return noop;
    },
  };
}

let cached: WindowApi | null = null;

export function getAppWindow(): WindowApi {
  if (cached) return cached;

  try {
    const win = getCurrentWindow();
    cached = {
      minimize: () => win.minimize(),
      toggleMaximize: () => win.toggleMaximize(),
      close: () => win.close(),
      isMaximized: () => win.isMaximized(),
      onResized: (cb: () => void) => win.onResized(cb),
    };
  } catch {
    cached = createFallback();
  }

  return cached;
}
