use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::Duration;

#[cfg(not(target_os = "windows"))]
use gilrs::{Gilrs, GamepadId};
use serde::Serialize;
use tauri::AppHandle;
#[cfg(not(target_os = "windows"))]
use tauri::Emitter;

#[cfg(not(target_os = "windows"))]
use crate::events;
use crate::models::{ControllerInfo, ControllerProfile, JoystickValues};
#[cfg(any(target_os = "windows", test))]
use crate::models::VendorProfile;

#[cfg(target_os = "windows")]
use super::input_service_windows::HidPoller;

#[cfg(target_os = "windows")]
fn play_system_sound(alias: &str) {
    use winapi::um::playsoundapi::{PlaySoundW, SND_ALIAS, SND_ASYNC};
    let wide: Vec<u16> = alias.encode_utf16().chain([0]).collect();
    let result = unsafe {
        PlaySoundW(wide.as_ptr(), std::ptr::null_mut(), SND_ALIAS | SND_ASYNC)
    };
    if result == 0 {
        tracing::warn!("PlaySoundW failed for alias: {}", alias);
    }
}

#[cfg(not(target_os = "windows"))]
fn play_system_sound(_alias: &str) {}

fn is_configured(name: &str, configured_names: &HashSet<String>) -> bool {
    configured_names.contains(name)
}

const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Cardinal hat axes used by discover_profile / extract_all (overlapping diagonals).
#[cfg(any(target_os = "windows", test))]
pub(crate) const HAT_DIRECTIONS: &[(u8, &str)] = &[
    (0, "dpad_up"),
    (1, "dpad_right"),
    (2, "dpad_down"),
    (3, "dpad_left"),
];

/// Discrete 8-way hat nibble (0–7) → button name for mapping / record mode.
#[cfg(target_os = "windows")]
pub(crate) const HAT_8_WAY: &[(u32, &str)] = &[
    (0, "dpad_up"),
    (1, "dpad_up_right"),
    (2, "dpad_right"),
    (3, "dpad_down_right"),
    (4, "dpad_down"),
    (5, "dpad_down_left"),
    (6, "dpad_left"),
    (7, "dpad_up_left"),
];

/// Center-map a raw HID logical value to [-1, 1].
/// Sticks rest near 0; triggers that rest at the low end of an unsigned range rest near -1.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn normalize_hid_value(raw: u32, logical_min: i32, logical_max: i32, bit_size: u16) -> f64 {
    let val: f64 = if logical_min < 0 {
        if bit_size <= 8 {
            (raw as i8) as f64
        } else if bit_size <= 16 {
            (raw as i16) as f64
        } else {
            raw as f64
        }
    } else {
        raw as f64
    };

    let min = logical_min as f64;
    let mut max = logical_max as f64;

    // For unsigned axes, ensure the normalization range covers the full
    // bit width. Two common HID descriptor quirks:
    //   1. LogicalMax wraps as signed LONG (65535 → -1 in i32)
    //   2. Descriptor uses signed convention (0x7FFF) for unsigned axes
    if logical_min >= 0 && bit_size > 0 {
        let full_max = ((1u64 << bit_size) - 1) as f64;
        if max < 0.0 || max < full_max {
            max = full_max;
        }
    }

    let center = (max + min) / 2.0;
    let range = (max - min) / 2.0;

    if range == 0.0 {
        return 0.0;
    }
    ((val - center) / range).clamp(-1.0, 1.0)
}

/// Pre-filtered vendor axes for a specific controller, for fast lookup during polling.
#[cfg(any(target_os = "windows", test))]
pub(crate) struct VendorOverride {
    pub(crate) name: String,
    pub(crate) offset: usize,
    pub(crate) logical_min: i32,
    pub(crate) logical_max: i32,
    pub(crate) inverted: bool,
    pub(crate) bit_index: Option<u8>,
    pub(crate) mapping_type: String,
    pub(crate) bit_size: u16,
}

