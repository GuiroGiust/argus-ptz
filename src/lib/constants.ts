// ── Enums ──

export type CameraProtocol =
  | "ViscaUdp"
  | "ViscaSerial"
  | "ObsbotOsc"
  | "Uvc"
  | "Ndi"
  | "Rtmp"
  | "None"
  | "Unknown";

export type CameraConnectionStatus =
  | "Disconnected"
  | "Connecting"
  | "Connected"
  | "Streaming"
  | "Error";

export type CurveType = "Linear" | "Exponential" | "Bezier";

// ── Core Interfaces ──

export interface CameraSource {
  id: string;
  source_name: string;
  video: VideoConnectionSettings;
  control: ControlConnectionSettings;
  uvc: UvcSettings;
  presets: CameraPreset[];
  preset_offset: [number, number, number];
  status: CameraConnectionStatus;
  is_active: boolean;
}

export interface CameraPreset {
  id: string;
  number: number;
  name: string;
  pan: number;
  tilt: number;
  zoom: number;
  focus: number;
}

export interface VideoConnectionSettings {
  protocol: string;
  source_name: string;
  url: string;
}

export interface ControlConnectionSettings {
  protocol: CameraProtocol;
  ip_address: string;
  port: number;
  serial_port: string;
  default_pan_tilt_speed: number;
  default_zoom_speed: number;
  /** When protocol is Uvc: preferred USB friendly name (mirrors UvcSettings.device_name). */
  uvc_device_name?: string;
  /** When protocol is Uvc: fallback enumeration index. */
  uvc_device_index?: number;
}

export interface UvcSettings {
  /** Hint only — USB enumeration order can change. */
  device_index: number;
  /** Stable identity: OS / driver human name (matched on open). */
  device_name?: string;
  width: number;
  height: number;
  frame_rate: number;
}

export interface ControllerProfile {
  name: string;
  controller_id: string;
  mappings: ButtonMapping[];
  pan_curve: CurveType;
  tilt_curve: CurveType;
  zoom_curve: CurveType;
  pan_bezier: BezierParams;
  tilt_bezier: BezierParams;
  zoom_bezier: BezierParams;
  pan_axis: string;
  tilt_axis: string;
  zoom_axis: string;
  pan_tilt_speed_axis: string;
  zoom_speed_axis: string;
  invert_pan: boolean;
  invert_tilt: boolean;
  invert_zoom: boolean;
  pan_dead_zone: number;
  tilt_dead_zone: number;
  zoom_dead_zone: number;
  pan_tilt_speed_dead_zone: number;
  pan_tilt_speed_curve: CurveType;
  pan_tilt_speed_bezier: BezierParams;
  zoom_speed_dead_zone: number;
  zoom_speed_curve: CurveType;
  zoom_speed_bezier: BezierParams;
}

export interface ButtonMapping {
  action: string;
  primary_button: string;
  secondary_button: string | null;
}

