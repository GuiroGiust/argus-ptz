import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { useTauri } from "../../hooks/use-tauri";
import { isStillOn, selectionToken, useCameraStore } from "../../stores/camera-store";
import { useControllerStore } from "../../stores/controller-store";
import { useHotkeyStore } from "../../stores/hotkey-store";
import { useUiStore } from "../../stores/ui-store";
import { CAMERA_CONTROL_ACTION_GROUPS, EVENTS } from "../../lib/constants";
import { effectiveSpeedMultiplierForAxis } from "../../lib/speed-multiplier";
import { useTauriEvent } from "../../hooks/use-tauri-event";
import { JoystickPreview } from "./joystick-preview";
import { PresetGrid } from "./preset-grid";
import {
  createAxisIpcThrottle,
  type AxisIpcThrottle,
} from "./axis-ipc-throttle";
import { CameraDisconnectButton } from "../camera/camera-disconnect-button";

interface LivePose {
  pan: number;
  tilt: number;
  zoom: number;
}

/** Skip a pose write when pan, tilt, and zoom each changed by less than this. */
const POSE_EPSILON = 1e-6;

function posesClose(a: LivePose, b: LivePose): boolean {
  return (
    Math.abs(a.pan - b.pan) < POSE_EPSILON &&
    Math.abs(a.tilt - b.tilt) < POSE_EPSILON &&
    Math.abs(a.zoom - b.zoom) < POSE_EPSILON
  );
}

/** Fallback dead zone when profile DZ is not available on this panel. */
const SPEED_AXIS_DEAD_ZONE = 0.05;

/** Compact PTZ action chip labels (full `action` still used for dispatch / title). */
function actionChipLabel(action: string): string {
  const map: Record<string, string> = {
    "Auto Focus": "AF",
    "Focus Near": "Near",
    "Focus Far": "Far",
    "Auto Exposure": "AE",
    "Exposure Up": "Exp+",
    "Exposure Down": "Exp−",
    "White Balance One Shot": "AWB",
    "White Balance 3200K": "3200K",
    "White Balance 4300K": "4300K",
    "White Balance 5600K": "5600K",
    "White Balance 6500K": "6500K",
    "AI Mode Off": "AI Off",
    "AI Mode Normal Tracking": "Track",
    "AI Mode Upper Body": "Upper",
    "AI Mode Group": "Group",
    "Tracking Mode Headroom": "Headrm",
    "Tracking Mode Standard": "Std",
    "Tracking Mode Motion": "Motion",
    "AI Lock On": "Lock",
    "AI Lock Off": "Unlock",
    "Reset Camera Position": "Reset",
    "Default Speed Up": "Spd+",
    "Default Speed Down": "Spd−",
    "Zoom Speed Up": "Z.Spd+",
    "Zoom Speed Down": "Z.Spd−",
  };
  return map[action] ?? action;
}

function lookupRest(rests: Record<string, number>, axisName: string): number | null {
  if (!axisName) return null;
  if (typeof rests[axisName] === "number") return rests[axisName];
  const want = axisName.trim().replace(/\s+/g, "_").toLowerCase();
  for (const [k, v] of Object.entries(rests)) {
    if (k.trim().replace(/\s+/g, "_").toLowerCase() === want) return v;
  }
  return null;
}

interface PtzControlPanelProps {
  /** Docked under PiP hero: tighter padding so it never eats the feed. */
  compact?: boolean;
}