/// Vendor (Byte Map) overrides for one connected controller, built from its `VendorProfile`.
/// Platform-independent so box tests cover button/axis decode and hot reload.
#[derive(Default)]
#[cfg(any(target_os = "windows", test))]
pub(crate) struct VendorMappings {
    overrides: Vec<VendorOverride>,
}
#[cfg(any(target_os = "windows", test))]
impl VendorMappings {
    pub(crate) fn from_profile(vp: Option<&VendorProfile>) -> Self {
        let overrides: Vec<VendorOverride> = vp
            .map(|vp| {
                let mut overrides: Vec<VendorOverride> = vp.axes.iter().map(|(name, def)| VendorOverride {
                    name: name.clone(),
                    offset: def.offset,
                    logical_min: def.logical_min,
                    logical_max: def.logical_max,
                    inverted: def.inverted,
                    bit_index: def.bit_index,
                    mapping_type: def.mapping_type.clone(),
                    bit_size: def.bit_size,
                }).collect();
                for dpad in vp.dpads.values() {
                    if dpad.encoding == "bitfield" {
                        for (_, dir_name) in HAT_DIRECTIONS {
                            let dir_bit = dpad.direction_bits.get(*dir_name).copied();
                            if let Some(bit) = dir_bit {
                                overrides.push(VendorOverride {
                                    name: dir_name.to_string(),
                                    offset: dpad.offset,
                                    logical_min: dpad.logical_min,
                                    logical_max: dpad.logical_max,
                                    inverted: dpad.inverted,
                                    bit_index: Some(bit),
                                    mapping_type: "dpad".to_string(),
                                    bit_size: 1,
                                });
                            }
                        }
                    } else {
                        for (_, dir_name) in HAT_DIRECTIONS {
                            overrides.push(VendorOverride {
                                name: dir_name.to_string(),
                                offset: dpad.offset,
                                logical_min: dpad.logical_min,
                                logical_max: dpad.logical_max,
                                inverted: dpad.inverted,
                                bit_index: Some(dpad.bit_index),
                                mapping_type: "dpad".to_string(),
                                bit_size: 4,
                            });
                        }
                    }
                }
                overrides
            })
            .unwrap_or_default();
        Self { overrides }
    }
    pub(crate) fn is_empty(&self) -> bool { self.overrides.is_empty() }
    #[cfg(target_os = "windows")]
    pub(crate) fn len(&self) -> usize { self.overrides.len() }
    #[cfg(target_os = "windows")]
    pub(crate) fn iter(&self) -> std::slice::Iter<'_, VendorOverride> { self.overrides.iter() }
    /// Byte Map `inverted` flag of the analog axis `name` (case-insensitive, spaces as `_`).
    /// False when the axis is not vendor-mapped or is a dpad.
    pub(crate) fn axis_inverted(&self, name: &str) -> bool {
        let want = name.trim().replace(' ', "_").to_ascii_uppercase();
        self.overrides
            .iter()
            .find(|o| o.mapping_type != "dpad" && o.name.trim().replace(' ', "_").to_ascii_uppercase() == want)
            .map(|o| o.inverted)
            .unwrap_or(false)
    }
    /// Was RuntimeHandle::try_vendor_extract (verbatim body; `self.vendor_overrides` -> `self.overrides`).
    pub(crate) fn extract(&self, name: &str, report: &[u8]) -> Option<f64> {
        let ov = self.overrides.iter().find(|o| o.name == name)?;

        if ov.mapping_type == "dpad" {
            if ov.bit_size <= 1 {
                let byte_val = *report.get(ov.offset)?;
                let bit = ov.bit_index.unwrap_or(0);
                let pressed = ((byte_val >> bit) & 1) == 1;
                return if pressed { Some(1.0) } else { Some(0.0) };
            }
            let byte_val = *report.get(ov.offset)?;
            let nibble_start = ov.bit_index.unwrap_or(0);
            let nibble = ((byte_val >> nibble_start) & 0x0F) as u32;
            let lo = ov.logical_min as u32;
            let hi = ov.logical_max as u32;
            if nibble >= lo && nibble <= hi {
                let adjusted = nibble - lo;
                let dir = HAT_DIRECTIONS.iter().find(|(_, n)| *n == name).map(|(d, _)| *d);
                let pressed = match dir {
                    Some(0) => adjusted == 0 || adjusted == 1 || adjusted == 7,
                    Some(1) => (1..=3).contains(&adjusted),
                    Some(2) => (3..=5).contains(&adjusted),
                    Some(3) => (5..=7).contains(&adjusted),
                    _ => false,
                };
                if pressed { return Some(1.0); }
            }
            return Some(0.0);
        }

        if let Some(bit) = ov.bit_index {
            let byte_val = *report.get(ov.offset)?;
            let raw = ((byte_val >> bit) & 1) as u32;
            let normalized = normalize_hid_value(raw, ov.logical_min, ov.logical_max, 1);
            return if ov.inverted { Some(-normalized) } else { Some(normalized) };
        }

        let raw = if ov.bit_size > 8 {
            let lo = *report.get(ov.offset)? as u16;
            let hi = *report.get(ov.offset + 1)? as u16;
            (lo | (hi << 8)) as u32
        } else {
            *report.get(ov.offset)? as u32
        };
        let normalized = normalize_hid_value(raw, ov.logical_min, ov.logical_max, ov.bit_size);
        if ov.inverted { Some(-normalized) } else { Some(normalized) }
    }
    /// Was the body of RuntimeHandle::extract_vendor_mapped (verbatim; calls self.extract(&ov.name, report)).
    pub(crate) fn extract_mapped(&self, report: &[u8]) -> HashMap<String, f64> {
        use std::collections::HashMap;
        let mut map = HashMap::with_capacity(self.overrides.len());
        for ov in &self.overrides {
            if map.contains_key(&ov.name) {
                continue;
            }
            if let Some(v) = self.extract(&ov.name, report) {
                map.insert(ov.name.clone(), v);
            }
        }
        map
    }
    /// Was the `mapping_type == "button"` loop of RuntimeHandle::extract_pressed_control_buttons (verbatim, same dedupe, UPPERCASE via normalize_control_name). No dpad here.
    pub(crate) fn pressed_buttons(&self, report: &[u8]) -> Vec<String> {
        use crate::services::button_action_service::normalize_control_name;

        let mut out: Vec<String> = Vec::new();
        for ov in &self.overrides {
            if ov.mapping_type != "button" {
                continue;
            }
            if let Some(v) = self.extract(&ov.name, report) {
                if v > 0.5 {
                    let n = normalize_control_name(&ov.name);
                    if !n.is_empty() && !out.iter().any(|x| x == &n) {
                        out.push(n);
                    }
                }
            }
        }
        out
    }
    /// Was the two vendor sections of RuntimeHandle::extract_dpad_buttons ("Vendor nibble hat" loop incl. `break`, and "Vendor bitfield dpad" block), verbatim, pushing into `out` with the same dedupe.
    #[cfg(target_os = "windows")]
    pub(crate) fn push_vendor_dpad_buttons(&self, report: &[u8], out: &mut Vec<String>) {
        // Vendor nibble hat (mapping_type dpad, multi-bit) → same 8-way mapping.
        for ov in &self.overrides {
            if ov.mapping_type != "dpad" || ov.bit_size <= 1 {
                continue;
            }
            let Some(byte_val) = report.get(ov.offset).copied() else {
                continue;
            };
            let nibble_start = ov.bit_index.unwrap_or(0);
            let nibble = ((byte_val >> nibble_start) & 0x0F) as u32;
            let lo = ov.logical_min as u32;
            let hi = ov.logical_max as u32;
            if nibble >= lo && nibble <= hi {
                let adjusted = nibble - lo;
                if let Some((_, name)) = HAT_8_WAY.iter().find(|(v, _)| *v == adjusted) {
                    if !out.iter().any(|n| n == *name) {
                        out.push((*name).to_string());
                    }
                }
            }
            break; // one hat nibble is enough
        }

        // Vendor bitfield dpad: cardinal bits; synthesize diagonals when two adjacent bits are on.
        let mut cardinal = [false; 4]; // up, right, down, left
        let mut saw_bitfield = false;
        for ov in &self.overrides {
            if ov.mapping_type != "dpad" || ov.bit_size > 1 {
                continue;
            }
            saw_bitfield = true;
            let Some(byte_val) = report.get(ov.offset).copied() else {
                continue;
            };
            let bit = ov.bit_index.unwrap_or(0);
            let pressed = ((byte_val >> bit) & 1) == 1;
            let idx = match ov.name.as_str() {
                "dpad_up" => 0,
                "dpad_right" => 1,
                "dpad_down" => 2,
                "dpad_left" => 3,
                _ => continue,
            };
            if pressed {
                cardinal[idx] = true;
            }
        }
        if saw_bitfield {
            let (u, r, d, l) = (cardinal[0], cardinal[1], cardinal[2], cardinal[3]);
            let name = match (u, r, d, l) {
                (true, true, false, false) => Some("dpad_up_right"),
                (false, true, true, false) => Some("dpad_down_right"),
                (false, false, true, true) => Some("dpad_down_left"),
                (true, false, false, true) => Some("dpad_up_left"),
                (true, false, false, false) => Some("dpad_up"),
                (false, true, false, false) => Some("dpad_right"),
                (false, false, true, false) => Some("dpad_down"),
                (false, false, false, true) => Some("dpad_left"),
                _ => None,
            };
            if let Some(n) = name {
                if !out.iter().any(|x| x == n) {
                    out.push(n.to_string());
                }
            }
        }
    }
}