export interface BezierParams {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

export interface JoystickValues {
  pan: number;
  tilt: number;
  pan_speed: number;
  zoom: number;
  zoom_speed: number;
  left_x: number;
  left_y: number;
  right_x: number;
  right_y: number;
  z_axis: number;
  /** All named axes from the last poll (lt, rt, vendor names, …). */
  named_axes?: Record<string, number>;
}

export interface DiscoveredDevice {
  id: string;
  name: string;
  protocol: CameraProtocol;
  address: string;
  port: number | null;
}

export interface AxisDetail {
  name: string;
  usage_page: number;
  usage: number;
  link_collection: number;
  report_id: number;
  logical_min: number;
  logical_max: number;
  bit_size: number;
  byte_offset: number;
  hat_direction?: number;
}

export interface ControllerInfo {
  display_name: string;
  id: string;
  controller_type: string;
  available_axes: string[];
  button_count: number;
  axes: AxisDetail[];
  has_vendor_profile: boolean;
  button_byte_offsets: number[];
}

export interface VideoSourceConfig {
  protocol: string;
  source_name: string;
  url: string;
}

export interface AppErrorDto {
  code: string;
  message: string;
  detail: string | null;
}

// ── Layer 1: HID Vendor Profile Types ──

export interface RawReportPayload {
  controller_id: string;
  report_id: number;
  bytes: number[];
  deltas: ByteDelta[];
}

export interface ByteDelta {
  offset: number;
  is_active: boolean;
}

export type DpadEncoding = "hat" | "bitfield";
export type MappingType = "axis" | "button" | "dpad";

export interface VendorAxisDef {
  offset: number;
  logical_min: number;
  logical_max: number;
  mapping_type: MappingType;
  inverted: boolean;
  bit_index?: number;
  bit_size?: number;
  /** Normalized idle rest [-1, 1]; omitted until Idle Calibration / Capture rest. */
  rest?: number | null;
}

export interface VendorDpadDef {
  offset: number;
  bit_index: number;
  logical_min: number;
  logical_max: number;
  inverted: boolean;
  encoding?: DpadEncoding;
  direction_bits?: Record<string, number>;
}

export interface VendorProfile {
  name: string;
  report_id: number;
  axes: Record<string, VendorAxisDef>;
  dpads?: Record<string, VendorDpadDef>;
}

// ── Tauri IPC Command Names ──

export const COMMANDS = {
  GET_CAMERAS: "get_cameras",
  ADD_CAMERA: "add_camera",
  UPDATE_CAMERA: "update_camera",
  REMOVE_CAMERA: "remove_camera",
  CONNECT_CAMERA: "connect_camera",
  DISCONNECT_CAMERA: "disconnect_camera",
  SELECT_ACTIVE_CAMERA: "select_active_camera",
  SEND_PTZ_ONE_SHOT: "send_ptz_one_shot",
  GET_LAST_PTZ_POSE: "get_last_ptz_pose",
  DISPATCH_BUTTON_ACTION: "dispatch_button_action",
  START_PTZ_CONTROL: "start_ptz_control",
  STOP_PTZ_CONTROL: "stop_ptz_control",
  SAVE_PRESET: "save_preset",
  RECALL_PRESET: "recall_preset",
  DELETE_PRESET: "delete_preset",
  APPLY_PRESET_OFFSET: "apply_preset_offset",
  SET_PRESET_OFFSET_FROM_CURRENT: "set_preset_offset_from_current",
  CLEAR_PRESET_OFFSET: "clear_preset_offset",
  SAVE_PRESET_V2: "save_preset_v2",
  START_DISCOVERY: "start_discovery",
  STOP_DISCOVERY: "stop_discovery",
  LIST_SERIAL_PORTS: "list_serial_ports",
  NOTIFY_FRONTEND_READY: "notify_frontend_ready",
  GET_STARTUP_MS: "get_startup_ms",
  LIST_CONTROLLERS: "list_controllers",
  LIST_CONTROLLER_PROFILES: "list_controller_profiles",
  LOAD_CONTROLLER_PROFILE: "load_controller_profile",
  SAVE_CONTROLLER_PROFILE: "save_controller_profile",
  EVALUATE_CURVE: "evaluate_curve",
  START_VIDEO: "start_video",
  STOP_VIDEO: "stop_video",
  LIST_WEBCAM_DEVICES: "list_webcam_devices",
  GET_WEBCAM_RESOLUTIONS: "get_webcam_resolutions",
  SET_CAMERA_DESIRED_RESOLUTION: "set_camera_desired_resolution",
  SET_CAMERA_CAPTURE_MODE: "set_camera_capture_mode",
  START_PATROL: "start_patrol",
  STOP_PATROL: "stop_patrol",
  IS_PATROL_RUNNING: "is_patrol_running",
  TOGGLE_LATENCY_MONITOR: "toggle_latency_monitor",
  IS_LATENCY_MONITOR_RUNNING: "is_latency_monitor_running",
  GET_OBS_SETTINGS: "get_obs_settings",
  SET_OBS_SETTINGS: "set_obs_settings",
  TEST_OBS_CONNECTION: "test_obs_connection",
  IMPORT_CAMERAS: "import_cameras",
  EXPORT_CAMERAS: "export_cameras",
  OPEN_PROFILES_FOLDER: "open_profiles_folder",
  HAS_VENDOR_PROFILE: "has_vendor_profile",
  LOAD_VENDOR_PROFILE: "load_vendor_profile",
  SAVE_VENDOR_PROFILE: "save_vendor_profile",
  LIST_COMMON_AXIS_NAMES: "list_common_axis_names",
  SET_ACTIVE_PROFILE: "set_active_profile",
  CLEAR_ACTIVE_PROFILE: "clear_active_profile",
  GET_HOTKEY_BINDINGS: "get_hotkey_bindings",
  SET_HOTKEY_BINDING: "set_hotkey_binding",
  CLEAR_HOTKEY_BINDING: "clear_hotkey_binding",
  RESET_HOTKEY_DEFAULTS: "reset_hotkey_defaults",
} as const;

// ── Tauri IPC Event Names ──

export const EVENTS = {
  CAMERA_ADDED: "camera-added",
  CAMERA_REMOVED: "camera-removed",
  CAMERA_UPDATED: "camera-updated",
  CAMERA_SELECTED: "camera-selected",
  CAMERA_DESELECTED: "camera-deselected",
  CAMERA_PERSIST_FAILED: "camera-persist-failed",
  CAMERA_PERSIST_RECOVERED: "camera-persist-recovered",
  CAMERA_STATUS_CHANGED: "camera-status-changed",
  CONTROLLER_LIST_CHANGED: "controller-list-changed",
  CONTROLLER_AXIS_CHANGED: "controller-axis-changed",
  CONTROLLER_BUTTON_PRESSED: "controller-button-pressed",
  /** Full pressed-button set (UPPERCASE names), emitted whenever the set changes. */
  CONTROLLER_BUTTONS_CHANGED: "controller-buttons-changed",
  CONTROLLER_DISCONNECTED: "controller-disconnected",
  DEVICE_DISCOVERED: "device-discovered",
  DEVICE_REMOVED: "device-removed",
  DISCOVERY_STOPPED: "discovery-stopped",
  VIDEO_ERROR: "video-error",
  LATENCY_SAMPLE: "latency-sample",
  PATROL_PROGRESS: "patrol-progress",
  CONTROLLER_RAW_REPORT: "controller-raw-report",
  ACTIVE_PROFILE_CHANGED: "active-profile-changed",
  /** Main Cameras Speed bar / ui_ptz_speed_scale (f64). */
  UI_PTZ_SPEED_CHANGED: "ui-ptz-speed-changed",
} as const;

// ── Button Action Constants ──

/**
 * Fixed mapping rows that assign physical buttons as *combo modifiers*.
 * Those physical keys become eligible as **Button 1** for action rows; **Button 2**
 * is then the second key in the combination (UI shows `Button1 + Button2`).
 * Record mode never completes on a combo-modifier press alone — it waits for Button 2.
 */
export const COMBO_ACTIONS = ["Combination Button 1", "Combination Button 2"] as const;

/** Camera / PTZ actions assignable to Button 1 (and optional Button 2 combo). */
export const DEFAULT_ACTIONS = [
  "Select Camera 1", "Select Camera 2", "Select Camera 3", "Select Camera 4",
  "Select Camera 5", "Select Camera 6", "Select Camera 7", "Select Camera 8",
  "Camera Next", "Camera Previous",
  "Preset Load 1", "Preset Load 2", "Preset Load 3", "Preset Load 4",
  "Preset Load 5", "Preset Load 6", "Preset Load 7", "Preset Load 8",
  "Preset Save 1", "Preset Save 2", "Preset Save 3", "Preset Save 4",
  "Preset Save 5", "Preset Save 6", "Preset Save 7", "Preset Save 8",
  "Focus Near", "Focus Far", "Auto Focus",
  "Exposure Up", "Exposure Down", "Auto Exposure",
  "White Balance One Shot",
  "White Balance 3200K",
  "White Balance 4300K",
  "White Balance 5600K",
  "White Balance 6500K",
  "AI Mode Off",
  "AI Mode Normal Tracking",
  "AI Mode Upper Body",
  "AI Mode Group",
  "Tracking Mode Headroom",
  "Tracking Mode Standard",
  "Tracking Mode Motion",
  "AI Lock On",
  "AI Lock Off",
  "Reset Camera Position",
  /** Active camera `default_pan_tilt_speed` only (not UI Speed bar). */
  "Default Speed Up", "Default Speed Down",
  /** Active camera `default_zoom_speed` only. */
  "Zoom Speed Up", "Zoom Speed Down",
] as const;

/**
 * Grouped discrete camera-control actions for the PTZ panel.
 * Strings must match `DEFAULT_ACTIONS` / `dispatch_button_action` exactly.
 *
 * Filtered for OBSBOT Tiny 2 HW smoke (2026-07-16): hide broken / N/A surface.
 * Full set remains assignable via Controller Remap (`DEFAULT_ACTIONS`).
 * See docs/bugs/bug_B-024 … B-028.
 */
export const CAMERA_CONTROL_ACTION_GROUPS: ReadonlyArray<{
  label: string;
  actions: readonly string[];
}> = [
  {
    label: "Focus",
    // Focus Near inverted on Tiny 2 (B-024) — panel shows AF + Far only.
    actions: ["Auto Focus", "Focus Far"],
  },
  {
    label: "WB",
    // Kelvin presets no-op on Tiny 2 (B-026); keep one-shot AWB.
    actions: ["White Balance One Shot"],
  },
  {
    label: "AI",
    // Mode/tracking OSC no-op (B-027); Lock On/Off work. In-app tracking is EPIC-006.
    actions: ["AI Lock On", "AI Lock Off"],
  },
  {
    label: "Other",
    // Spd± = pan/tilt camera default; Z.Spd± = zoom camera default (not UI Speed bar).
    actions: [
      "Reset Camera Position",
      "Default Speed Up",
      "Default Speed Down",
      "Zoom Speed Up",
      "Zoom Speed Down",
    ],
  },
] as const;

/**
 * Flat list of PTZ panel camera-control actions (same strings as remap).
 */
export const CAMERA_CONTROL_ACTIONS = CAMERA_CONTROL_ACTION_GROUPS.flatMap(
  (g) => g.actions,
) as readonly string[];

/** Fallback button labels when no VendorProfile is loaded. */
export const BUTTON_OPTIONS = [
  "A", "B", "X", "Y",
  "LB", "RB", "LT", "RT",
  "Back", "Start",
  "Left Stick", "Right Stick",
  "D-Pad Up", "D-Pad Down", "D-Pad Left", "D-Pad Right",
  "Guide",
] as const;

// ── Setup Wizard Types ──

export type WizardStep = "idle" | "axis" | "dpad" | "button" | "review";

export interface WizardAxisMapping {
  name: string;
  offset: number;
  logicalMin: number;
  logicalMax: number;
  mappingType: "axis";
  inverted: boolean;
  bitSize: number;
  /** Normalized rest [-1, 1] from idle calibration baseline. */
  rest?: number;
}

export interface WizardDpadMapping {
  name: string;
  offset: number;
  bitIndex: number;
  logicalMin: number;
  logicalMax: number;
  inverted: boolean;
  encoding: "hat" | "bitfield";
  directionBits?: Record<string, number>;
}

export interface WizardButtonMapping {
  name: string;
  offset: number;
  bitIndex: number;
  mappingType: "button";
  logicalMin: 0;
  logicalMax: 1;
  inverted: boolean;
}

// ── Shared Constants for Controller Mapping ──

/** Cardinal-only hat names (legacy / bitfield mapping UI). */
export const HAT_NAMES = ["dpad_up", "dpad_right", "dpad_down", "dpad_left"] as const;
export type DpadDirection = (typeof HAT_NAMES)[number];
export const HAT_NAMES_SET = new Set<string>(HAT_NAMES);

/**
 * Full 8-way dpad directions for button mapping (hat switches).
 * Order is clockwise from up; matches typical HID hat nibble values 0–7.
 */
export const DPAD_8_WAY = [
  "up",
  "up_right",
  "right",
  "down_right",
  "down",
  "down_left",
  "left",
  "up_left",
] as const;

export type Dpad8Way = (typeof DPAD_8_WAY)[number];

/** Full names like `dpad_up`, `dpad_up_left` (default dpad prefix). */
export const DPAD_8_WAY_NAMES = DPAD_8_WAY.map((d) => `dpad_${d}`) as readonly string[];

// ── Default Values ──

export const DEFAULTS = {
  VIEWPORT_WIDTH: 1280,
  VIEWPORT_HEIGHT: 720,
  VISCA_UDP_PORT: 52381,
  OBSBOT_OSC_PORT: 16284,
  DEFAULT_PAN_TILT_SPEED: 0.3,
  DEFAULT_ZOOM_SPEED: 0.5,
  /**
   * Default pan/tilt & zoom **multipliers** (0..1) when speed axes are unmapped
   * or at/below their dead zone. Controller speed axes only override above dead zone.
   */
  DEFAULT_SPEED_MULTIPLIER: 0.5,
  UVC_WIDTH: 1920,
  UVC_HEIGHT: 1080,
  UVC_FRAME_RATE: 30,
  RECONNECT_INTERVAL_MS: 5000,
  PTZ_THROTTLE_MS: 50,
} as const;