export function PtzControlPanel({ compact = false }: PtzControlPanelProps) {
  const activeCameraId = useCameraStore((s) => s.activeCameraId);
  const activeCamera = useCameraStore((s) =>
    s.cameras.find((c) => c.id === s.activeCameraId),
  );
  const storeError = useCameraStore((s) => s.error);
  const activeProfileId = useControllerStore((s) => s.activeProfileId);
  const axisValues = useControllerStore((s) => s.axisValues);
  const vendorAxisRests = useControllerStore((s) => s.vendorAxisRests);
  const speedAxisNames = useControllerStore((s) => s.speedAxisNames);
  const lastCommand = useControllerStore((s) => s.lastCommand);
  const lastButtons = useControllerStore((s) => s.lastButtons);
  const splitPct = useUiStore((s) => s.ptzPanelSplitPct);
  const setSplitPct = useUiStore((s) => s.setPtzPanelSplitPct);
  const sensitivity = useUiStore((s) => s.ptzSpeedScale);
  const setPtzSpeedScale = useUiStore((s) => s.setPtzSpeedScale);
  const keyboardHoldAxes = useHotkeyStore((s) => s.holdAxes);
  const {
    setManualPtzAxes,
    clearManualPtzAxes,
    setUiPtzSpeedScale,
    sendPtzStop,
    getLastPtzPose,
    dispatchButtonAction,
    getErrorMessage,
  } = useMemo(() => useTauri(), []);

  const [mousePanTilt, setMousePanTilt] = useState({ pan: 0, tilt: 0 });
  const [mouseZoom, setMouseZoom] = useState(0);
  const [mouseActive, setMouseActive] = useState(false);
  const [ptzError, setPtzError] = useState<string | null>(null);

  // The panel stays mounted across camera switches; drop the previous camera's error.
  useEffect(() => {
    setPtzError(null);
  }, [activeCameraId]);
  const [livePose, setLivePose] = useState<LivePose | null>(null);
  const livePoseRef = useRef<LivePose | null>(null);
  const splitRowRef = useRef<HTMLDivElement>(null);
  const draggingSplit = useRef(false);
  const splitDragEndRef = useRef<(() => void) | null>(null);
  const mouseAxesRef = useRef({ pan: 0, tilt: 0, zoom: 0 });
  /** Bumped on every clear, so a set reply can tell its drag already ended. */
  const holdGenRef = useRef(0);
  /** holdGenRef value at the latest set, so a late reply skips the re-clear once a new drag began. */
  const lastSendGenRef = useRef(0);

  const controlProtocol = activeCamera?.control?.protocol;
  /** Hide joystick when no active camera or control protocol is None (video-only). */
  const canPtz =
    !!activeCameraId &&
    !!activeCamera &&
    controlProtocol !== "None" &&
    controlProtocol != null &&
    controlProtocol !== "Unknown";

  // Mouse drag > keyboard hold (EPIC-008) > controller HID for stick visualization.
  const uiOverrideActive = mouseActive || !!keyboardHoldAxes;
  const pan = mouseActive
    ? mousePanTilt.pan
    : keyboardHoldAxes
      ? keyboardHoldAxes.pan
      : axisValues.pan;
  const tilt = mouseActive
    ? mousePanTilt.tilt
    : keyboardHoldAxes
      ? keyboardHoldAxes.tilt
      : axisValues.tilt;
  const zoom = mouseActive
    ? mouseZoom
    : keyboardHoldAxes
      ? keyboardHoldAxes.zoom
      : axisValues.zoom;

  // Speed bars: Speed slider is the base; controller speed axes only override when pressed.
  const panTiltSpeed = uiOverrideActive
    ? sensitivity
    : effectiveSpeedMultiplierForAxis(
        axisValues.pan_speed,
        SPEED_AXIS_DEAD_ZONE,
        speedAxisNames.panTilt || "lt",
        lookupRest(vendorAxisRests, speedAxisNames.panTilt),
        sensitivity,
      );
  const zoomSpeed = uiOverrideActive
    ? sensitivity
    : effectiveSpeedMultiplierForAxis(
        axisValues.zoom_speed,
        SPEED_AXIS_DEAD_ZONE,
        speedAxisNames.zoom || "rt",
        lookupRest(vendorAxisRests, speedAxisNames.zoom),
        sensitivity,
      );

  // Push Speed slider to backend so controller loop uses the same base.
  const handleSensitivityChange = useCallback(
    (v: number) => {
      const scale = Math.max(0.05, Math.min(1, v));
      setPtzSpeedScale(scale);
      void setUiPtzSpeedScale(scale).catch(() => {});
    },
    [setPtzSpeedScale, setUiPtzSpeedScale],
  );

  // Persist → backend on mount; keep in sync with controller Spd± actions.
  useEffect(() => {
    void setUiPtzSpeedScale(sensitivity).catch(() => {});
  }, [sensitivity, setUiPtzSpeedScale]);

  useTauriEvent<number>(EVENTS.UI_PTZ_SPEED_CHANGED, (scale) => {
    if (typeof scale !== "number" || Number.isNaN(scale)) return;
    setPtzSpeedScale(scale);
  });

  /** Drive axes via continuous PTZ loop (speed = Speed slider or controller override). */
  const sendCommand = useCallback(
    (p: number, t: number, z: number) => {
      if (!canPtz) return;
      setPtzError(null);
      mouseAxesRef.current = { pan: p, tilt: t, zoom: z };
      const startedOn = selectionToken(useCameraStore.getState());
      const gen = holdGenRef.current;
      lastSendGenRef.current = gen;
      void setManualPtzAxes(p, t, z).then(
        () => {
          // The set may have reached the backend after the release's clear:
          // clear again so the camera does not keep moving.
          if (gen !== holdGenRef.current && lastSendGenRef.current !== holdGenRef.current) {
            void clearManualPtzAxes().catch(() => {});
          }
        },
        (err) => {
          if (!isStillOn(useCameraStore.getState(), startedOn)) return;
          setPtzError(getErrorMessage(err));
        },
      );
    },
    [canPtz, setManualPtzAxes, clearManualPtzAxes, getErrorMessage],
  );

  /** Latest sendCommand so the once-created throttle always calls the current one. */
  const sendRef = useRef(sendCommand);
  sendRef.current = sendCommand;

  const axisIpcThrottleRef = useRef<AxisIpcThrottle | null>(null);
  if (axisIpcThrottleRef.current === null) {
    axisIpcThrottleRef.current = createAxisIpcThrottle({
      intervalMs: 50,
      send: (axes) => sendRef.current(axes.pan, axes.tilt, axes.zoom),
    });
  }

  const stopCommand = useCallback(() => {
    axisIpcThrottleRef.current?.cancel();
    setMousePanTilt({ pan: 0, tilt: 0 });
    setMouseZoom(0);
    setMouseActive(false);
    mouseAxesRef.current = { pan: 0, tilt: 0, zoom: 0 };
    // Always drop the override. A None/Unknown/removed camera must not leave
    // stale axes armed; the head stop is only valid while this camera can PTZ.
    holdGenRef.current += 1;
    void clearManualPtzAxes().catch(() => {});
    if (!canPtz) return;
    const startedOn = selectionToken(useCameraStore.getState());
    void sendPtzStop().catch((err) => {
      if (!isStillOn(useCameraStore.getState(), startedOn)) return;
      setPtzError(getErrorMessage(err));
    });
  }, [canPtz, clearManualPtzAxes, sendPtzStop, getErrorMessage]);

  /** Same exact action strings as Controller Remap → HID / OBSBOT OSC. */
  const fireCameraAction = useCallback(
    (action: string) => {
      if (!canPtz) return;
      setPtzError(null);
      const startedOn = selectionToken(useCameraStore.getState());
      void dispatchButtonAction(action).catch((err) => {
        if (!isStillOn(useCameraStore.getState(), startedOn)) return;
        setPtzError(getErrorMessage(err));
      });
    },
    [canPtz, dispatchButtonAction, getErrorMessage],
  );

  // Mouse drag: update UI every frame; throttle IPC to ~controller loop rate (50–60ms).
  const handleJoystickMove = useCallback(
    (p: number, t: number) => {
      if (!canPtz) return;
      setMouseActive(true);
      setMousePanTilt({ pan: p, tilt: t });
      const z = mouseAxesRef.current.zoom;
      mouseAxesRef.current = { pan: p, tilt: t, zoom: z };
      axisIpcThrottleRef.current?.schedule({ pan: p, tilt: t, zoom: z });
    },
    [canPtz],
  );

  const handleZoom = useCallback(
    (value: number) => {
      if (!canPtz) return;
      setMouseActive(true);
      setMouseZoom(value);
      const { pan: p, tilt: t } = mouseAxesRef.current;
      mouseAxesRef.current = { pan: p, tilt: t, zoom: value };
      axisIpcThrottleRef.current?.schedule({ pan: p, tilt: t, zoom: value });
    },
    [canPtz],
  );

  // Joystick unmounts with `canPtz`, so pointerup never reaches stopCommand
  // when the active camera loses PTZ mid-drag. Clear the override immediately.
  useEffect(() => {
    if (canPtz || !mouseActive) return;
    stopCommand();
  }, [canPtz, mouseActive, stopCommand]);

  // On unmount, clear mouse override so HID takes over.
  // Keyboard holds are cleared by app-level `useHotkeys` on blur/unmount.
  useEffect(() => {
    return () => {
      axisIpcThrottleRef.current?.cancel();
      splitDragEndRef.current?.();
      holdGenRef.current += 1;
      void clearManualPtzAxes().catch(() => {});
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount only
  }, []);

  // Poll software-tracked camera pose (absolute coords used by presets).
  // Skip hidden windows and unchanged poses so an idle panel does not re-render.
  useEffect(() => {
    if (!canPtz || !activeCameraId) {
      if (livePoseRef.current !== null) {
        livePoseRef.current = null;
        setLivePose(null);
      }
      return;
    }
    let cancelled = false;
    const publish = (pose: LivePose | null) => {
      if (cancelled) return;
      const prev = livePoseRef.current;
      if (!pose) {
        if (prev === null) return;
        livePoseRef.current = null;
        setLivePose(null);
        return;
      }
      if (prev && posesClose(prev, pose)) return;
      livePoseRef.current = pose;
      setLivePose(pose);
    };
    const tick = async () => {
      if (cancelled || document.visibilityState === "hidden") return;
      try {
        publish(await getLastPtzPose(activeCameraId));
      } catch {
        /* ignore transient IPC errors */
      }
    };
    void tick();
    const id = window.setInterval(() => void tick(), 200);
    return () => {
      cancelled = true;
      window.clearInterval(id);
    };
  }, [canPtz, activeCameraId, getLastPtzPose]);

  const onSplitPointerDown = useCallback(
    (e: React.PointerEvent) => {
      e.preventDefault();
      splitDragEndRef.current?.();
      draggingSplit.current = true;
      (e.target as HTMLElement).setPointerCapture?.(e.pointerId);
      const onMove = (ev: PointerEvent) => {
        if (!draggingSplit.current || !splitRowRef.current) return;
        const rect = splitRowRef.current.getBoundingClientRect();
        if (rect.width <= 0) return;
        // splitPct = joystick column width (right side).
        const leftPct = ((ev.clientX - rect.left) / rect.width) * 100;
        setSplitPct(100 - leftPct);
      };
      const end = () => {
        draggingSplit.current = false;
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", end);
        window.removeEventListener("pointercancel", end);
        if (splitDragEndRef.current === end) splitDragEndRef.current = null;
      };
      splitDragEndRef.current = end;
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", end);
      window.addEventListener("pointercancel", end);
    },
    [setSplitPct],
  );

  /** Same visual as the existing resize gutter (1px line + hit target). */
  const columnSeparator = (
    resize: boolean,
    ariaLabel: string,
  ) => (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={ariaLabel}
      title={resize ? "Drag to resize" : undefined}
      onPointerDown={resize ? onSplitPointerDown : undefined}
      className={`group relative w-2 shrink-0 flex items-stretch justify-center touch-none select-none ${
        resize ? "cursor-col-resize" : ""
      }`}
    >
      <div className="w-px bg-border group-hover:bg-accent group-active:bg-accent transition-colors my-1" />
      <div className="absolute inset-y-0 -left-1 -right-1" />
    </div>
  );

  const statusDot =
    activeCamera?.status === "Connected" || activeCamera?.status === "Streaming"
      ? "bg-green-500"
      : activeCamera?.status === "Connecting"
        ? "bg-yellow-500"
        : activeCamera?.status === "Error"
          ? "bg-red-500"
          : "bg-content-secondary";

  const header = (
    <div className="flex items-center gap-2 min-w-0 w-full shrink-0">
      <div className={`h-2 w-2 rounded-full shrink-0 ${statusDot}`} />
      <span className={`text-content-secondary truncate ${compact ? "text-xs" : "text-sm"}`}>
        {activeCamera ? activeCamera.source_name : "No camera selected"}
      </span>
      {activeCamera && (
        <span className="text-[10px] text-content-secondary/50 shrink-0">
          · {activeCamera.status}
          {!canPtz && activeCameraId ? " · No PTZ" : ""}
        </span>
      )}
      <span className="ml-auto shrink-0">
        <CameraDisconnectButton />
      </span>
      {activeProfileId && canPtz && (
        <span className="text-[10px] text-content-secondary/60 shrink-0 truncate max-w-[35%]">
          ({activeProfileId})
        </span>
      )}
    </div>
  );

  const errorLine =
    ptzError || storeError ? (
      <p
        className="text-[10px] text-red-400 truncate max-w-full shrink-0"
        title={ptzError ?? storeError ?? ""}
      >
        {ptzError ?? storeError}
      </p>
    ) : null;

  const joystickCol = canPtz ? (
    <div
      className={`flex flex-col items-center min-w-0 min-h-0 ${
        compact ? "gap-1 py-0.5" : "gap-2 py-1"
      }`}
    >
      <JoystickPreview
        pan={pan}
        tilt={tilt}
        zoom={zoom}
        panTiltSpeed={panTiltSpeed}
        zoomSpeed={zoomSpeed}
        onMove={handleJoystickMove}
        onRelease={stopCommand}
        onZoom={handleZoom}
        sensitivity={sensitivity}
        onSensitivityChange={handleSensitivityChange}
        disabled={!canPtz}
        size={compact ? 120 : 160}
      />
      {/* Absolute pose (preset coords) — not stick velocity */}
      <div
        className={`flex flex-col items-center gap-0.5 text-content-secondary font-mono ${
          compact ? "text-[9px]" : "text-[10px]"
        }`}
      >
        <div className="flex flex-wrap justify-center gap-x-2 gap-y-0">
          <span>
            P{" "}
            <span className="text-accent-light">
              {livePose ? livePose.pan.toFixed(3) : "—"}
            </span>
          </span>
          <span>
            T{" "}
            <span className="text-accent-light">
              {livePose ? livePose.tilt.toFixed(3) : "—"}
            </span>
          </span>
          <span>
            Z{" "}
            <span className="text-accent-light">
              {livePose ? livePose.zoom.toFixed(3) : "—"}
            </span>
          </span>
        </div>
        <div className="flex flex-wrap justify-center gap-x-2 text-content-secondary/60">
          <span>
            stick{" "}
            <span className="text-content-secondary">
              {pan.toFixed(2)}/{tilt.toFixed(2)}
            </span>
          </span>
          <span>
            mult <span className="text-content-secondary">{panTiltSpeed.toFixed(2)}</span>
          </span>
        </div>
        {/* Camera base speeds (Spd± / Z.Spd±) — hide in compact unless non-default */}
        {(() => {
          const pt = activeCamera?.control?.default_pan_tilt_speed ?? 0.3;
          const z = activeCamera?.control?.default_zoom_speed ?? 0.5;
          const nonDefault = Math.abs(pt - 0.3) > 0.001 || Math.abs(z - 0.5) > 0.001;
          if (compact && !nonDefault) return null;
          return (
            <div
              className="flex flex-wrap justify-center gap-x-2 text-content-secondary/70"
              title="Camera defaults · Spd± / Z.Spd±"
            >
              <span>
                PT <span className="text-accent-light/90">{pt.toFixed(2)}</span>
              </span>
              <span>
                Z <span className="text-accent-light/90">{z.toFixed(2)}</span>
              </span>
            </div>
          );
        })()}
        {/* Same feedback as Controller Remap — last resolved mapping command */}
        <div
          className={`w-full max-w-[14rem] mt-0.5 text-center truncate ${
            compact ? "text-[9px]" : "text-[10px]"
          }`}
          title={
            lastCommand
              ? `Last Command: ${lastCommand}${lastButtons ? ` · buttons ${lastButtons}` : ""}`
              : lastButtons
                ? `Buttons: ${lastButtons}`
                : "Last Command: —"
          }
        >
          <span className="text-content-secondary/70">Cmd </span>
          <span className="font-mono text-accent font-semibold">
            {lastCommand || "—"}
          </span>
        </div>
      </div>
    </div>
  ) : null;

  /**
   * Between presets and joystick: category columns side-by-side,
   * each category’s commands stacked vertically.
   */
  const commandsCol = (
    <div
      className={`flex flex-col min-h-0 h-full w-full ${
        compact ? "gap-0.5 px-0.5 py-0.5" : "gap-1 px-1 py-1"
      }`}
      title="Camera commands (same names as Controller Remap / OBSBOT OSC)"
      aria-label="Camera control commands"
    >
      <span
        className={`shrink-0 text-content-secondary/70 font-semibold uppercase tracking-wider ${
          compact ? "text-[8px]" : "text-[9px]"
        }`}
      >
        Commands
      </span>
      <div
        className={`flex flex-row flex-1 min-h-0 min-w-0 items-start overflow-x-auto overflow-y-auto scrollbar-thin ${
          compact ? "gap-1.5" : "gap-2"
        }`}
      >
        {CAMERA_CONTROL_ACTION_GROUPS.map((group) => (
          <div
            key={group.label}
            className={`flex flex-col gap-0.5 shrink-0 ${
              compact ? "min-w-[3.25rem]" : "min-w-[3.75rem]"
            }`}
          >
            <span
              className={`text-content-secondary/70 font-medium uppercase tracking-wide text-center border-b border-border/50 pb-0.5 mb-0.5 ${
                compact ? "text-[7px] leading-none" : "text-[8px] leading-none"
              }`}
            >
              {group.label}
            </span>
            <div className="flex flex-col gap-0.5">
              {group.actions.map((action) => (
                <button
                  key={action}
                  type="button"
                  onClick={() => fireCameraAction(action)}
                  title={action}
                  className={`w-full rounded border border-border bg-surface-secondary text-content-primary hover:border-accent hover:text-accent transition-colors leading-tight whitespace-nowrap ${
                    compact
                      ? "px-1 py-0.5 text-[8px]"
                      : "px-1.5 py-0.5 text-[9px]"
                  }`}
                >
                  {actionChipLabel(action)}
                </button>
              ))}
            </div>
          </div>
        ))}
      </div>
    </div>
  );

  return (
    <div
      className={`flex flex-col w-full min-w-0 ${
        canPtz ? "min-h-0" : ""
      } ${compact ? "h-full gap-1 p-1.5 sm:p-2" : "h-full min-h-0 gap-2 p-3"}`}
    >
      {header}
      {errorLine}

      {canPtz ? (
        <div
          ref={splitRowRef}
          className="flex flex-1 min-h-0 min-w-0 w-full items-stretch overflow-hidden"
        >
          {/* Presets — left (grid pins add form; list scrolls) */}
          <div className="min-w-0 min-h-0 flex-1 flex flex-col overflow-hidden">
            <PresetGrid compact={compact} fillHeight />
          </div>

          {columnSeparator(false, "Presets and commands")}

          {/* Commands — middle */}
          <div className="shrink-0 min-h-0 max-w-[48%] flex flex-col self-stretch overflow-hidden">
            {commandsCol}
          </div>

          {columnSeparator(true, "Resize joystick column")}

          {/* Joystick — right */}
          <div
            className="min-w-0 min-h-0 overflow-y-auto overflow-x-hidden scrollbar-thin shrink-0"
            style={{ width: `${splitPct}%`, maxWidth: "70%" }}
          >
            {joystickCol}
          </div>
        </div>
      ) : (
        <p className="text-[10px] text-content-secondary/70 shrink-0">
          {!activeCameraId
            ? "Select a camera to control."
            : "This camera has no PTZ control — joystick and presets are hidden."}
        </p>
      )}
    </div>
  );
}
