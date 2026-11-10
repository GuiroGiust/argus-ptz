//! OBSBOT OSC transport — aligned with the proven Argus_PTZ C# implementation
//! (`ObsbotOscControls.cs` / `ObsbotOscTransport.cs`).
//!
//! Protocol notes (OBSBOT WebCam OSC):
//! - Port **16284**
//! - Addresses under `/OBSBOT/WebCam/General/...` (not the incorrect `/OBSBOT/PTZ/...` stubs)
//! - Args typically start with **device index** (int, default 0)
//! - Relative pan/tilt is emulated by stepping absolute gimbal degrees via `SetGimMotorDegree`

use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Instant;

use async_trait::async_trait;
use rosc::{encoder, OscMessage, OscPacket, OscType};
use tracing::{debug, info};

use crate::models::{AppError, ControlConnectionSettings};
use crate::transports::traits::{CameraTransport, TransportResult};

/// Default OBSBOT OSC port.
const OBSBOT_PORT: u16 = 16284;

/// Debounce / min send interval (~20 Hz), matching C# `MinSendIntervalMs`.
const MIN_SEND_INTERVAL_MS: u64 = 50;

/// Max step degrees per relative tick at full speed (C# `MaxStepDegrees`).
const MAX_STEP_DEGREES: f64 = 5.0;

/// Max zoom step per relative tick (C# `MaxStepZoom`).
const MAX_STEP_ZOOM: f64 = 24.0;

const PITCH_MIN: i32 = -90;
const PITCH_MAX: i32 = 90;
const YAW_MIN: i32 = -140;
const YAW_MAX: i32 = 140;
const ZOOM_MIN: i32 = 0;
const ZOOM_MAX: i32 = 100;

/// OBSBOT `SetColorTemperature` valid range (Kelvin) per official OSC definition.
const COLOR_TEMP_MIN_K: i32 = 2800;
const COLOR_TEMP_MAX_K: i32 = 6500;

// Tiny `SetAiMode` — OBSBOT OSC Definition (Tiny 2 family).
// 0 No Tracking, 1 Normal Tracking, 2 Upper Body, 3 Close-up, 4 Headless,
// 5 Lower Body, 6 Desk, 7 Whiteboard, 8 Hand, 9 Group.
const AI_MODE_OFF: i32 = 0;
const AI_MODE_NORMAL_TRACKING: i32 = 1;
const AI_MODE_UPPER_BODY: i32 = 2;
const AI_MODE_GROUP: i32 = 9;

// Tiny `SetTrackingMode`: 0 Headroom, 1 Standard, 2 Motion.
const TRACKING_MODE_HEADROOM: i32 = 0;
const TRACKING_MODE_STANDARD: i32 = 1;
const TRACKING_MODE_MOTION: i32 = 2;

// ── OSC message builders (C# ObsbotOscControls) ─────────────────────────────

fn encode_msg(addr: &str, args: Vec<OscType>) -> Vec<u8> {
    let msg = OscMessage {
        addr: addr.to_string(),
        args,
    };
    let packet = OscPacket::Message(msg);
    encoder::encode(&packet).expect("OSC encode should not fail")
}

fn i(v: i32) -> OscType {
    OscType::Int(v)
}

/// `/OBSBOT/WebCam/General/Connected` — [device]
pub fn build_connect(device: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/Connected",
        vec![i(device)],
    )
}

/// `/OBSBOT/WebCam/General/WakeSleep` — [device, 1=wake / 0=sleep]
pub fn build_wake_sleep(device: i32, wake: bool) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/WakeSleep",
        vec![i(device), i(if wake { 1 } else { 0 })],
    )
}

/// Absolute gimbal: `/OBSBOT/WebCam/General/SetGimMotorDegree` — [device, speed, yaw, pitch]
pub fn build_set_gimbal_motor_degree(device: i32, speed: i32, yaw: i32, pitch: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/SetGimMotorDegree",
        vec![i(device), i(speed), i(yaw), i(pitch)],
    )
}

/// Absolute zoom 0–100: `/OBSBOT/WebCam/General/SetZoom` — [device, value]
pub fn build_set_zoom(device: i32, value: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/SetZoom",
        vec![i(device), i(value.clamp(ZOOM_MIN, ZOOM_MAX))],
    )
}

pub fn build_set_zoom_max(device: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/SetZoomMax",
        vec![i(device), i(0)],
    )
}

pub fn build_set_zoom_min(device: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/SetZoomMin",
        vec![i(device), i(0)],
    )
}

