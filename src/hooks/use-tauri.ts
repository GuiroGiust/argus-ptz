import { Channel, invoke } from "@tauri-apps/api/core";

import type { CameraSource, ControllerProfile, VendorProfile } from "../lib/constants";
import { getErrorMessage } from "../lib/error-message";

export { getErrorMessage };
import type { ResolutionInfo, WebcamDeviceInfo } from "../lib/frame-packet";
import {
  startVideoSession,
  stopVideoSession,
  type StopVideoOutcome,
  type VideoFrameChannel,
  type VideoLease,
} from "../lib/video-lease";

export function useTauri() {
  async function getCameras(): Promise<CameraSource[]> {
    return invoke("get_cameras");
  }

  async function getCamera(id: string): Promise<CameraSource> {
    return invoke("get_camera", { id });
  }

  async function addCamera(source: CameraSource): Promise<CameraSource> {
    return invoke("add_camera", { source });
  }

  async function updateCamera(source: CameraSource): Promise<void> {
    return invoke("update_camera", { source });
  }

  async function removeCamera(id: string): Promise<void> {
    return invoke("remove_camera", { id });
  }

  async function selectActiveCamera(id: string): Promise<void> {
    return invoke("select_active_camera", { id });
  }

  async function clearActiveCamera(): Promise<void> {
    return invoke("clear_active_camera");
  }

  async function getActiveCamera(): Promise<CameraSource | null> {
    return invoke("get_active_camera");
  }

  async function connectCamera(id: string): Promise<void> {
    return invoke("connect_camera", { id });
  }

  async function disconnectCamera(id: string): Promise<void> {
    return invoke("disconnect_camera", { id });
  }

  async function testControlConnection(
    settings: {
      protocol: string;
      ip_address: string;
      port: number;
      serial_port: string;
      default_pan_tilt_speed?: number;
      default_zoom_speed?: number;
      uvc_device_name?: string;
      uvc_device_index?: number;
    },
    uvc?: {
      device_index: number;
      device_name?: string;
      width?: number;
      height?: number;
      frame_rate?: number;
    } | null,
  ): Promise<string> {
    return invoke("test_control_connection", {
      settings,
      uvc: uvc ?? null,
    });
  }

  async function savePreset(
    cameraId: string,
    preset: {
      number: number;
      name: string;
      pan: number;
      tilt: number;
      zoom: number;
      focus: number;
      /** Optional; omit or nil UUID — backend assigns a new id when needed. */
      id?: string;
    },
  ): Promise<void> {
    // Never send `id: ""` — serde Uuid rejects empty string (invalid length: 0).
    // Nil UUID is the conventional "assign me" sentinel matching Rust Uuid::nil().
    const NIL_UUID = "00000000-0000-0000-0000-000000000000";
    return invoke("save_preset", {
      cameraId,
      preset: {
        id: preset.id && preset.id.length > 0 ? preset.id : NIL_UUID,
        number: preset.number,
        name: preset.name,
        pan: preset.pan,
        tilt: preset.tilt,
        zoom: preset.zoom,
        focus: preset.focus,
      },
    });
  }

  async function deletePreset(
    cameraId: string,
    presetNumber: number,
  ): Promise<void> {
    return invoke("delete_preset", { cameraId, presetNumber });
  }

  async function getLastPtzPose(
    cameraId?: string | null,
  ): Promise<{ pan: number; tilt: number; zoom: number } | null> {
    return invoke("get_last_ptz_pose", {
      cameraId: cameraId?.trim() ? cameraId : null,
    });
  }

  async function sendPtzOneShot(
    pan: number,
    tilt: number,
    zoom: number,
    speed: number,
  ): Promise<void> {
    return invoke("send_ptz_one_shot", { pan, tilt, zoom, speed });
  }

  /** Main Cameras Speed slider — base for controller + mouse pan/tilt & zoom. */
  async function setUiPtzSpeedScale(scale: number): Promise<void> {
    return invoke("set_ui_ptz_speed_scale", { scale });
  }

  async function getUiPtzSpeedScale(): Promise<number> {
    return invoke("get_ui_ptz_speed_scale");
  }

  /** When false, sticks / discrete camera actions are ignored (not Main Cameras / Remap open). */
  async function setPtzInputArmed(armed: boolean): Promise<void> {
    return invoke("set_ptz_input_armed", { armed });
  }

  /** Continuous mouse/keyboard axes via PTZ loop (speed from setUiPtzSpeedScale). */
  async function setManualPtzAxes(
    pan: number,
    tilt: number,
    zoom: number,
  ): Promise<void> {
    return invoke("set_manual_ptz_axes", { pan, tilt, zoom });
  }

  async function clearManualPtzAxes(): Promise<void> {
    return invoke("clear_manual_ptz_axes");
  }

  async function sendPtzStop(): Promise<void> {
    return invoke("send_ptz_stop");
  }

  /** Same action names as Controller Remap (`DEFAULT_ACTIONS`). */
  async function dispatchButtonAction(action: string): Promise<void> {
    return invoke("dispatch_button_action", { action });
  }

  async function recallPreset(
    cameraId: string,
    presetNumber: number,
  ): Promise<void> {
    return invoke("recall_preset", { cameraId, presetNumber });
  }

  async function applyPresetOffset(
    cameraId: string,
    pan: number,
    tilt: number,
    zoom: number,
  ): Promise<void> {
    return invoke("apply_preset_offset", { cameraId, pan, tilt, zoom });
  }

  async function setPresetOffsetFromCurrent(
    cameraId: string,
  ): Promise<[number, number, number]> {
    return invoke("set_preset_offset_from_current", { cameraId });
  }

  async function clearPresetOffset(cameraId: string): Promise<void> {
    return invoke("clear_preset_offset", { cameraId });
  }

  async function startPatrol(
    cameraId: string,
    steps: { preset_number: number; dwell_secs: number }[],
  ): Promise<void> {
    return invoke("start_patrol", { cameraId, steps });
  }

  async function stopPatrol(): Promise<void> {
    return invoke("stop_patrol");
  }

  async function isPatrolRunning(): Promise<boolean> {
    return invoke("is_patrol_running");
  }

  async function toggleLatencyMonitor(enabled?: boolean): Promise<boolean> {
    return invoke("toggle_latency_monitor", { enabled: enabled ?? null });
  }

  async function isLatencyMonitorRunning(): Promise<boolean> {
    return invoke("is_latency_monitor_running");
  }

  async function getObsSettings(): Promise<{
    enabled: boolean;
    host: string;
    port: number;
    password: string;
    scene_by_camera: Record<string, string>;
    controller_select_switches_obs_scene: boolean;
  }> {
    return invoke("get_obs_settings");
  }

  async function setObsSettings(settings: {
    enabled: boolean;
    host: string;
    port: number;
    password: string;
    scene_by_camera: Record<string, string>;
    controller_select_switches_obs_scene: boolean;
  }): Promise<void> {
    return invoke("set_obs_settings", { settings });
  }

  async function testObsConnection(): Promise<string> {
    return invoke("test_obs_connection");
  }

  async function saveControllerProfile(profile: ControllerProfile): Promise<void> {
    return invoke("save_controller_profile", { profile });
  }

  async function loadControllerProfile(name: string): Promise<ControllerProfile> {
    return invoke("load_controller_profile", { name });
  }

  async function listControllerProfiles(): Promise<string[]> {
    return invoke("list_controller_profiles");
  }

  async function hasVendorProfile(vidPid: string): Promise<boolean> {
    return invoke("has_vendor_profile", { vidPid });
  }

  async function loadVendorProfile(vidPid: string): Promise<VendorProfile> {
    return invoke("load_vendor_profile", { vidPid });
  }

  async function saveVendorProfile(vidPid: string, profile: VendorProfile): Promise<void> {
    return invoke("save_vendor_profile", { vidPid, profile });
  }

  async function listCommonAxisNames(): Promise<string[]> {
    return invoke("list_common_axis_names");
  }

  async function sendRawCommand(command: number[]): Promise<void> {
    return invoke("send_raw_command", { command });
  }

  async function exportCameras(): Promise<string> {
    return invoke("export_cameras");
  }

  async function importCameras(json: string): Promise<number> {
    return invoke("import_cameras", { json });
  }

  async function startVideo(
    cameraId: string,
    onFrame: VideoFrameChannel,
  ): Promise<VideoLease> {
    return startVideoSession(cameraId, onFrame);
  }

  async function stopVideo(
    cameraId: string,
    lease: VideoLease,
  ): Promise<StopVideoOutcome> {
    return stopVideoSession(cameraId, lease);
  }

  async function startVideoPreview(
    deviceIndex: number,
    width: number,
    height: number,
    frameRate: number,
    onFrame: Channel<ArrayBuffer | Uint8Array | number[]>,
    deviceName?: string,
  ): Promise<void> {
    return invoke("start_video_preview", {
      deviceIndex,
      deviceName: deviceName ?? null,
      width,
      height,
      frameRate,
      onFrame,
    });
  }

  async function stopVideoPreview(): Promise<void> {
    return invoke("stop_video_preview");
  }

  async function listWebcamDevices(): Promise<WebcamDeviceInfo[]> {
    return invoke("list_webcam_devices");
  }

  async function listSerialPorts(): Promise<{ name: string; port_type: string }[]> {
    return invoke("list_serial_ports");
  }

  async function getWebcamResolutions(deviceIndex: number): Promise<ResolutionInfo[]> {
    return invoke("get_webcam_resolutions", { index: deviceIndex });
  }

  async function setCameraDesiredResolution(cameraId: string, width: number, height: number): Promise<void> {
    return invoke("set_camera_desired_resolution", { cameraId, width, height });
  }

  async function setCameraCaptureMode(cameraId: string, mode: "Live" | "Thumbnail"): Promise<void> {
    return invoke("set_camera_capture_mode", { cameraId, mode });
  }

  async function getHotkeyBindings(): Promise<Record<string, { ctrl: boolean; alt: boolean; shift: boolean; key: string }>> {
    return invoke("get_hotkey_bindings");
  }

  async function setHotkeyBinding(
    action: string,
    chord: { ctrl: boolean; alt: boolean; shift: boolean; key: string },
  ): Promise<{ bindings: Record<string, { ctrl: boolean; alt: boolean; shift: boolean; key: string }>; replaced_action: string | null }> {
    return invoke("set_hotkey_binding", { action, chord });
  }

  async function clearHotkeyBinding(
    action: string,
  ): Promise<Record<string, { ctrl: boolean; alt: boolean; shift: boolean; key: string }>> {
    return invoke("clear_hotkey_binding", { action });
  }

  async function resetHotkeyDefaults(): Promise<
    Record<string, { ctrl: boolean; alt: boolean; shift: boolean; key: string }>
  > {
    return invoke("reset_hotkey_defaults");
  }

  return {
    getCameras,
    getCamera,
    addCamera,
    updateCamera,
    removeCamera,
    selectActiveCamera,
    clearActiveCamera,
    getActiveCamera,
    connectCamera,
    disconnectCamera,
    testControlConnection,
    savePreset,
    deletePreset,
    getLastPtzPose,
    sendPtzOneShot,
    setUiPtzSpeedScale,
    getUiPtzSpeedScale,
    setPtzInputArmed,
    setManualPtzAxes,
    clearManualPtzAxes,
    sendPtzStop,
    dispatchButtonAction,
    recallPreset,
    applyPresetOffset,
    setPresetOffsetFromCurrent,
    clearPresetOffset,
    startPatrol,
    stopPatrol,
    isPatrolRunning,
    toggleLatencyMonitor,
    isLatencyMonitorRunning,
    getObsSettings,
    setObsSettings,
    testObsConnection,
    sendRawCommand,
    exportCameras,
    importCameras,
    saveControllerProfile,
    loadControllerProfile,
    listControllerProfiles,
    hasVendorProfile,
    loadVendorProfile,
    saveVendorProfile,
    listCommonAxisNames,
    getErrorMessage,
    startVideo,
    stopVideo,
    startVideoPreview,
    stopVideoPreview,
    listWebcamDevices,
    listSerialPorts,
    getWebcamResolutions,
    setCameraDesiredResolution,
    setCameraCaptureMode,
    getHotkeyBindings,
    setHotkeyBinding,
    clearHotkeyBinding,
    resetHotkeyDefaults,
  };
}
