#![deny(clippy::await_holding_lock)]
#![deny(clippy::disallowed_methods)]

#[cfg(test)]
mod send_asserts;

mod commands;
mod events;
mod logging;
mod models;
mod services;
mod startup;
mod state;
mod transports;
mod video;

use std::sync::Arc;
use std::time::Duration;

use state::AppState;

/// Handle of the §8.4 reconnect loop; aborted on window close (shutdown).
struct ReconnectLoop(std::sync::Mutex<Option<tauri::async_runtime::JoinHandle<()>>>);
use tauri::Manager;

use crate::models::CameraProtocol;
use crate::transports::NdiControlTransport;
use crate::transports::ObsbotOscTransport;
use crate::transports::UvcControlTransport;
use crate::transports::ViscaSerialTransport;
use crate::transports::ViscaUdpTransport;

fn obsbot_osc_factory() -> crate::transports::TransportFactory {
    Arc::new(|settings: crate::models::ControlConnectionSettings| {
        Box::pin(async move {
            let transport = ObsbotOscTransport::from_settings(&settings).await?;
            Ok(Box::new(transport) as Box<dyn crate::transports::CameraTransport>)
        })
    })
}

fn visca_serial_factory() -> crate::transports::TransportFactory {
    Arc::new(|settings: crate::models::ControlConnectionSettings| {
        Box::pin(async move {
            let transport = ViscaSerialTransport::from_settings(&settings).await?;
            Ok(Box::new(transport) as Box<dyn crate::transports::CameraTransport>)
        })
    })
}

fn uvc_control_factory() -> crate::transports::TransportFactory {
    Arc::new(|settings: crate::models::ControlConnectionSettings| {
        Box::pin(async move {
            let transport = UvcControlTransport::from_settings(&settings).await?;
            Ok(Box::new(transport) as Box<dyn crate::transports::CameraTransport>)
        })
    })
}

fn ndi_control_factory() -> crate::transports::TransportFactory {
    Arc::new(|settings: crate::models::ControlConnectionSettings| {
        Box::pin(async move {
            let transport = NdiControlTransport::from_settings(&settings).await?;
            Ok(Box::new(transport) as Box<dyn crate::transports::CameraTransport>)
        })
    })
}

fn visca_udp_factory() -> crate::transports::TransportFactory {
    Arc::new(|settings: crate::models::ControlConnectionSettings| {
        Box::pin(async move {
            let transport = ViscaUdpTransport::from_settings(&settings).await?;
            Ok(Box::new(transport) as Box<dyn crate::transports::CameraTransport>)
        })
    })
}

