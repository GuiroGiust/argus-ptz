import path from "node:path";
import { fileURLToPath } from "node:url";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../..");

export default defineConfig({
  root: here,
  plugins: [react()],
  resolve: {
    alias: {
      "@tauri-apps/api/core": path.join(here, "tauri-mock.ts"),
      "@tauri-apps/api/event": path.join(here, "tauri-mock.ts"),
      "@tauri-apps/api/window": path.join(here, "tauri-mock.ts"),
    },
  },
  server: {
    host: "127.0.0.1",
    port: 1421,
    strictPort: true,
    fs: { allow: [repo] },
  },
});