/// Directional gimbal (optional path; relative uses motor-degree stepping).
pub fn build_set_gimbal_up(device: i32, speed: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/SetGimbalUp",
        vec![i(device), i(speed)],
    )
}

pub fn build_set_gimbal_down(device: i32, speed: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/SetGimbalDown",
        vec![i(device), i(speed)],
    )
}

pub fn build_set_gimbal_left(device: i32, speed: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/SetGimbalLeft",
        vec![i(device), i(speed)],
    )
}

pub fn build_set_gimbal_right(device: i32, speed: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/SetGimbalRight",
        vec![i(device), i(speed)],
    )
}

pub fn build_reset_gimbal(device: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/ResetGimbal",
        vec![i(device), i(0)],
    )
}

pub fn build_get_gimbal_pos_info(device: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/GetGimbalPosInfo",
        vec![i(device), i(0)],
    )
}

pub fn build_trigger_preset(device: i32, preset_id: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/Tiny/TriggerPreset",
        vec![i(device), i(preset_id)],
    )
}

pub fn build_set_auto_focus(device: i32, enabled: bool) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/SetAutoFocus",
        vec![i(device), i(if enabled { 1 } else { 0 })],
    )
}

pub fn build_set_exposure_compensate(device: i32, value: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/SetExposureCompensate",
        vec![i(device), i(value)],
    )
}

pub fn build_set_auto_exposure(device: i32, enabled: bool) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/SetAutoExposure",
        vec![i(device), i(if enabled { 1 } else { 0 })],
    )
}

pub fn build_set_auto_white_balance(device: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/SetAutoWhiteBalance",
        vec![i(device), i(1)],
    )
}

pub fn build_set_color_temperature(device: i32, kelvin: i32) -> Vec<u8> {
    let kelvin = kelvin.clamp(COLOR_TEMP_MIN_K, COLOR_TEMP_MAX_K);
    encode_msg(
        "/OBSBOT/WebCam/General/SetColorTemperature",
        vec![i(device), i(kelvin)],
    )
}

/// Parse `White Balance 5600K` → Kelvin, or `None` if not a Kelvin WB action.
pub fn parse_white_balance_kelvin_action(action: &str) -> Option<i32> {
    let rest = action.strip_prefix("White Balance ")?;
    let digits = rest.strip_suffix('K').or_else(|| rest.strip_suffix('k'))?;
    let k: i32 = digits.trim().parse().ok()?;
    Some(k.clamp(COLOR_TEMP_MIN_K, COLOR_TEMP_MAX_K))
}

pub fn build_set_zoom_speed(device: i32, target: i32, speed: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/General/SetZoomSpeed",
        vec![i(device), i(target), i(speed)],
    )
}

pub fn build_set_ai_mode(device: i32, mode: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/Tiny/SetAiMode",
        vec![i(device), i(mode)],
    )
}

pub fn build_set_tracking_mode(device: i32, mode: i32) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/Tiny/SetTrackingMode",
        vec![i(device), i(mode)],
    )
}

pub fn build_toggle_ai_lock(device: i32, lock_target: bool) -> Vec<u8> {
    encode_msg(
        "/OBSBOT/WebCam/Tiny/ToggleAILock",
        vec![i(device), i(if lock_target { 1 } else { 0 })],
    )
}

// ── Transport state ─────────────────────────────────────────────────────────

#[derive(Debug)]
struct OscMotionState {
    connected: bool,
    current_pitch: i32,
    current_yaw: i32,
    target_pitch: f64,
    target_yaw: f64,
    current_zoom: f64,
    target_zoom: f64,
    /// Exposure compensate step (C# int; typical OBSBOT range ~ -7..7).
    exposure_comp: i32,
    last_send_pan_tilt: Option<Instant>,
    last_send_zoom: Option<Instant>,
    last_pan: f64,
    last_tilt: f64,
    last_zoom: f64,
}

impl Default for OscMotionState {
    fn default() -> Self {
        Self {
            connected: false,
            current_pitch: 0,
            current_yaw: 0,
            target_pitch: 0.0,
            target_yaw: 0.0,
            current_zoom: 0.0,
            target_zoom: 0.0,
            exposure_comp: 0,
            last_send_pan_tilt: None,
            last_send_zoom: None,
            last_pan: 0.0,
            last_tilt: 0.0,
            last_zoom: 0.0,
        }
    }
}