/// Start HID/gilrs only after the UI has painted (or after a safety timeout).
/// Running SetupAPI enumeration during WebView boot freezes first paint on many machines.
fn start_input_service(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let button_action_service = std::sync::Arc::new(
        crate::services::ButtonActionService::new(app.clone())
    );
    state.input_service.read().expect("input service lock").start(
        app.clone(),
        state.active_profiles.clone(),
        state.configured_controller_names.clone(),
        state.joystick_values.clone(),
        button_action_service,
    );
    // Keep PTZ loop in sync with input fallback path.
    state
        .ptz_controller
        .read()
        .expect("ptz controller lock")
        .start(app.clone());
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    startup::mark_process_start();

    // Quiet high-volume HID discovery logs during cold start (use RUST_LOG=debug to see them).
    // File logs go to ~/.argus/logs (injected home), not the Tauri app log dir.
    // File logs go to ~/.argus/logs (injected home), not the Tauri app log dir.
    // Falls back to console-only if that dir can't be opened.
    if let Some(guard) = crate::logging::init_logging(&crate::logging::user_home_dir()) {
        crate::logging::install_guard(guard);
    }

    startup::log_milestone("tracing_ready");

    let app_state = AppState::default();
    {
        let mut registry = app_state
            .transport_registry
            .write()
            .expect("transport registry lock");
        registry.register(CameraProtocol::ViscaUdp, visca_udp_factory());
        registry.register(CameraProtocol::ViscaSerial, visca_serial_factory());
        registry.register(CameraProtocol::ObsbotOsc, obsbot_osc_factory());
        registry.register(CameraProtocol::Uvc, uvc_control_factory());
        registry.register(CameraProtocol::Ndi, ndi_control_factory());
    }
    startup::log_milestone("app_state_ready");

    tauri::Builder::default()
        .manage(app_state)
        .setup(|app| {
            startup::log_milestone("tauri_setup");

            // Load persisted cameras + OBS settings from app data dir (not CWD-relative `data/`).
            if let Ok(data_dir) = app.path().app_data_dir() {
                if let Err(e) = std::fs::create_dir_all(&data_dir) {
                    tracing::warn!("Failed to create app data dir: {e}");
                } else {
                    // One-time migrate from legacy src-tauri/data if present and app file missing.
                    let app_file = data_dir.join("CameraSources.json");
                    let legacy = std::path::PathBuf::from("data").join("CameraSources.json");
                    if !app_file.exists() && legacy.exists() {
                        if let Err(e) = std::fs::copy(&legacy, &app_file) {
                            tracing::warn!("Failed to migrate CameraSources.json: {e}");
                        } else {
                            tracing::info!("Migrated CameraSources.json to app data dir");
                        }
                    }
                    match crate::services::CameraManager::load(data_dir.clone()) {
                        Ok(loaded) => {
                            if let Ok(mut mgr) = app.state::<AppState>().camera_manager.write() {
                                let count = loaded.camera_count();
                                mgr.replace_from(loaded);
                                tracing::info!("Loaded {count} camera source(s) from disk");
                            }
                        }
                        Err(e) => {
                            tracing::warn!("Failed to load camera sources: {e}");
                            // Still point empty manager at the correct app data path.
                            if let Ok(mut mgr) = app.state::<AppState>().camera_manager.write() {
                                *mgr = crate::services::CameraManager::new(data_dir.clone());
                            }
                        }
                    }

                    // OBS WebSocket settings (enabled, host, scenes) — best-effort.
                    let obs = app.state::<AppState>().obs_service.clone();
                    let obs_dir = data_dir.clone();
                    tauri::async_runtime::block_on(async move {
                        obs.init_persist(obs_dir).await;
                    });
                }
            }

            // Spec §8.4: 5s auto-reconnect for Error/Disconnected cameras (after camera load).
            {
                use tauri::Emitter;
                let emit_handle = app.handle().clone();
                let reconnect = crate::services::CameraManager::start_reconnect_loop(
                    app.state::<AppState>().camera_manager.clone(),
                    app.state::<AppState>().reconnect_gate.clone(),
                    |control| async move {
                        commands::camera_commands::probe_control_connection(&control).await
                    },
                    move |id, status| {
                        let state = emit_handle.state::<AppState>();
                        commands::camera_commands::on_reconnect_status(&state, id, &status);
                        let _ = emit_handle.emit(
                            crate::events::CAMERA_STATUS_CHANGED,
                            serde_json::json!({ "id": id.to_string(), "status": format!("{status:?}") }),
                        );
                        let apply_handle = emit_handle.clone();
                        crate::services::CameraManager::spawn_reapply_on_reconnect(
                            &status,
                            move || {
                                let handle = apply_handle.clone();
                                async move {
                                    let state = handle.state::<AppState>();
                                    commands::uvc_image_commands::apply_saved_uvc_image(
                                        &state, id,
                                    )
                                    .await;
                                }
                            },
                        );
                    },
                );
                app.manage(ReconnectLoop(std::sync::Mutex::new(Some(reconnect))));
            }

            // Safety net: if the frontend never signals ready (crash / old build),
            // still start input after the cold-start window so controllers work.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                if !handle
                    .state::<AppState>()
                    .input_service
                    .read()
                    .map(|s| s.is_running())
                    .unwrap_or(true)
                {
                    startup::log_milestone("input_fallback_timeout");
                    start_input_service(&handle);
                }
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Destroyed = event {
                // A closed webview never runs CameraFeed cleanup: release its leases.
                if !commands::window_commands::window_close_runs_shutdown(window.label()) {
                    commands::video_commands::release_window_subscribers(
                        window.app_handle(),
                        window.label(),
                    );
                }
                return;
            }
            if let tauri::WindowEvent::CloseRequested { .. } = event {
                // A pop-out close only drops that window's video leases (Destroyed
                // above). Shutting down input and PTZ is the main window's job,
                // and closing main also closes the pop-out.
                if !commands::window_commands::window_close_runs_shutdown(window.label()) {
                    return;
                }
                if let Some(popout) = window
                    .app_handle()
                    .get_webview_window(commands::window_commands::POPOUT_LABEL)
                {
                    let _ = popout.close();
                }
                let state = window.state::<AppState>();
                state.input_service.read().expect("input service lock").stop();
                state
                    .ptz_controller
                    .read()
                    .expect("ptz controller lock")
                    .stop();
                state
                    .patrol_service
                    .read()
                    .expect("patrol service lock")
                    .stop();
                state
                    .latency_monitor_svc
                    .read()
                    .expect("latency monitor lock")
                    .stop();
                state.tracking_service.disable();
                if let Some(reconnect) = window
                    .try_state::<ReconnectLoop>()
                    .and_then(|r| r.0.lock().ok().and_then(|mut h| h.take()))
                {
                    reconnect.abort();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::startup_commands::notify_frontend_ready,
            commands::startup_commands::get_startup_ms,
            commands::camera_commands::get_cameras,
            commands::camera_commands::get_camera,
            commands::camera_commands::add_camera,
            commands::camera_commands::update_camera,
            commands::camera_commands::remove_camera,
            commands::camera_commands::select_active_camera,
            commands::camera_commands::clear_active_camera,
            commands::camera_commands::get_active_camera,
            commands::camera_commands::connect_camera,
            commands::camera_commands::disconnect_camera,
            commands::camera_commands::test_control_connection,
            commands::camera_commands::save_preset,
            commands::camera_commands::delete_preset,
            commands::preset_commands::apply_preset_offset,
            commands::preset_commands::set_preset_offset_from_current,
            commands::preset_commands::clear_preset_offset,
            commands::preset_commands::save_preset_v2,
            commands::ptz_commands::get_last_ptz_pose,
            commands::ptz_commands::set_ui_ptz_speed_scale,
            commands::ptz_commands::get_ui_ptz_speed_scale,
            commands::ptz_commands::set_ptz_input_armed,
            commands::ptz_commands::set_manual_ptz_axes,
            commands::ptz_commands::clear_manual_ptz_axes,
            commands::ptz_commands::send_ptz_one_shot,
            commands::ptz_commands::send_ptz_stop,
            commands::ptz_commands::dispatch_button_action,
            commands::ptz_commands::recall_preset,
            commands::ptz_commands::send_raw_command,
            commands::ptz_commands::export_cameras,
            commands::ptz_commands::import_cameras,
            commands::ptz_commands::start_ptz_control,
            commands::ptz_commands::stop_ptz_control,
            commands::patrol_commands::start_patrol,
            commands::patrol_commands::stop_patrol,
            commands::patrol_commands::is_patrol_running,
            commands::monitoring_commands::toggle_latency_monitor,
            commands::monitoring_commands::is_latency_monitor_running,
            commands::monitoring_memory::get_process_memory,
            commands::uvc_image_commands::get_uvc_image_caps,
            commands::uvc_image_commands::set_uvc_image_prop,
            commands::obs_commands::get_obs_settings,
            commands::obs_commands::set_obs_settings,
            commands::obs_commands::test_obs_connection,
            commands::obs_commands::obs_set_scene_for_camera,
            commands::hotkey_commands::get_hotkey_bindings,
            commands::hotkey_commands::set_hotkey_binding,
            commands::hotkey_commands::clear_hotkey_binding,
            commands::hotkey_commands::reset_hotkey_defaults,
            commands::controller_commands::list_controllers,
            commands::controller_commands::save_controller_profile,
            commands::controller_commands::load_controller_profile,
            commands::controller_commands::has_vendor_profile,
            commands::controller_commands::load_vendor_profile,
            commands::controller_commands::save_vendor_profile,
            commands::controller_commands::list_common_axis_names,
            commands::controller_commands::list_controller_profiles,
            commands::controller_commands::open_profiles_folder,
            commands::controller_commands::set_active_profile,
            commands::controller_commands::clear_active_profile,
            commands::curve_commands::evaluate_curve,
            commands::discovery_commands::start_discovery,
            commands::discovery_commands::stop_discovery,
            commands::discovery_commands::list_serial_ports,
            commands::video_commands::start_video,
            commands::video_commands::stop_video,
            commands::video_commands::start_video_preview,
            commands::video_commands::stop_video_preview,
            commands::video_commands::list_webcam_devices,
            commands::video_commands::list_ndi_sources_cmd,
            commands::video_commands::get_webcam_resolutions,
            commands::video_commands::set_camera_desired_resolution,
            commands::video_commands::set_camera_capture_mode,
            commands::window_commands::open_popout_window,
            commands::tracking_commands::set_tracking_enabled,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
