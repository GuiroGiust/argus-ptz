import { describe, expect, it } from "vitest";

const srcModules = import.meta.glob<string>(
  ["../**/*.{ts,tsx}", "!../**/*.test.ts", "!../**/*.test.tsx"],
  { query: "?raw", import: "default", eager: true },
);

const OWNER = "../hooks/use-camera-events.ts";

/** Camera-list events: they add, update, remove, select, or deselect cameras, or change a camera's status. */
const CAMERA_LIST_EVENTS = [
  "CAMERA_ADDED",
  "CAMERA_UPDATED",
  "CAMERA_REMOVED",
  "CAMERA_SELECTED",
  "CAMERA_DESELECTED",
  "CAMERA_STATUS_CHANGED",
];
const CAMERA_LIST_EVENT_NAMES = [
  "camera-added",
  "camera-updated",
  "camera-removed",
  "camera-selected",
  "camera-deselected",
  "camera-status-changed",
];

const LISTENER_CALL = /useTauriEvent\s*(?:<[^(]*>)?\(\s*([^,]+),/g;

function listensToCameraList(source: string): boolean {
  for (const match of source.matchAll(LISTENER_CALL)) {
    const arg = match[1];
    if (CAMERA_LIST_EVENTS.some((name) => new RegExp(`\\bEVENTS\\.${name}\\b`).test(arg))) return true;
    if (CAMERA_LIST_EVENT_NAMES.some((name) => arg.includes(`"${name}"`) || arg.includes(`'${name}'`)))
      return true;
  }
  return false;
}

describe("camera events are applied to the camera store by one owner", () => {
  it("only useCameraEvents listens to camera-list events", () => {
    const listeners = Object.entries(srcModules)
      .filter(([, source]) => listensToCameraList(source))
      .map(([path]) => path)
      .sort();
    // Sanity: the owner itself must be detected, or the pattern went stale.
    expect(listeners).toContain(OWNER);
    const offenders = listeners.filter((path) => path !== OWNER);
    expect(
      offenders,
      "Do not handle camera-list events here. Each window mounts useCameraEvents " +
        "(src/hooks/use-camera-events.ts), which applies them to the shared camera store; " +
        "read the list from useCameraStore instead of keeping a second camera list.",
    ).toEqual([]);
  });
});