/// Newly pressed controls between two polls (press edges only; releases ignored).
#[cfg(any(target_os = "windows", test))]
pub(crate) fn newly_pressed(prev: &HashSet<String>, current: &HashSet<String>) -> Vec<String> {
    current.difference(prev).cloned().collect()
}

/// Same profile content? Compared via JSON value (HashMap order-insensitive). Dirty path only.
#[cfg(any(target_os = "windows", test))]
fn vendor_profile_changed(old: Option<&VendorProfile>, new: Option<&VendorProfile>) -> bool {
    match (old, new) {
        (None, None) => false,
        (Some(a), Some(b)) => serde_json::to_value(a).ok() != serde_json::to_value(b).ok(),
        _ => true,
    }
}

/// Poll-loop hot reload of vendor profiles (BUG-CTRL-PROFILE-RELOAD).
/// Cost when clean: one atomic swap. When dirty: clear the flag *before* `load` reads disk
/// (a save landing mid-read re-sets it and reloads next poll), then rebuild only connected
/// entries whose VID:PID profile was added, changed or removed. Returns rebuilt count.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn apply_vendor_reload<E>(
    dirty: &AtomicBool,
    vendor_profiles: &mut HashMap<String, VendorProfile>,
    load: impl FnOnce() -> HashMap<String, VendorProfile>,
    entries: &mut [E],
    entry_key: impl Fn(&E) -> String,
    mut rebuild: impl FnMut(&mut E, Option<&VendorProfile>),
) -> Option<usize> {
    if !dirty.swap(false, Ordering::SeqCst) {
        return None;
    }
    let fresh = load();
    let mut rebuilt = 0;
    for entry in entries.iter_mut() {
        let key = entry_key(entry);
        let new = fresh.get(&key);
        if vendor_profile_changed(vendor_profiles.get(&key), new) {
            rebuild(entry, new);
            rebuilt += 1;
        }
    }
    *vendor_profiles = fresh;
    Some(rebuilt)
}

