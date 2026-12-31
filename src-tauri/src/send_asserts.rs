//! Compile-only `Send` proofs for async Tauri command futures outside
//! `camera_commands`. `assert_send` is a trait bound. Each test builds the
//! future inside a closure that is never called, so the check does not run the command.

#![cfg(test)]

use tauri::ipc::Channel;
use tauri::{AppHandle, State};

use crate::models::{CameraPreset, ControllerProfile, HotkeyChord};
use crate::services::obs_service::ObsSettings;
use crate::services::patrol_service::PatrolStep;
use crate::state::AppState;
use crate::video::VideoLease;

#[cfg(test)]
fn assert_send<T: Send>(_: &T) {}

/// Build one command future in an uncalled closure and require that future to be `Send`.
macro_rules! prove {
    // `||` lexes as one token, so the zero-argument form needs its own arm.
    (|| $body:expr) => {{
        let _prove = || {
            let fut = $body;
            assert_send(&fut);
        };
        let _ = _prove;
    }};
    (|$($param:ident : $ty:ty),* $(,)?| $body:expr) => {{
        let _prove = |$($param: $ty),*| {
            let fut = $body;
            assert_send(&fut);
        };
        let _ = _prove;
    }};
}

#[test]
fn controller_command_futures_are_send() {
    prove!(|app: AppHandle, profile: ControllerProfile| {
        crate::commands::controller_commands::save_controller_profile(app, profile)
    });
    prove!(|app: AppHandle, name: String| {
        crate::commands::controller_commands::load_controller_profile(app, name)
    });
    prove!(|app: AppHandle| crate::commands::controller_commands::list_controller_profiles(app));
    prove!(|app: AppHandle,
            state: State<'_, AppState>,
            controller_id: String,
            profile_name: String| {
        crate::commands::controller_commands::set_active_profile(
            app,
            state,
            controller_id,
            profile_name,
        )
    });
    prove!(
        |app: AppHandle, state: State<'_, AppState>, controller_id: String| {
            crate::commands::controller_commands::clear_active_profile(app, state, controller_id)
        }
    );
}

#[test]
fn hotkey_command_futures_are_send() {
    prove!(|app: AppHandle| crate::commands::hotkey_commands::get_hotkey_bindings(app));
    prove!(|app: AppHandle, action: String, chord: HotkeyChord| {
        crate::commands::hotkey_commands::set_hotkey_binding(app, action, chord)
    });
    prove!(|app: AppHandle, action: String| {
        crate::commands::hotkey_commands::clear_hotkey_binding(app, action)
    });
    prove!(|app: AppHandle| crate::commands::hotkey_commands::reset_hotkey_defaults(app));
}

#[test]
fn monitoring_command_futures_are_send() {
    prove!(
        |app: AppHandle, state: State<'_, AppState>, enabled: Option<bool>| {
            crate::commands::monitoring_commands::toggle_latency_monitor(app, state, enabled)
        }
    );
    prove!(|state: State<'_, AppState>| {
        crate::commands::monitoring_commands::is_latency_monitor_running(state)
    });
}

#[test]
fn obs_command_futures_are_send() {
    prove!(|state: State<'_, AppState>| crate::commands::obs_commands::get_obs_settings(state));
    prove!(|state: State<'_, AppState>, settings: ObsSettings| {
        crate::commands::obs_commands::set_obs_settings(state, settings)
    });
    prove!(|state: State<'_, AppState>| crate::commands::obs_commands::test_obs_connection(state));
    prove!(
        |state: State<'_, AppState>, camera_id: String, camera_name: String| {
            crate::commands::obs_commands::obs_set_scene_for_camera(state, camera_id, camera_name)
        }
    );
}

#[test]
fn patrol_command_futures_are_send() {
    prove!(|app: AppHandle,
            state: State<'_, AppState>,
            camera_id: String,
            steps: Vec<PatrolStep>| {
        crate::commands::patrol_commands::start_patrol(app, state, camera_id, steps)
    });
    prove!(|state: State<'_, AppState>| crate::commands::patrol_commands::stop_patrol(state));
    prove!(|state: State<'_, AppState>| crate::commands::patrol_commands::is_patrol_running(state));
}

#[test]
fn tracking_command_futures_are_send() {
    prove!(|app: AppHandle,
            state: State<'_, AppState>,
            enabled: bool,
            descriptor_id: Option<String>| {
        crate::commands::tracking_commands::set_tracking_enabled(app, state, enabled, descriptor_id)
    });
}

#[test]
fn preset_command_futures_are_send() {
    prove!(|app: AppHandle,
            state: State<'_, AppState>,
            camera_id: String,
            pan: f64,
            tilt: f64,
            zoom: f64| {
        crate::commands::preset_commands::apply_preset_offset(
            app, state, camera_id, pan, tilt, zoom,
        )
    });
    prove!(
        |app: AppHandle, state: State<'_, AppState>, camera_id: String| {
            crate::commands::preset_commands::set_preset_offset_from_current(app, state, camera_id)
        }
    );
    prove!(
        |app: AppHandle, state: State<'_, AppState>, camera_id: String| {
            crate::commands::preset_commands::clear_preset_offset(app, state, camera_id)
        }
    );
    prove!(|app: AppHandle,
            state: State<'_, AppState>,
            camera_id: String,
            preset: CameraPreset| {
        crate::commands::preset_commands::save_preset_v2(app, state, camera_id, preset)
    });
}

