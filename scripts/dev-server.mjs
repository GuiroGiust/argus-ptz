/**
 * Dev server for `tauri dev` (beforeDevCommand).
 *
 * Default: production build + `vite preview` — static assets, fast WebView load.
 * HMR mode: set ARGUS_HMR=1 to use the normal Vite dev server (slower first paint
 * on OneDrive / cold caches, but hot reload).
 */
import { spawn } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const useHmr = process.env.ARGUS_HMR === "1" || process.env.ARGUS_HMR === "true";

function run(cmd, args, opts = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(cmd, args, {
      cwd: root,
      stdio: "inherit",
      shell: true,
      ...opts,
    });
    child.on("exit", (code) => {
      if (code === 0) resolve();
      else reject(new Error(`${cmd} ${args.join(" ")} exited ${code}`));
    });
    child.on("error", reject);
  });
}

if (useHmr) {
  console.log("[argus] starting Vite HMR dev server (ARGUS_HMR=1)");
  await run("npx", ["vite", "--host", "127.0.0.1", "--port", "1420", "--strictPort"]);
} else {
  console.log("[argus] fast cold-start mode: vite build + preview (set ARGUS_HMR=1 for HMR)");
  await run("npx", ["vite", "build"]);
  // preview keeps the process alive for Tauri's beforeDevCommand lifetime
  await run("npx", [
    "vite",
    "preview",
    "--host",
    "127.0.0.1",
    "--port",
    "1420",
    "--strictPort",
  ]);
}