/// Tilt sign contract (BUG-TILT-INVERTED): every input backend delivers normalized tilt with
/// stick UP = +, the same sign as the on-screen joystick (+tilt = camera up). With
/// `invert_tilt` false (the default) stick up tilts the camera up; `invert_tilt` is only a
/// deliberate user flip, applied once in `ptz_controller::controller_tilt`.
///
/// HID stick Y axes (`left_y`, `right_y`) report logical min at stick up, so
/// `normalize_hid_value` gives up = -1 and the contract negates them. A Byte Map
/// `inverted: true` on that axis was the user's way to make up read +, which the contract now
/// guarantees, so it is undone first: same result with or without it (no double flip).
/// Any other axis chosen as tilt passes through unchanged.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn tilt_from_source(value: f64, tilt_axis: &str, vendor_inverted: bool) -> f64 {
    if !is_stick_y_axis(tilt_axis) {
        return value;
    }
    let hid = if vendor_inverted { -value } else { value };
    -hid
}

/// `left_y` / `right_y`, case-insensitive, spaces treated as `_`.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn is_stick_y_axis(name: &str) -> bool {
    let n = name.trim().replace(' ', "_").to_ascii_uppercase();
    n == "LEFT_Y" || n == "RIGHT_Y"
}

/// gilrs stick Y is already up = + (gilrs convention), so the contract passes it through.
pub(crate) fn gilrs_tilt(stick_y: f64) -> f64 {
    stick_y
}

#[derive(Debug, Clone, Serialize)]
pub struct AxisUpdate {
    pub controller_id: String,
    pub pan: f64,
    pub tilt: f64,
    pub zoom: f64,
    pub pan_speed: f64,
    pub zoom_speed: f64,
    pub left_x: f64,
    pub left_y: f64,
    pub right_x: f64,
    pub right_y: f64,
    pub z_axis: f64,
    /// Full named-axis map so UI can show `lt` / `rt` / custom vendor axes live.
    #[serde(default)]
    pub named_axes: std::collections::HashMap<String, f64>,
}

pub struct InputService {
    running: Arc<AtomicBool>,
    /// Ensures `start` is idempotent (UI-ready + fallback timeout both call it).
    started: AtomicBool,
    handle: Mutex<Option<thread::JoinHandle<()>>>,
    controllers: Arc<Mutex<Vec<ControllerInfo>>>,
    pub vendor_profiles_dirty: Arc<AtomicBool>,
    #[cfg(target_os = "windows")]
    raw_poller: Mutex<Option<HidPoller>>,
}

impl Default for InputService {
    fn default() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            started: AtomicBool::new(false),
            handle: Mutex::new(None),
            controllers: Arc::new(Mutex::new(Vec::new())),
            vendor_profiles_dirty: Arc::new(AtomicBool::new(false)),
            #[cfg(target_os = "windows")]
            raw_poller: Mutex::new(None),
        }
    }
}