#[test]
fn ptz_command_futures_are_send() {
    prove!(|state: State<'_, AppState>, camera_id: Option<String>| {
        crate::commands::ptz_commands::get_last_ptz_pose(state, camera_id)
    });
    prove!(|state: State<'_, AppState>, scale: f64| {
        crate::commands::ptz_commands::set_ui_ptz_speed_scale(state, scale)
    });
    prove!(
        |state: State<'_, AppState>| crate::commands::ptz_commands::get_ui_ptz_speed_scale(state)
    );
    prove!(|state: State<'_, AppState>, armed: bool| {
        crate::commands::ptz_commands::set_ptz_input_armed(state, armed)
    });
    prove!(
        |state: State<'_, AppState>, pan: f64, tilt: f64, zoom: f64| {
            crate::commands::ptz_commands::set_manual_ptz_axes(state, pan, tilt, zoom)
        }
    );
    prove!(
        |state: State<'_, AppState>| crate::commands::ptz_commands::clear_manual_ptz_axes(state)
    );
    prove!(|app: AppHandle,
            state: State<'_, AppState>,
            pan: f64,
            tilt: f64,
            zoom: f64,
            speed: f64| {
        crate::commands::ptz_commands::send_ptz_one_shot(app, state, pan, tilt, zoom, speed)
    });
    prove!(|state: State<'_, AppState>| crate::commands::ptz_commands::send_ptz_stop(state));
    prove!(
        |app: AppHandle, state: State<'_, AppState>, action: String| {
            crate::commands::ptz_commands::dispatch_button_action(app, state, action)
        }
    );
    prove!(
        |state: State<'_, AppState>, camera_id: String, preset_number: u32| {
            crate::commands::ptz_commands::recall_preset(state, camera_id, preset_number)
        }
    );
    prove!(|state: State<'_, AppState>, command: Vec<u8>| {
        crate::commands::ptz_commands::send_raw_command(state, command)
    });
    prove!(|state: State<'_, AppState>| crate::commands::ptz_commands::export_cameras(state));
    prove!(|app: AppHandle, state: State<'_, AppState>| {
        crate::commands::ptz_commands::start_ptz_control(app, state)
    });
    prove!(|state: State<'_, AppState>| crate::commands::ptz_commands::stop_ptz_control(state));
    prove!(|app: AppHandle, state: State<'_, AppState>, json: String| {
        crate::commands::ptz_commands::import_cameras(app, state, json)
    });
}

#[test]
fn uvc_image_command_futures_are_send() {
    prove!(|state: State<'_, AppState>,
            camera_id: Option<String>,
            device_name: Option<String>,
            device_index: Option<u32>| {
        crate::commands::uvc_image_commands::get_uvc_image_caps(
            state,
            camera_id,
            device_name,
            device_index,
        )
    });
    prove!(|state: State<'_, AppState>,
            camera_id: Option<String>,
            device_name: Option<String>,
            device_index: Option<u32>,
            prop_id: String,
            value: i32,
            auto: Option<bool>| {
        crate::commands::uvc_image_commands::set_uvc_image_prop(
            state,
            camera_id,
            device_name,
            device_index,
            prop_id,
            value,
            auto,
        )
    });
}

#[test]
fn video_command_futures_are_send() {
    prove!(|app: AppHandle,
            webview: tauri::Webview,
            state: State<'_, AppState>,
            camera_id: String,
            on_frame: Channel<Vec<u8>>| {
        crate::commands::video_commands::start_video(app, webview, state, camera_id, on_frame)
    });
    prove!(|| crate::commands::video_commands::list_ndi_sources_cmd());
    prove!(
        |app: AppHandle, state: State<'_, AppState>, camera_id: String, lease: VideoLease| {
            crate::commands::video_commands::stop_video(app, state, camera_id, lease)
        }
    );
    prove!(|| crate::commands::video_commands::list_webcam_devices());
    prove!(|index: u32| crate::commands::video_commands::get_webcam_resolutions(index));
    prove!(
        |state: State<'_, AppState>, camera_id: String, width: u32, height: u32| {
            crate::commands::video_commands::set_camera_desired_resolution(
                state, camera_id, width, height, None,
            )
        }
    );
    prove!(
        |state: State<'_, AppState>, camera_id: String, mode: String| {
            crate::commands::video_commands::set_camera_capture_mode(state, camera_id, mode, None)
        }
    );
    prove!(|app: AppHandle,
            state: State<'_, AppState>,
            device_index: u32,
            device_name: Option<String>,
            width: u32,
            height: u32,
            frame_rate: u32,
            on_frame: Channel<Vec<u8>>| {
        crate::commands::video_commands::start_video_preview(
            app,
            state,
            device_index,
            device_name,
            width,
            height,
            frame_rate,
            on_frame,
        )
    });
    prove!(|state: State<'_, AppState>, token: Option<u64>| {
        crate::commands::video_commands::stop_video_preview(state, token)
    });
}