/// OSC-SLOT-OFFSET: `recall_preset` treats focus 1..8 as a Tiny hw slot, which ignores
/// the New Center offset. With a non-zero offset, drop the slot so the absolute
/// `stored + offset` pose is sent; offset 0 keeps the hardware TriggerPreset.
pub fn recall_focus(focus: f64, offset: (f64, f64, f64)) -> f64 {
    if offset == (0.0, 0.0, 0.0) {
        focus
    } else {
        0.0
    }
}

/// OBSBOT OSC transport (UDP port 16284).
#[derive(Debug)]
pub struct ObsbotOscTransport {
    socket: tokio::sync::Mutex<tokio::net::UdpSocket>,
    target_addr: SocketAddr,
    device: i32,
    state: Mutex<OscMotionState>,
}

impl ObsbotOscTransport {
    pub async fn new(bind_addr: SocketAddr, target_addr: SocketAddr) -> TransportResult<Self> {
        Self::new_with_device(bind_addr, target_addr, 0).await
    }

    pub async fn new_with_device(
        bind_addr: SocketAddr,
        target_addr: SocketAddr,
        device: i32,
    ) -> TransportResult<Self> {
        let socket = tokio::net::UdpSocket::bind(bind_addr)
            .await
            .map_err(|e| AppError::UdpError(format!("Failed to bind UDP socket: {e}")))?;

        // UDP "connect" only sets default peer (same as C# UdpClient(ip, port)).
        socket
            .connect(target_addr)
            .await
            .map_err(|e| AppError::UdpError(format!("Failed to connect UDP socket: {e}")))?;

        info!(
            target = %target_addr,
            local = %socket.local_addr().map_or_else(|_| "?".into(), |a| a.to_string()),
            device,
            "ObsbotOscTransport created"
        );

        Ok(Self {
            socket: tokio::sync::Mutex::new(socket),
            target_addr,
            device,
            state: Mutex::new(OscMotionState::default()),
        })
    }

    pub async fn from_settings(settings: &ControlConnectionSettings) -> TransportResult<Self> {
        let port = if settings.port > 0 {
            settings.port
        } else {
            OBSBOT_PORT
        };

        if settings.ip_address.trim().is_empty() {
            return Err(AppError::UdpError(
                "OBSBOT OSC requires an IP address".into(),
            ));
        }

        let bind_addr: SocketAddr = "0.0.0.0:0"
            .parse()
            .map_err(|e| AppError::UdpError(format!("Invalid bind address: {e}")))?;

        let target_addr: SocketAddr = format!("{}:{}", settings.ip_address.trim(), port)
            .parse()
            .map_err(|e| {
                AppError::UdpError(format!(
                    "Invalid target address {}:{}: {e}",
                    settings.ip_address, port
                ))
            })?;

        // Optional: parse device index from serial_port if numeric (legacy convenience).
        let device = settings
            .serial_port
            .trim()
            .parse::<i32>()
            .unwrap_or(0)
            .max(0);

        Self::new_with_device(bind_addr, target_addr, device).await
    }

    async fn send_raw(&self, packet: &[u8]) -> TransportResult<()> {
        let socket = self.socket.lock().await;
        socket
            .send(packet)
            .await
            .map_err(|e| AppError::UdpError(format!("Failed to send OSC packet: {e}")))?;
        debug!(
            target = %self.target_addr,
            len = packet.len(),
            "OSC packet sent"
        );
        Ok(())
    }

    /// C# `EnsureConnectedAsync`: Connected + Wake.
    async fn ensure_connected(&self) -> TransportResult<()> {
        let need = {
            let st = self.state.lock().expect("obsbot state");
            !st.connected
        };
        if !need {
            return Ok(());
        }

        self.send_raw(&build_connect(self.device)).await?;
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        // Wake: C# SetSleep(0, false) → wake=true → arg 1
        self.send_raw(&build_wake_sleep(self.device, true)).await?;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        let mut st = self.state.lock().expect("obsbot state");
        st.connected = true;
        info!(device = self.device, "OBSBOT OSC session connected + wake");
        Ok(())
    }

    fn within_interval(last: Option<Instant>, min_ms: u64) -> bool {
        last.map(|t| t.elapsed().as_millis() < min_ms as u128)
            .unwrap_or(false)
    }

