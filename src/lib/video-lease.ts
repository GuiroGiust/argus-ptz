import { invoke, type Channel } from "@tauri-apps/api/core";
import { COMMANDS } from "./constants";

declare const videoLeaseBrand: unique symbol;

/** Opaque per-forwarder owner token minted by `start_video` (e.g. "vl-7"). */
export type VideoLease = string & { readonly [videoLeaseBrand]: true };

/** `stop_video` result (backend `StopVideoOutcome`, camelCase). */
export type StopVideoOutcome = "scheduled" | "alreadyPending" | "stale";

const STOP_OUTCOMES: ReadonlySet<string> = new Set<StopVideoOutcome>([
  "scheduled",
  "alreadyPending",
  "stale",
]);

export type VideoFrameChannel = Channel<ArrayBuffer | Uint8Array | number[]>;

/** Starts a camera's video, or subscribes to the session already open. Resolves to this caller's lease. */
export async function startVideoSession(
  cameraId: string,
  onFrame: VideoFrameChannel,
): Promise<VideoLease> {
  const lease: unknown = await invoke(COMMANDS.START_VIDEO, { cameraId, onFrame });
  if (typeof lease !== "string" || lease.length === 0) {
    throw new Error(`start_video returned no lease for ${cameraId}`);
  }
  return lease as VideoLease;
}

/** Releases only `lease`; "stale" means a newer owner (or no session) and is not an error. */
export async function stopVideoSession(
  cameraId: string,
  lease: VideoLease,
): Promise<StopVideoOutcome> {
  const outcome: unknown = await invoke(COMMANDS.STOP_VIDEO, { cameraId, lease });
  if (typeof outcome !== "string" || !STOP_OUTCOMES.has(outcome)) {
    throw new Error(`stop_video returned unexpected outcome for ${cameraId}: ${String(outcome)}`);
  }
  return outcome as StopVideoOutcome;
}
