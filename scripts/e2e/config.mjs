/**
 * Platform-specific E2E configuration.
 * Repo root is two directories up from this file (scripts/e2e/config.mjs).
 */
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const isWin = process.platform === "win32";
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");

export const cfg = {
  isWin,
  appBinary: path.resolve(
    root,
    process.env.E2E_APP ||
      (isWin ? "src-tauri/target/debug/argus-ptz.exe" : "src-tauri/target/debug/argus-ptz"),
  ),
  driverUrl: process.env.E2E_DRIVER_URL || "http://127.0.0.1:4444",
  viscaHost: "127.0.0.1",
  viscaPort: Number(process.env.E2E_VISCA_PORT || 52381),
  fakeCameraUrl: process.env.E2E_FAKE_CAM_URL || "http://127.0.0.1:8090/cam.mjpg",
  videoProtocol: process.env.E2E_VIDEO_PROTOCOL || "Uvc",
  // UVC device picked from the app's own list_webcam_devices (substring, case-insensitive; "" = first device)
  uvcMatch: process.env.E2E_UVC_MATCH ?? (isWin ? "OBSBOT" : ""),
  uvcSize: isWin ? { width: 1280, height: 720, frame_rate: 30 } : { width: 640, height: 360, frame_rate: 15 },
  viscaLog: process.env.E2E_VISCA_LOG || os.tmpdir() + "/argus-e2e-visca.jsonl",
  // Default: tauri-driver launches the app. E2E_ATTACH=host:port: attach msedgedriver to an app the runner
  // started itself (WebView2 --remote-debugging-port) so the app's stdout log can be captured (E2E_APP_LOG).
  get sessionCaps() {
    const a = process.env.E2E_ATTACH;
    return a ? { alwaysMatch: { browserName: "webview2", "ms:edgeOptions": { debuggerAddress: a } } }
      : { alwaysMatch: { "tauri:options": { application: this.appBinary } } };
  },
  timeouts: { launchMs: 60000, uiMs: 15000, videoMs: 15000, ptzMs: 5000 },
};