    /// Discrete camera actions using **Controller Remap** names (`DEFAULT_ACTIONS`).
    ///
    /// Maps app/controller action strings to OBSBOT WebCam OSC (C# `ObsbotOscControls`).
    pub async fn apply_controller_action(&self, action: &str) -> TransportResult<()> {
        self.ensure_connected().await?;
        let device = self.device;

        match action {
            "Auto Focus" => {
                self.send_raw(&build_set_auto_focus(device, true)).await?;
            }
            // No continuous focus OSC on Tiny; leave AF off for manual-style use.
            "Focus Near" | "Focus Far" => {
                self.send_raw(&build_set_auto_focus(device, false)).await?;
            }
            "Auto Exposure" => {
                self.send_raw(&build_set_auto_exposure(device, true)).await?;
            }
            "Exposure Up" => {
                let value = {
                    let mut st = self.state.lock().expect("obsbot state");
                    st.exposure_comp = (st.exposure_comp + 1).clamp(-7, 7);
                    st.exposure_comp
                };
                self.send_raw(&build_set_exposure_compensate(device, value))
                    .await?;
            }
            "Exposure Down" => {
                let value = {
                    let mut st = self.state.lock().expect("obsbot state");
                    st.exposure_comp = (st.exposure_comp - 1).clamp(-7, 7);
                    st.exposure_comp
                };
                self.send_raw(&build_set_exposure_compensate(device, value))
                    .await?;
            }
            "White Balance One Shot" => {
                self.send_raw(&build_set_auto_white_balance(device)).await?;
            }
            other if other.starts_with("White Balance ") => {
                let Some(kelvin) = parse_white_balance_kelvin_action(other) else {
                    return Err(AppError::Internal(format!(
                        "OBSBOT OSC has no mapping for action '{other}'"
                    )));
                };
                self.send_raw(&build_set_color_temperature(device, kelvin))
                    .await?;
            }
            "AI Mode Off" => {
                self.send_raw(&build_set_ai_mode(device, AI_MODE_OFF)).await?;
            }
            "AI Mode Normal Tracking" | "AI Mode Human Tracking" => {
                // "Human Tracking" alias kept for architecture draft naming.
                self.send_raw(&build_set_ai_mode(device, AI_MODE_NORMAL_TRACKING))
                    .await?;
            }
            "AI Mode Upper Body" => {
                self.send_raw(&build_set_ai_mode(device, AI_MODE_UPPER_BODY))
                    .await?;
            }
            "AI Mode Group" => {
                self.send_raw(&build_set_ai_mode(device, AI_MODE_GROUP))
                    .await?;
            }
            "Tracking Mode Headroom" => {
                self.send_raw(&build_set_tracking_mode(device, TRACKING_MODE_HEADROOM))
                    .await?;
            }
            "Tracking Mode Standard" => {
                self.send_raw(&build_set_tracking_mode(device, TRACKING_MODE_STANDARD))
                    .await?;
            }
            "Tracking Mode Motion" => {
                self.send_raw(&build_set_tracking_mode(device, TRACKING_MODE_MOTION))
                    .await?;
            }
            "AI Lock On" => {
                self.send_raw(&build_toggle_ai_lock(device, true)).await?;
            }
            "AI Lock Off" => {
                self.send_raw(&build_toggle_ai_lock(device, false)).await?;
            }
            "Reset Camera Position" => {
                self.send_raw(&build_reset_gimbal(device)).await?;
                {
                    let mut st = self.state.lock().expect("obsbot state");
                    st.current_yaw = 0;
                    st.current_pitch = 0;
                    st.target_yaw = 0.0;
                    st.target_pitch = 0.0;
                    st.current_zoom = 0.0;
                    st.target_zoom = 0.0;
                }
            }
            other if other.starts_with("Preset Load ") => {
                let num: i32 = other
                    .trim_start_matches("Preset Load ")
                    .parse()
                    .map_err(|_| {
                        AppError::Internal(format!("Invalid preset number in action: {other}"))
                    })?;
                // C# TriggerPreset uses 0-based preset id; remap uses 1–8.
                let slot = (num - 1).max(0);
                self.send_raw(&build_trigger_preset(device, slot)).await?;
                {
                    let mut st = self.state.lock().expect("obsbot state");
                    st.current_yaw = 0;
                    st.current_pitch = 0;
                    st.target_yaw = 0.0;
                    st.target_pitch = 0.0;
                    st.current_zoom = 0.0;
                    st.target_zoom = 0.0;
                }
            }
            other => {
                return Err(AppError::Internal(format!(
                    "OBSBOT OSC has no mapping for action '{other}'"
                )));
            }
        }

        info!(%action, device, "OBSBOT controller action applied");
        Ok(())
    }