impl InputService {
    pub fn start(
        &self,
        app_handle: AppHandle,
        _active_profiles: Arc<RwLock<HashMap<String, ControllerProfile>>>,
        _configured_names: Arc<RwLock<HashSet<String>>>,
        joystick_values: Arc<RwLock<JoystickValues>>,
        _button_action_service: std::sync::Arc<crate::services::button_action_service::ButtonActionService>,
    ) {
        if self.started.swap(true, Ordering::SeqCst) {
            tracing::debug!("InputService: start ignored (already started)");
            return;
        }

        crate::startup::log_milestone("input_service_start");

        #[cfg(target_os = "windows")]
        {
            let raw_poller = HidPoller::default();
            raw_poller.start(
                app_handle.clone(),
                _active_profiles.clone(),
                joystick_values.clone(),
                self.controllers.clone(),
                self.vendor_profiles_dirty.clone(),
                _button_action_service,
            );
            *self.raw_poller.lock().unwrap() = Some(raw_poller);
            tracing::info!("InputService: HidPoller started (Windows)");
        }

        #[cfg(not(target_os = "windows"))]
        {
        let configured_names = _configured_names;
        let running = self.running.clone();
        let controllers = self.controllers.clone();
        running.store(true, Ordering::SeqCst);

        let handle = thread::spawn(move || {
            let thread_id = std::thread::current().id();
            tracing::info!("gilrs poll thread: started, id={:?}", thread_id);

            let gilrs_result = Gilrs::new();
            match &gilrs_result {
                Ok(_) => tracing::info!("gilrs poll thread: Gilrs::new() SUCCEEDED"),
                Err(e) => tracing::error!("gilrs poll thread: Gilrs::new() FAILED: {e:?}"),
            }

            let Ok(mut gilrs) = gilrs_result else {
                tracing::warn!("Failed to initialize gilrs — no gamepad support");
                running.store(false, Ordering::SeqCst);
                return;
            };

            let gamepad_count = gilrs.gamepads().count();
            tracing::info!(
                "gilrs poll thread: initialized OK — {} gamepad(s) found via gamepads()",
                gamepad_count
            );

            let mut known_controllers: Vec<GamepadId> = Vec::new();
            let mut known_names: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();

            // Snapshot initially-connected controllers before entering the event loop,
            // so the frontend receives the list immediately — even if gilrs fires
            // spurious Disconnected events during the first event drain.
            let standard_axes: Vec<String> = vec![
                "left_x".into(), "left_y".into(),
                "right_x".into(), "right_y".into(), "z_axis".into(),
            ];
            let mut initial_list: Vec<ControllerInfo> = Vec::new();
            for (id, gamepad) in gilrs.gamepads() {
                let id_str = format!("{:?}", id);
                let name = gamepad.name().to_string();
                tracing::info!(
                    "gilrs poll thread: gamepad found — id='{}' name='{}'",
                    id_str, name
                );
                known_controllers.push(id);
                known_names.insert(id_str.clone(), name.clone());
                        initial_list.push(ControllerInfo {
                            display_name: name,
                            id: id_str,
                            controller_type: "Gamepad".to_string(),
                            available_axes: standard_axes.clone(),
                            button_count: 0,
                            axes: vec![],
                            ..Default::default()
                        });
            }
            tracing::info!(
                "gilrs poll thread: initial snapshot — {} controller(s) in list",
                initial_list.len()
            );
            *controllers.lock().unwrap() = initial_list.clone();
            let _ = app_handle.emit(events::CONTROLLER_LIST_CHANGED, initial_list);

            let mut first_iteration = true;
            let mut poll_count: u64 = 0;

            // Per-gamepad tracked state from AxisChanged events
            use std::collections::HashMap;
            use gilrs::Axis;
            let mut event_pan: HashMap<GamepadId, f64> = HashMap::new();
            let mut event_tilt: HashMap<GamepadId, f64> = HashMap::new();
            let mut event_zoom: HashMap<GamepadId, f64> = HashMap::new();

            while running.load(Ordering::SeqCst) {
                poll_count += 1;
                let mut drained = 0u32;
                while let Some(event) = gilrs.next_event() {
                    drained += 1;
                    let id = event.id;
                    match &event.event {
                        gilrs::EventType::AxisChanged(Axis::LeftStickX, value, _) => {
                            event_pan.insert(id, *value as f64);
                            tracing::info!("event AxisChanged(LeftStickX, {}) id={:?}", value, id);
                        }
                        gilrs::EventType::AxisChanged(Axis::LeftStickY, value, _) => {
                            event_tilt.insert(id, gilrs_tilt(*value as f64));
                            tracing::info!("event AxisChanged(LeftStickY, {}) id={:?}", value, id);
                        }
                        gilrs::EventType::AxisChanged(Axis::RightStickY, value, _) => {
                            event_zoom.insert(id, -(*value as f64));
                            tracing::info!("event AxisChanged(RightStickY, {}) id={:?}", value, id);
                        }
                        gilrs::EventType::AxisChanged(axis, value, _) => {
                            tracing::info!("event AxisChanged({:?}, {}) id={:?}", axis, value, id);
                        }
                        other => {
                            tracing::info!("event {:?} id={:?}", other, id);
                        }
                    }
                }

                if poll_count == 1 || poll_count % 100 == 0 {
                    tracing::info!(
                        "gilrs poll thread: poll#{} — drained={} events, gamepads={}",
                        poll_count, drained, gilrs.gamepads().count()
                    );
                }

                let mut current: Vec<GamepadId> = Vec::new();

                for (id, gamepad) in gilrs.gamepads() {
                    current.push(id);

                    let raw_pan = gamepad.value(gilrs::Axis::LeftStickX) as f64;
                    let raw_tilt = gamepad.value(gilrs::Axis::LeftStickY) as f64;
                    let raw_zoom = gamepad.value(gilrs::Axis::RightStickY) as f64;

                    let pan = event_pan.remove(&id).unwrap_or(raw_pan);
                    let tilt = event_tilt.remove(&id).unwrap_or(gilrs_tilt(raw_tilt));
                    let zoom = event_zoom.remove(&id).unwrap_or(-raw_zoom);

                    if poll_count <= 5 || poll_count % 100 == 0 {
                        tracing::info!(
                            "gilrs poll thread: poll#{} controller='{}' drained={} raw_pan={} raw_tilt={} raw_zoom={} pan={} tilt={} zoom={}",
                            poll_count, format!("{:?}", id), drained, raw_pan, raw_tilt, raw_zoom, pan, tilt, zoom
                        );
                    }

                    if let Ok(mut js) = joystick_values.write() {
                        js.pan = pan;
                        js.tilt = tilt;
                        js.zoom = zoom;
                        js.pan_speed = 0.0;
                        js.zoom_speed = 0.0;
                    }

                    let _ = app_handle.emit(
                        events::CONTROLLER_AXIS_CHANGED,
                        AxisUpdate {
                            controller_id: format!("{:?}", id),
                            pan,
                            tilt,
                            zoom,
                            pan_speed: 0.0,
                            zoom_speed: 0.0,
                            left_x: if raw_pan != 0.0 { pan } else { 0.0 },
                            left_y: if raw_tilt != 0.0 { tilt } else { 0.0 },
                            right_x: 0.0,
                            right_y: if raw_zoom != 0.0 { -zoom } else { 0.0 },
                            z_axis: 0.0,
                            named_axes: std::collections::HashMap::new(),
                        },
                    );
                }

                if current != known_controllers {
                    tracing::info!(
                        "gilrs poll thread: poll#{} — controller_list_changed: {:?}",
                        poll_count, current.iter().map(|id| format!("{:?}", id)).collect::<Vec<_>>()
                    );
                    let mut info_list: Vec<ControllerInfo> = Vec::new();
                    let mut current_names: std::collections::HashMap<String, String> =
                        std::collections::HashMap::new();

                    for id in &current {
                        let gamepad = gilrs.gamepad(*id);
                        let name = gamepad.name().to_string();
                        let id_str = format!("{:?}", id);
                        current_names.insert(id_str.clone(), name.clone());
                        info_list.push(ControllerInfo {
                            display_name: name,
                            id: id_str,
                            controller_type: "Gamepad".to_string(),
                            available_axes: standard_axes.clone(),
                            button_count: 0,
                            axes: vec![],
                            ..Default::default()
                        });
                    }

                    *controllers.lock().unwrap() = info_list.clone();

                    let _ =
                        app_handle.emit(events::CONTROLLER_LIST_CHANGED, info_list);

                    let configured = configured_names.read().ok();

                    for (id_str, name) in &known_names {
                        if !current_names.contains_key(id_str) {
                            if let Some(ref names) = configured {
                                if !first_iteration && is_configured(name, names) {
                                    play_system_sound("DeviceDisconnect");
                                }
                            }

                            let _ = app_handle.emit(
                                events::CONTROLLER_DISCONNECTED,
                                ControllerInfo {
                                    display_name: String::new(),
                                    id: id_str.clone(),
                                    controller_type: String::new(),
                                    available_axes: vec![],
                                    button_count: 0,
                                    axes: vec![],
                                    ..Default::default()
                                },
                            );
                        }
                    }

                    for (id_str, name) in &current_names {
                        if !known_names.contains_key(id_str) {
                            if let Some(ref names) = configured {
                                if !first_iteration && is_configured(name, names) {
                                    play_system_sound("DeviceConnect");
                                }
                            }
                        }
                    }

                    known_controllers = current;
                    known_names = current_names;
                    first_iteration = false;
                }

                thread::sleep(POLL_INTERVAL);
            }

            tracing::info!("gilrs poll thread stopped — total polls: {}", poll_count);
        });

        *self.handle.lock().unwrap() = Some(handle);
        }
    }

