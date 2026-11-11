import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  // Vitest (npm test) — pure unit tests under src/**/*.test.ts(x)
  test: {
    environment: "node",
    include: ["src/**/*.test.ts", "src/**/*.test.tsx"],
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    // Warm the cold-path modules so first WebView navigation is not a transform waterfall.
    warmup: {
      clientFiles: [
        "./src/main.tsx",
        "./src/App.tsx",
        "./src/components/layout/app-shell.tsx",
        "./src/components/layout/menu-bar.tsx",
        "./src/stores/ui-store.ts",
        "./src/hooks/use-controller-poll.ts",
      ],
    },
    watch: {
      // Avoid re-scanning the huge Rust target tree (especially painful on OneDrive).
      ignored: ["**/src-tauri/target/**", "**/src-tauri/gen/**"],
    },
  },
  envPrefix: ["VITE_", "TAURI_"],
  optimizeDeps: {
    include: [
      "react",
      "react-dom",
      "react/jsx-runtime",
      "zustand",
      "zustand/middleware",
      "zustand/middleware/immer",
      "immer",
      "@tauri-apps/api/core",
      "@tauri-apps/api/event",
      "@tauri-apps/api/window",
    ],
  },
  build: {
    target: "esnext",
    minify: !process.env.TAURI_DEBUG ? "esbuild" : false,
    sourcemap: !!process.env.TAURI_DEBUG,
    // Keep the initial shell chunk lean; heavy dialogs stay in async chunks.
    rollupOptions: {
      output: {
        manualChunks: {
          "vendor-react": ["react", "react-dom"],
          "vendor-zustand": ["zustand", "immer"],
        },
      },
    },
  },
});
