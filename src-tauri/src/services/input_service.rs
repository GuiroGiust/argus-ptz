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
use tracing;

#[cfg(not(target_os = "windows"))]
use crate::events;
use crate::models::{ControllerInfo, ControllerProfile, JoystickValues};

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
        button_action_service: std::sync::Arc<crate::services::button_action_service::ButtonActionService>,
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
                button_action_service,
            );
            *self.raw_poller.lock().unwrap() = Some(raw_poller);
            tracing::info!("InputService: HidPoller started (Windows)");
            return;
        }

        #[cfg(not(target_os = "windows"))]
        {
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

            let standard_axes = vec![
                "left_x".into(),
                "left_y".into(),
                "right_x".into(),
                "right_y".into(),
                "z_axis".into(),
            ];

            // Snapshot initially-connected controllers before entering the event loop,
            // so the frontend receives the list immediately — even if gilrs fires
            // spurious Disconnected events during the first event drain.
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
                    has_vendor_profile: false,
                    button_byte_offsets: vec![],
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
                            event_tilt.insert(id, -(*value as f64));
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
                    let tilt = event_tilt.remove(&id).unwrap_or(-raw_tilt);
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
                            left_y: if raw_tilt != 0.0 { -tilt } else { 0.0 },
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
                            has_vendor_profile: false,
                            button_byte_offsets: vec![],
                        });
                    }

                    *controllers.lock().unwrap() = info_list.clone();

                    let _ =
                        app_handle.emit(events::CONTROLLER_LIST_CHANGED, info_list);

                    let configured = _configured_names.read().ok();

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
                                    has_vendor_profile: false,
                                    button_byte_offsets: vec![],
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
        if self.started.load(Ordering::SeqCst) || self.running.load(Ordering::SeqCst) {
            return true;
        }
        #[cfg(target_os = "windows")]
        {
            return self
                .raw_poller
                .lock()
                .ok()
                .map(|g| g.is_some())
                .unwrap_or(false);
        }
        #[cfg(not(target_os = "windows"))]
        {
            false
        }
    }
}