    pub fn stop(&self) {
        #[cfg(target_os = "windows")]
        if let Some(poller) = self.raw_poller.lock().unwrap().take() {
            poller.stop();
        }
        self.running.store(false, Ordering::SeqCst);
        if let Some(handle) = self.handle.lock().unwrap().take() {
            handle.join().ok();
        }
    }

    pub fn list_controllers(&self) -> Vec<ControllerInfo> {
        self.controllers.lock().unwrap().clone()
    }

    pub fn set_vendor_profile_flag(&self, vid_pid: &str, exists: bool) {
        if let Ok(mut controllers) = self.controllers.lock() {
            for ctrl in controllers.iter_mut() {
                if ctrl.id.starts_with(vid_pid) {
                    ctrl.has_vendor_profile = exists;
                }
            }
        }
    }

    pub fn is_running(&self) -> bool {
        let base = self.started.load(Ordering::SeqCst) || self.running.load(Ordering::SeqCst);
        #[cfg(target_os = "windows")]
        {
            base || self
                .raw_poller
                .lock()
                .ok()
                .map(|g| g.is_some())
                .unwrap_or(false)
        }
        #[cfg(not(target_os = "windows"))]
        {
            base
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axes_only() -> VendorProfile {
        serde_json::from_value::<VendorProfile>(serde_json::json!({
            "name": "DS4",
            "report_id": 1,
            "axes": {
                "left_x": {
                    "offset": 1,
                    "logical_min": 0,
                    "logical_max": 255,
                    "mapping_type": "axis",
                    "bit_size": 8
                }
            }
        }))
        .unwrap()
    }

    fn with_button_a() -> VendorProfile {
        serde_json::from_value::<VendorProfile>(serde_json::json!({
            "name": "DS4",
            "report_id": 1,
            "axes": {
                "left_x": {
                    "offset": 1,
                    "logical_min": 0,
                    "logical_max": 255,
                    "mapping_type": "axis",
                    "bit_size": 8
                },
                "a": {
                    "offset": 7,
                    "logical_min": 0,
                    "logical_max": 1,
                    "mapping_type": "button",
                    "bit_index": 5,
                    "bit_size": 1
                }
            }
        }))
        .unwrap()
    }

    struct Entry {
        key: String,
        mappings: VendorMappings,
        rebuilds: u32,
    }

    fn pressed(e: &Entry, report: &[u8]) -> HashSet<String> {
        e.mappings.pressed_buttons(report).into_iter().collect()
    }

    #[test]
    fn byte_map_save_while_connected_dispatches_new_button_without_rediscovery() {
        let mut report = vec![0u8; 10];
        report[1] = 200;
        report[7] = 1 << 5;

        let mut profiles: HashMap<String, VendorProfile> = HashMap::new();
        profiles.insert("054C:09CC".to_string(), axes_only());

        let mut entries = vec![
            Entry {
                key: "054C:09CC".to_string(),
                mappings: VendorMappings::from_profile(profiles.get("054C:09CC")),
                rebuilds: 0,
            },
            Entry {
                key: "046D:C216".to_string(),
                mappings: VendorMappings::from_profile(None),
                rebuilds: 0,
            },
        ];

        let prev = pressed(&entries[0], &report);
        assert!(prev.is_empty());
        let axis_before = entries[0].mappings.extract_mapped(&report)["left_x"];

        let dirty = AtomicBool::new(true);
        let mut loaded = false;
        let result = apply_vendor_reload(
            &dirty,
            &mut profiles,
            || {
                loaded = true;
                let mut fresh = HashMap::new();
                fresh.insert("054C:09CC".to_string(), with_button_a());
                fresh
            },
            &mut entries,
            |e| e.key.clone(),
            |e, vp| {
                e.mappings = VendorMappings::from_profile(vp);
                e.rebuilds += 1;
            },
        );

        assert_eq!(result, Some(1));
        assert!(!dirty.load(Ordering::SeqCst));
        assert!(loaded);
        assert_eq!(entries[1].rebuilds, 0);
        assert_eq!(entries[0].rebuilds, 1);

        let current = pressed(&entries[0], &report);
        assert_eq!(newly_pressed(&prev, &current), vec!["A".to_string()]);
        assert_eq!(
            entries[0].mappings.extract_mapped(&report)["left_x"],
            axis_before
        );
    }

    #[test]
    fn clean_flag_is_a_noop() {
        let dirty = AtomicBool::new(false);
        let mut profiles: HashMap<String, VendorProfile> = HashMap::new();
        profiles.insert("054C:09CC".to_string(), axes_only());
        let before_keys: Vec<String> = profiles.keys().cloned().collect();

        let mut entries = vec![Entry {
            key: "054C:09CC".to_string(),
            mappings: VendorMappings::from_profile(profiles.get("054C:09CC")),
            rebuilds: 0,
        }];

        let mut loaded = false;
        let result = apply_vendor_reload(
            &dirty,
            &mut profiles,
            || {
                loaded = true;
                HashMap::new()
            },
            &mut entries,
            |e| e.key.clone(),
            |e, vp| {
                e.mappings = VendorMappings::from_profile(vp);
                e.rebuilds += 1;
            },
        );

        assert_eq!(result, None);
        assert!(!loaded);
        assert_eq!(entries[0].rebuilds, 0);
        let after_keys: Vec<String> = profiles.keys().cloned().collect();
        assert_eq!(before_keys, after_keys);
    }

    #[test]
    fn unchanged_profile_is_not_rebuilt() {
        let dirty = AtomicBool::new(true);
        let mut profiles: HashMap<String, VendorProfile> = HashMap::new();
        profiles.insert("054C:09CC".to_string(), axes_only());

        let mut entries = vec![Entry {
            key: "054C:09CC".to_string(),
            mappings: VendorMappings::from_profile(profiles.get("054C:09CC")),
            rebuilds: 0,
        }];

        let result = apply_vendor_reload(
            &dirty,
            &mut profiles,
            || {
                let mut fresh = HashMap::new();
                fresh.insert("054C:09CC".to_string(), axes_only());
                fresh
            },
            &mut entries,
            |e| e.key.clone(),
            |e, vp| {
                e.mappings = VendorMappings::from_profile(vp);
                e.rebuilds += 1;
            },
        );

        assert_eq!(result, Some(0));
        assert_eq!(entries[0].rebuilds, 0);
    }

    #[test]
    fn removed_profile_rebuilds_with_none() {
        let dirty = AtomicBool::new(true);
        let mut profiles: HashMap<String, VendorProfile> = HashMap::new();
        profiles.insert("054C:09CC".to_string(), with_button_a());

        let mut entries = vec![Entry {
            key: "054C:09CC".to_string(),
            mappings: VendorMappings::from_profile(profiles.get("054C:09CC")),
            rebuilds: 0,
        }];

        let result = apply_vendor_reload(
            &dirty,
            &mut profiles,
            HashMap::new,
            &mut entries,
            |e| e.key.clone(),
            |e, vp| {
                e.mappings = VendorMappings::from_profile(vp);
                e.rebuilds += 1;
            },
        );

        assert_eq!(result, Some(1));
        assert!(entries[0].mappings.is_empty());
    }

    #[test]
    fn normalize_hid_value_full_bipolar_range() {
        // raw 0 → -1, mid → ~0, max → +1 (full [-1, 1] range preserved)
        let low = normalize_hid_value(0, 0, 255, 8);
        assert!((low - (-1.0)).abs() < 1e-9);
        let mid = normalize_hid_value(127, 0, 255, 8);
        assert!(mid.abs() < 0.02);
        let high = normalize_hid_value(255, 0, 255, 8);
        assert!((high - 1.0).abs() < 1e-9);
    }

    use crate::services::ptz_controller::controller_tilt;

    fn default_tilt_profile() -> ControllerProfile {
        ControllerProfile { tilt_axis: "LEFT_Y".into(), ..ControllerProfile::default() }
    }

    fn ds4_v2_mappings(left_y_inverted: bool) -> VendorMappings {
        let vp: VendorProfile = serde_json::from_value(serde_json::json!({
            "name": "PS4 DualShock 4 v2",
            "report_id": 17,
            "axes": {
                "left_y": {
                    "offset": 4,
                    "logical_min": 0,
                    "logical_max": 255,
                    "mapping_type": "axis",
                    "inverted": left_y_inverted,
                    "bit_size": 8
                }
            }
        }))
        .unwrap();
        VendorMappings::from_profile(Some(&vp))
    }

    /// DS4 v2 report 0x11: left_y at offset 4; raw 0 = stick fully up, 255 = down.
    fn ds4_report(left_y: u8) -> Vec<u8> {
        let mut r = vec![128u8; 64];
        r[0] = 17;
        r[4] = left_y;
        r[8] = 0;
        r[9] = 0;
        r
    }

    fn vendor_tilt_cmd(vm: &VendorMappings, left_y: u8, profile: &ControllerProfile) -> f64 {
        let v = vm.extract("left_y", &ds4_report(left_y)).unwrap();
        let tilt = tilt_from_source(v, &profile.tilt_axis, vm.axis_inverted(&profile.tilt_axis));
        controller_tilt(tilt, profile)
    }

    fn builtin_tilt_cmd(raw: u32, profile: &ControllerProfile) -> f64 {
        let v = normalize_hid_value(raw, 0, 255, 8);
        controller_tilt(tilt_from_source(v, &profile.tilt_axis, false), profile)
    }

    #[test]
    fn builtin_hid_stick_up_is_positive_tilt() {
        let p = default_tilt_profile();
        assert!(builtin_tilt_cmd(0, &p) > 0.99);
        assert!(builtin_tilt_cmd(255, &p) < -0.99);
    }

    #[test]
    fn vendor_byte_map_stick_up_is_positive_tilt() {
        let p = default_tilt_profile();
        let vm = ds4_v2_mappings(false);
        assert!(!vm.axis_inverted("LEFT_Y"));
        assert!(vendor_tilt_cmd(&vm, 0, &p) > 0.99);
        assert!(vendor_tilt_cmd(&vm, 255, &p) < -0.99);
    }

    #[test]
    fn byte_map_inverted_y_does_not_double_flip() {
        let p = default_tilt_profile();
        let vm = ds4_v2_mappings(true);
        assert!(vm.axis_inverted("LEFT_Y"));
        assert!(vm.axis_inverted("left y"));
        let up = vendor_tilt_cmd(&vm, 0, &p);
        assert!(up > 0.99);
        assert_eq!(up, vendor_tilt_cmd(&ds4_v2_mappings(false), 0, &p));
    }

    #[test]
    fn invert_tilt_flips_exactly_once() {
        let p = default_tilt_profile();
        let mut f = p.clone();
        f.invert_tilt = true;
        for (a, b) in [
            (builtin_tilt_cmd(0, &p), builtin_tilt_cmd(0, &f)),
            (
                vendor_tilt_cmd(&ds4_v2_mappings(false), 0, &p),
                vendor_tilt_cmd(&ds4_v2_mappings(false), 0, &f),
            ),
            (
                vendor_tilt_cmd(&ds4_v2_mappings(true), 0, &p),
                vendor_tilt_cmd(&ds4_v2_mappings(true), 0, &f),
            ),
            (
                controller_tilt(gilrs_tilt(1.0), &p),
                controller_tilt(gilrs_tilt(1.0), &f),
            ),
        ] {
            assert!(a > 0.99);
            assert_eq!(b, -a);
        }
    }

    #[test]
    fn gilrs_stick_up_is_positive_tilt() {
        assert!(controller_tilt(gilrs_tilt(1.0), &default_tilt_profile()) > 0.99);
        assert!(controller_tilt(gilrs_tilt(-1.0), &default_tilt_profile()) < -0.99);
    }

    #[test]
    fn non_y_tilt_axis_passes_through() {
        assert_eq!(tilt_from_source(0.7, "LEFT_X", false), 0.7);
        assert_eq!(tilt_from_source(0.7, "LEFT_X", true), 0.7);
        assert_eq!(tilt_from_source(0.7, "z_axis", false), 0.7);
        assert!(is_stick_y_axis("Right_Y"));
        assert!(is_stick_y_axis(" left y "));
        assert!(!is_stick_y_axis("left_x"));
    }
}
