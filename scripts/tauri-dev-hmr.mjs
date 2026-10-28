/** Launch `tauri dev` with ARGUS_HMR=1 (Vite HMR instead of static preview). */
import { spawn } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const env = { ...process.env, ARGUS_HMR: "1" };

const child = spawn("npx", ["tauri", "dev"], {
  cwd: root,
  stdio: "inherit",
  shell: true,
  env,
});

child.on("exit", (code) => process.exit(code ?? 0));