    /// Hardware preset slot (0-based), Tiny `TriggerPreset`.
    /// After sending, resets internal state to (0, 0, 0) since the camera's
    /// onboard preset coordinates are not knowable via OSC and we cannot
    /// read them back (GetGimbalPosInfo is rejected per design doc).
    pub async fn trigger_preset_slot(&self, slot_zero_based: i32) -> TransportResult<()> {
        self.ensure_connected().await?;
        self.send_raw(&build_trigger_preset(self.device, slot_zero_based.max(0)))
            .await?;
        {
            let mut st = self.state.lock().expect("obsbot state");
            st.current_yaw = 0;
            st.current_pitch = 0;
            st.target_yaw = 0.0;
            st.target_pitch = 0.0;
            st.current_zoom = 0.0;
            st.target_zoom = 0.0;
        }
        Ok(())
    }
}

#[async_trait]
impl CameraTransport for ObsbotOscTransport {
    async fn send_async(&self, command: Vec<u8>, delay_ms: u64) -> TransportResult<()> {
        if delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        }
        self.send_raw(&command).await
    }

    async fn send_pan_tilt_relative(
        &self,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()> {
        self.ensure_connected().await?;

        let pan = pan.clamp(-1.0, 1.0);
        let tilt = tilt.clamp(-1.0, 1.0);
        let speed = speed.clamp(0.0, 1.0);

        // Snapshot + mutate under lock (short; no await while held).
        let packet = {
            let mut st = self.state.lock().expect("obsbot state");

            if Self::within_interval(st.last_send_pan_tilt, MIN_SEND_INTERVAL_MS) {
                return Ok(());
            }

            // Idle with previous idle → no-op (C# early return).
            if pan.abs() < 0.01
                && tilt.abs() < 0.01
                && st.last_pan.abs() < 0.01
                && st.last_tilt.abs() < 0.01
            {
                return Ok(());
            }

            st.last_send_pan_tilt = Some(Instant::now());
            st.last_pan = pan;
            st.last_tilt = tilt;

            // Stop: no absolute hold send (C# returns without command).
            if pan.abs() < 0.01 && tilt.abs() < 0.01 {
                return Ok(());
            }

            // C#: oscSpeed = speed * 90 (0–90). Min 1 when moving so steps are non-zero.
            let osc_speed = (speed * 90.0).round().clamp(1.0, 90.0) as i32;

            // C# sign invert: deltaYaw = -pan * ..., deltaPitch = -tilt * ...
            // pan/tilt are full [-1,1] axes (same as controller loop); speed is separate.
            let mut delta_yaw = -pan * (osc_speed as f64) * MAX_STEP_DEGREES / 90.0;
            let mut delta_pitch = -tilt * (osc_speed as f64) * MAX_STEP_DEGREES / 90.0;

            // Ensure at least 1° of motion on each driven axis so integer gimbal
            // targets advance (one-shot UI ticks would otherwise round to no-op).
            if pan.abs() > 0.01 && delta_yaw.abs() < 1.0 {
                delta_yaw = if pan > 0.0 { -1.0 } else { 1.0 };
            }
            if tilt.abs() > 0.01 && delta_pitch.abs() < 1.0 {
                delta_pitch = if tilt > 0.0 { -1.0 } else { 1.0 };
            }

            st.target_yaw = (st.target_yaw + delta_yaw).clamp(YAW_MIN as f64, YAW_MAX as f64);
            st.target_pitch =
                (st.target_pitch + delta_pitch).clamp(PITCH_MIN as f64, PITCH_MAX as f64);

            let target_yaw = st.target_yaw.round() as i32;
            let target_pitch = st.target_pitch.round() as i32;

            if st.current_yaw == target_yaw && st.current_pitch == target_pitch {
                return Ok(());
            }

            st.current_yaw = target_yaw;
            st.current_pitch = target_pitch;

            debug!(
                pan,
                tilt,
                speed,
                osc_speed,
                target_yaw,
                target_pitch,
                "OBSBOT relative pan/tilt step"
            );

            Some(build_set_gimbal_motor_degree(
                self.device,
                osc_speed,
                target_yaw,
                target_pitch,
            ))
        };

        if let Some(pkt) = packet {
            self.send_raw(&pkt).await?;
        }
        Ok(())
    }

    async fn send_zoom_relative(&self, zoom: f64, speed: f64) -> TransportResult<()> {
        self.ensure_connected().await?;

        let zoom = zoom.clamp(-1.0, 1.0);
        let speed = speed.clamp(0.0, 1.0);

        let packet = {
            let mut st = self.state.lock().expect("obsbot state");

            if Self::within_interval(st.last_send_zoom, MIN_SEND_INTERVAL_MS) {
                return Ok(());
            }

            if zoom.abs() < 0.01 && st.last_zoom.abs() < 0.01 {
                return Ok(());
            }

            st.last_send_zoom = Some(Instant::now());
            st.last_zoom = zoom;

            if zoom.abs() < 0.01 {
                return Ok(());
            }

            // C#: oscSpeed = speed * 11 (0–11). Min 1 when zooming.
            let osc_speed = (speed * 11.0).round().clamp(1.0, 11.0);
            let mut delta_zoom = zoom * osc_speed * MAX_STEP_ZOOM / 90.0;
            if delta_zoom.abs() < 1.0 {
                delta_zoom = if zoom > 0.0 { 1.0 } else { -1.0 };
            }
            st.target_zoom = (st.target_zoom + delta_zoom).clamp(ZOOM_MIN as f64, ZOOM_MAX as f64);
            st.current_zoom = st.target_zoom;

            build_set_zoom(self.device, st.target_zoom.round() as i32)
        };

        self.send_raw(&packet).await
    }

    async fn send_pan_tilt_absolute(
        &self,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()> {
        self.ensure_connected().await?;

        let pan = pan.clamp(-1.0, 1.0);
        let tilt = tilt.clamp(-1.0, 1.0);
        let speed = speed.clamp(0.0, 1.0);

        // C#: yaw = pan * 140, pitch = tilt * 90
        let target_yaw = (pan * 140.0)
            .round()
            .clamp(YAW_MIN as f64, YAW_MAX as f64) as i32;
        let target_pitch = (tilt * 90.0)
            .round()
            .clamp(PITCH_MIN as f64, PITCH_MAX as f64) as i32;
        let osc_speed = (speed * 90.0).round().max(0.0) as i32;

        {
            let mut st = self.state.lock().expect("obsbot state");
            st.target_yaw = target_yaw as f64;
            st.target_pitch = target_pitch as f64;
            st.current_yaw = target_yaw;
            st.current_pitch = target_pitch;
        }

        self.send_raw(&build_set_gimbal_motor_degree(
            self.device,
            osc_speed,
            target_yaw,
            target_pitch,
        ))
        .await
    }

    async fn send_zoom_absolute(&self, zoom: f64, _speed: f64) -> TransportResult<()> {
        self.ensure_connected().await?;

        // Accept both [-1,1] and [0,1] style: map to 0–100.
        let target = if zoom < 0.0 {
            (((zoom + 1.0) * 0.5) * 100.0).round() as i32
        } else if zoom <= 1.0 {
            (zoom * 100.0).round() as i32
        } else {
            zoom.round() as i32
        }
        .clamp(ZOOM_MIN, ZOOM_MAX);

        {
            let mut st = self.state.lock().expect("obsbot state");
            st.target_zoom = target as f64;
            st.current_zoom = target as f64;
        }

        self.send_raw(&build_set_zoom(self.device, target)).await
    }

    async fn recall_preset(
        &self,
        pan: f64,
        tilt: f64,
        zoom: f64,
        focus: f64,
    ) -> TransportResult<()> {
        // If focus encodes a Tiny preset slot (1–8), use hardware TriggerPreset.
        // UI/controller "Preset Load N" prefers this path via apply_controller_action;
        // this branch supports callers that pack slot into focus.
        if (1.0..=8.0).contains(&focus) && focus.fract().abs() < f64::EPSILON {
            let slot = (focus as i32) - 1;
            return self.trigger_preset_slot(slot).await;
        }
        // Fallback: absolute pan/tilt + zoom (C# RecallPresetAsync software path).
        self.send_pan_tilt_absolute(pan, tilt, 1.0).await?;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        self.send_zoom_absolute(zoom, 1.0).await
    }

    async fn send_command(&self, command: Vec<u8>) -> TransportResult<()> {
        self.send_raw(&command).await
    }

    fn seed_pose(&self, pan: f64, tilt: f64, zoom: f64) {
        let pan = pan.clamp(-1.0, 1.0);
        let tilt = tilt.clamp(-1.0, 1.0);
        // Zoom stored as [0,1]; also accept [-1,1] bipolar.
        let zoom_01 = if zoom < 0.0 {
            ((zoom + 1.0) * 0.5).clamp(0.0, 1.0)
        } else {
            zoom.clamp(0.0, 1.0)
        };
        let yaw = (pan * 140.0)
            .round()
            .clamp(YAW_MIN as f64, YAW_MAX as f64) as i32;
        let pitch = (tilt * 90.0)
            .round()
            .clamp(PITCH_MIN as f64, PITCH_MAX as f64) as i32;
        let z = (zoom_01 * 100.0)
            .round()
            .clamp(ZOOM_MIN as f64, ZOOM_MAX as f64);
        let mut st = self.state.lock().expect("obsbot state");
        st.current_yaw = yaw;
        st.current_pitch = pitch;
        st.target_yaw = yaw as f64;
        st.target_pitch = pitch as f64;
        st.current_zoom = z;
        st.target_zoom = z;
        debug!(yaw, pitch, zoom = z, "OBSBOT pose seeded");
    }

    fn current_pose(&self) -> Option<(f64, f64, f64)> {
        let st = self.state.lock().expect("obsbot state");
        // Inverse of absolute mapping: pan = yaw/140, tilt = pitch/90, zoom = z/100 in [0,1]
        let pan = (st.current_yaw as f64 / 140.0).clamp(-1.0, 1.0);
        let tilt = (st.current_pitch as f64 / 90.0).clamp(-1.0, 1.0);
        let zoom = (st.current_zoom / 100.0).clamp(0.0, 1.0);
        Some((pan, tilt, zoom))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_address_matches_csharp() {
        let bytes = build_connect(0);
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("OBSBOT/WebCam/General/Connected\0") || s.contains("Connected"));
        assert_eq!(bytes[0], b'/');
    }

    #[test]
    fn gimbal_motor_degree_address_matches_csharp() {
        let bytes = build_set_gimbal_motor_degree(0, 45, 10, -5);
        let s = String::from_utf8_lossy(&bytes);
        assert!(
            s.contains("SetGimMotorDegree"),
            "expected SetGimMotorDegree in {s:?}"
        );
    }

    #[test]
    fn set_zoom_address_matches_csharp() {
        let bytes = build_set_zoom(0, 50);
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("SetZoom"));
    }

    #[test]
    fn wake_sleep_args() {
        let wake = build_wake_sleep(0, true);
        let sleep = build_wake_sleep(0, false);
        assert_ne!(wake, sleep);
        assert!(String::from_utf8_lossy(&wake).contains("WakeSleep"));
    }

    #[test]
    fn directional_helpers_exist() {
        assert!(!build_set_gimbal_up(0, 50).is_empty());
        assert!(!build_set_gimbal_left(0, 0).is_empty());
        assert!(!build_reset_gimbal(0).is_empty());
    }

    #[test]
    fn color_temperature_address_and_clamp() {
        let bytes = build_set_color_temperature(0, 5600);
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("SetColorTemperature"), "{s:?}");
        // Out-of-range clamped still encodes (no panic).
        let lo = build_set_color_temperature(0, 1000);
        let hi = build_set_color_temperature(0, 9000);
        assert!(!lo.is_empty() && !hi.is_empty());
    }

    #[test]
    fn parse_white_balance_kelvin_action_ok() {
        assert_eq!(parse_white_balance_kelvin_action("White Balance 3200K"), Some(3200));
        assert_eq!(parse_white_balance_kelvin_action("White Balance 6500K"), Some(6500));
        assert_eq!(
            parse_white_balance_kelvin_action("White Balance 2000K"),
            Some(COLOR_TEMP_MIN_K)
        );
        assert!(parse_white_balance_kelvin_action("White Balance One Shot").is_none());
        assert!(parse_white_balance_kelvin_action("Auto Focus").is_none());
    }

    #[test]
    fn ai_and_tracking_builders_encode() {
        let ai = build_set_ai_mode(0, AI_MODE_NORMAL_TRACKING);
        assert!(String::from_utf8_lossy(&ai).contains("SetAiMode"));
        let tr = build_set_tracking_mode(0, TRACKING_MODE_STANDARD);
        assert!(String::from_utf8_lossy(&tr).contains("SetTrackingMode"));
        let lock = build_toggle_ai_lock(0, true);
        assert!(String::from_utf8_lossy(&lock).contains("ToggleAILock"));
        let awb = build_set_auto_white_balance(0);
        assert!(String::from_utf8_lossy(&awb).contains("SetAutoWhiteBalance"));
    }

    #[test]
    fn product_action_strings_have_builders() {
        // SSOT strings used by DEFAULT_ACTIONS / CAMERA_CONTROL_ACTION_GROUPS.
        assert!(String::from_utf8_lossy(&build_set_auto_white_balance(0)).contains("SetAutoWhiteBalance"));
        assert!(String::from_utf8_lossy(&build_set_color_temperature(0, 5600)).contains("SetColorTemperature"));
        assert!(String::from_utf8_lossy(&build_set_ai_mode(0, AI_MODE_OFF)).contains("SetAiMode"));
        assert!(String::from_utf8_lossy(&build_set_ai_mode(0, AI_MODE_GROUP)).contains("SetAiMode"));
        assert!(String::from_utf8_lossy(&build_set_tracking_mode(0, TRACKING_MODE_MOTION)).contains("SetTrackingMode"));
        assert!(String::from_utf8_lossy(&build_toggle_ai_lock(0, false)).contains("ToggleAILock"));
        assert_eq!(parse_white_balance_kelvin_action("White Balance 5600K"), Some(5600));
        assert_eq!(parse_white_balance_kelvin_action("White Balance 4300K"), Some(4300));
    }

    #[tokio::test]
    async fn from_settings_empty_ip_fails() {
        let settings = ControlConnectionSettings {
            ip_address: String::new(),
            port: OBSBOT_PORT,
            protocol: crate::models::CameraProtocol::ObsbotOsc,
            ..Default::default()
        };
        let result = ObsbotOscTransport::from_settings(&settings).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn from_settings_valid_ip_constructs() {
        let settings = ControlConnectionSettings {
            ip_address: "127.0.0.1".into(),
            port: OBSBOT_PORT,
            protocol: crate::models::CameraProtocol::ObsbotOsc,
            ..Default::default()
        };
        let result = ObsbotOscTransport::from_settings(&settings).await;
        assert!(result.is_ok());
    }

    /// Recall through a local UDP "camera" and return the OSC addresses it received.
    async fn recall_via_mock(
        stored: (f64, f64, f64),
        focus: f64,
        offset: (f64, f64, f64),
    ) -> (Vec<String>, Option<(f64, f64, f64)>) {
        let cam = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let t = ObsbotOscTransport::new(
            "127.0.0.1:0".parse().unwrap(),
            cam.local_addr().unwrap(),
        )
        .await
        .unwrap();
        let (p, tl, z) =
            crate::services::preset_math::apply_preset_offset(stored.0, stored.1, stored.2, offset);
        t.recall_preset(p, tl, z, recall_focus(focus, offset))
            .await
            .unwrap();
        let mut addrs = Vec::new();
        let mut buf = [0u8; 1024];
        while let Ok(Ok(n)) =
            tokio::time::timeout(std::time::Duration::from_millis(50), cam.recv(&mut buf)).await
        {
            if let Ok(OscPacket::Message(m)) = rosc::decoder::decode(&buf[..n]) {
                addrs.push(m.addr);
            }
        }
        (addrs, t.current_pose())
    }

    #[tokio::test]
    async fn hw_slot_recall_zero_offset_uses_trigger_preset() {
        let (addrs, _) = recall_via_mock((0.5, 0.2, 0.3), 3.0, (0.0, 0.0, 0.0)).await;
        assert!(addrs.iter().any(|a| a.ends_with("TriggerPreset")), "{addrs:?}");
        assert!(!addrs.iter().any(|a| a.ends_with("SetGimMotorDegree")), "{addrs:?}");
    }

    #[tokio::test]
    async fn hw_slot_recall_with_offset_lands_on_stored_plus_offset() {
        let (addrs, pose) = recall_via_mock((0.5, 0.2, 0.3), 3.0, (-0.2, 0.1, 0.1)).await;
        assert!(!addrs.iter().any(|a| a.ends_with("TriggerPreset")), "{addrs:?}");
        assert!(addrs.iter().any(|a| a.ends_with("SetGimMotorDegree")), "{addrs:?}");
        let (p, t, z) = pose.unwrap();
        // OSC degrees round to 1/140 pan, 1/90 tilt, 1/100 zoom.
        assert!((p - 0.3).abs() < 0.01, "pan {p}");
        assert!((t - 0.3).abs() < 0.012, "tilt {t}");
        assert!((z - 0.4).abs() < 0.011, "zoom {z}");
    }
}
