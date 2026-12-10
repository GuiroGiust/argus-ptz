//! UVC / USB PTZ control transport (`CameraProtocol::Uvc`).
//!
//! Windows: DirectShow `IAMCameraControl` (pan/tilt/zoom).
//! Other OS: compile-time stub returning a clear error.

use std::time::Duration;

use async_trait::async_trait;
use tracing::info;

use crate::models::{AppError, ControlConnectionSettings};
#[cfg(test)]
use crate::models::UvcSettings;
use crate::transports::traits::{CameraTransport, TransportResult};

/// Integer UVC control range; maps normalized `[-1, 1]` to device units and back.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug)]
struct PropRange {
    min: i32,
    max: i32,
    step: i32,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl PropRange {
    fn span(&self) -> i32 {
        (self.max - self.min).max(1)
    }

    fn clamp(&self, v: i32) -> i32 {
        v.clamp(self.min, self.max)
    }

    fn denorm(&self, norm: f64) -> i32 {
        let n = norm.clamp(-1.0, 1.0);
        let t = (n + 1.0) * 0.5;
        let v = self.min as f64 + t * self.span() as f64;
        self.clamp(v.round() as i32)
    }

    /// Inverse of [`denorm`](Self::denorm): device units -> `[-1, 1]`.
    fn norm(&self, raw: i32) -> f64 {
        let t = (self.clamp(raw) - self.min) as f64 / self.span() as f64;
        (t * 2.0 - 1.0).clamp(-1.0, 1.0)
    }
}

/// Fraction of full range moved per tick at full stick + full speed.
const RELATIVE_RANGE_FRACTION: f64 = 0.04;

#[cfg_attr(not(windows), allow(dead_code))]
fn relative_delta(range: &PropRange, axis: f64, speed: f64) -> i32 {
    let span = range.span() as f64;
    let raw = axis * speed * span * RELATIVE_RANGE_FRACTION;
    let mut d = raw.round() as i32;
    if d == 0 && axis.abs() > 0.01 {
        d = range.step * if axis > 0.0 { 1 } else { -1 };
    }
    d
}

/// How long after our last command the readback is allowed to lag it. The PTZ loop ticks
/// every 50 ms and the OBSBOT readback trails a held move by 2-3 ticks.
const READBACK_SETTLE: Duration = Duration::from_millis(500);

/// Raw value to send for one relative tick, or `None` when it would not move.
///
/// `last` is what we last sent this axis and how long ago. Step from it while a move is
/// in flight (sent within [`READBACK_SETTLE`]) whatever the readback says: the OBSBOT
/// readback lags a held move and also reads 1 above a negative value just set, and
/// stepping from the readback resent or reversed values. Once settled, keep `last` if
/// the readback is within one step of it; otherwise the camera moved externally (or this
/// is the first tick), so trust the readback.
#[cfg_attr(not(windows), allow(dead_code))]
fn relative_target(
    range: &PropRange,
    readback: i32,
    last: Option<(i32, Duration)>,
    axis: f64,
    speed: f64,
) -> Option<i32> {
    let base = match last {
        Some((c, age)) if age < READBACK_SETTLE || (readback - c).abs() <= range.step => {
            range.clamp(c)
        }
        _ => readback,
    };
    let next = range.clamp(base + relative_delta(range, axis, speed));
    (next != base).then_some(next)
}

/// Last commanded value when it is still inside [`READBACK_SETTLE`].
///
/// `None` means the caller must read the device: this is the first tick, or the
/// previous command has settled and an external move has to be trusted.
fn settled_readback(last: Option<(i32, Duration)>) -> Option<i32> {
    match last {
        Some((value, age)) if age < READBACK_SETTLE => Some(value),
        _ => None,
    }
}

/// Last raw value commanded per (device name, device index, control property).
/// Process-wide because UVC transports are short-lived (one per command or loop owner).
#[cfg_attr(not(windows), allow(dead_code))]
mod last_commanded {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    type Key = (String, u32, i32);

    fn map() -> &'static Mutex<HashMap<Key, (i32, Instant)>> {
        static MAP: OnceLock<Mutex<HashMap<Key, (i32, Instant)>>> = OnceLock::new();
        MAP.get_or_init(Default::default)
    }

    /// Last commanded value and its age.
    pub fn get(device: &str, index: u32, prop: i32) -> Option<(i32, Duration)> {
        let m = map().lock().unwrap_or_else(|e| e.into_inner());
        m.get(&(device.to_string(), index, prop))
            .map(|&(v, at)| (v, at.elapsed()))
    }

    pub fn set(device: &str, index: u32, prop: i32, value: i32) {
        let mut m = map().lock().unwrap_or_else(|e| e.into_inner());
        m.insert((device.to_string(), index, prop), (value, Instant::now()));
    }
}

/// App pan sign -> UVC device sign. On UVC CT the OBSBOT pans opposite to the app's
/// convention (matches OSC's yaw inversion); UVC tilt already matches, so it is untouched
/// (verified on hardware, UVC-NEG r3). Applied to every UVC camera at the transport
/// boundary (relative, absolute, recall, readback), so stored poses and presets stay in
/// app convention. Self-inverse.
const PAN_SIGN: f64 = -1.0;
const TILT_SIGN: f64 = 1.0;

fn flip_pan_tilt(pan: f64, tilt: f64) -> (f64, f64) {
    (pan * PAN_SIGN, tilt * TILT_SIGN)
}


/// Open control session kept across PTZ ticks.
///
/// A failed call drops it. The next call re-opens, so a replug or a removed
/// camera does not keep using a dead `IAMCameraControl`.
struct CachedSession<T> {
    inner: Option<T>,
}

impl<T> CachedSession<T> {
    fn new() -> Self {
        Self { inner: None }
    }

    fn is_open(&self) -> bool {
        self.inner.is_some()
    }
}

/// Run `call` on the cached handle, opening when the session is empty.
/// `Err` drops the session. A failed open is returned as-is (no second try).
fn call_cached<T, R, E>(
    session: &mut CachedSession<T>,
    open: &mut impl FnMut() -> Result<T, E>,
    call: &mut impl FnMut(&T) -> Result<R, E>,
) -> Result<R, E> {
    if session.inner.is_none() {
        session.inner = Some(open()?);
    }
    let result = call(
        session
            .inner
            .as_ref()
            .expect("session stored before the call"),
    );
    if result.is_err() {
        session.inner = None;
    }
    result
}

/// [`call_cached`], plus one re-open when a handle that was already cached fails.
///
/// The re-open exists for replug and a removed device. If that second call also
/// fails, the error is returned so PTZ-SEND-FAIL still counts the tick. A failed
/// first open (nothing was cached) is not retried here; the device gate does the
/// busy-yield retry around this function.
fn call_cached_reopen_once<T, R, E>(
    session: &mut CachedSession<T>,
    open: &mut impl FnMut() -> Result<T, E>,
    call: &mut impl FnMut(&T) -> Result<R, E>,
) -> Result<R, E> {
    let had_session = session.is_open();
    match call_cached(session, open, call) {
        Ok(value) => Ok(value),
        Err(_) if had_session => call_cached(session, open, call),
        Err(err) => Err(err),
    }
}

/// Per-device worker handles shared by every transport for that device.
///
/// Each live transport counts as one user. The last one to drop removes the
/// entry; the worker then sees its channel close and exits on its own thread,
/// so nothing joins it from async code.
struct WorkerRegistry<H> {
    entries: std::collections::HashMap<String, (H, usize)>,
}

impl<H: Clone> WorkerRegistry<H> {
    fn new() -> Self {
        Self {
            entries: std::collections::HashMap::new(),
        }
    }

    /// Count one user, starting the worker on first use.
    fn acquire<E>(&mut self, key: &str, spawn: impl FnOnce() -> Result<H, E>) -> Result<(), E> {
        if let Some((_, users)) = self.entries.get_mut(key) {
            *users += 1;
            return Ok(());
        }
        let handle = spawn()?;
        self.entries.insert(key.to_string(), (handle, 1));
        Ok(())
    }

    fn release(&mut self, key: &str) {
        if let Some((_, users)) = self.entries.get_mut(key) {
            *users = users.saturating_sub(1);
            if *users == 0 {
                self.entries.remove(key);
            }
        }
    }

    /// Handle for one call. With no registered user the new worker is not
    /// stored, so it exits once the caller drops the handle.
    fn handle<E>(&mut self, key: &str, spawn: impl FnOnce() -> Result<H, E>) -> Result<H, E> {
        match self.entries.get(key) {
            Some((handle, _)) => Ok(handle.clone()),
            None => spawn(),
        }
    }

    /// Swap a dead worker for a new one, keeping its users.
    fn respawn<E>(&mut self, key: &str, spawn: impl FnOnce() -> Result<H, E>) -> Result<(), E> {
        if let Some((handle, _)) = self.entries.get_mut(key) {
            *handle = spawn()?;
        }
        Ok(())
    }

    fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }
}


/// UVC Camera Terminal control transport.
#[derive(Debug)]
pub struct UvcControlTransport {
    device_name: String,
    device_index: u32,
    /// Counted as a user of the per-device STA worker (released on drop).
    #[cfg(windows)]
    registered: bool,
}

impl UvcControlTransport {
    pub fn new(device_name: impl Into<String>, device_index: u32) -> Self {
        let device_name = device_name.into();
        #[cfg(windows)]
        let registered = backend::acquire(&device_name, device_index);
        Self {
            device_name,
            device_index,
            #[cfg(windows)]
            registered,
        }
    }

    pub async fn from_settings(settings: &ControlConnectionSettings) -> TransportResult<Self> {
        let name = settings.uvc_device_name.trim().to_string();
        let index = settings.uvc_device_index;
        // Identity may be name and/or index (0 is valid). Open failures surface on first command/probe.
        let transport = Self::new(name, index);
        info!(
            device = %transport.device_name,
            index = transport.device_index,
            "UvcControlTransport created"
        );
        Ok(transport)
    }


    /// Capability probe. On Windows this shares the per-device STA session with PTZ.
    pub async fn probe(&self) -> TransportResult<String> {
        match self.perform(DeviceOp::Probe).await? {
            DeviceOut::Text(text) => Ok(text),
            DeviceOut::Unit | DeviceOut::Pose(_) => Err(AppError::Internal(
                "UVC control returned an unexpected result".into(),
            )),
        }
    }

    async fn perform(&self, op: DeviceOp) -> TransportResult<DeviceOut> {
        let name = self.device_name.clone();
        let index = self.device_index;
        // COM objects are STA: one dedicated thread per device, not the
        // spawn_blocking pool. Other builds run the stub on a blocking thread
        // and still take the device gate.
        #[cfg(windows)]
        {
            backend::submit(&name, index, op).await
        }
        #[cfg(not(windows))]
        {
            match tokio::task::spawn_blocking(move || {
                crate::video::uvc_device_gate::with_control_access(
                    &name,
                    index,
                    || backend::exec(&name, index, &op),
                    || backend::exec(&name, index, &op),
                )
            })
            .await
            {
                Ok(result) => result,
                Err(e) => Err(AppError::Internal(format!(
                    "UVC control worker join error: {e}"
                ))),
            }
        }
    }
}

/// The last transport for a device stops its STA worker: the worker drops the
/// COM session and uninitializes COM on its own thread. Non-blocking.
#[cfg(windows)]
impl Drop for UvcControlTransport {
    fn drop(&mut self) {
        if self.registered {
            backend::release(&self.device_name, self.device_index);
        }
    }
}

#[async_trait]
impl CameraTransport for UvcControlTransport {
    async fn send_async(&self, _command: Vec<u8>, _delay_ms: u64) -> TransportResult<()> {
        Err(AppError::Internal(
            "UVC control does not accept raw byte commands".into(),
        ))
    }

    async fn send_pan_tilt_relative(
        &self,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()> {
        if pan.abs() < 0.01 && tilt.abs() < 0.01 {
            // Absolute UVC CT has no continuous "stop" — holding position is a no-op.
            return Ok(());
        }
        let (pan, tilt) = flip_pan_tilt(pan.clamp(-1.0, 1.0), tilt.clamp(-1.0, 1.0));
        let speed = speed.clamp(0.0, 1.0).max(0.05);
        expect_unit(
            self.perform(DeviceOp::AdjustPanTilt { pan, tilt, speed })
                .await?,
        )
    }

    async fn send_zoom_relative(&self, zoom: f64, speed: f64) -> TransportResult<()> {
        if zoom.abs() < 0.01 {
            return Ok(());
        }
        let zoom = zoom.clamp(-1.0, 1.0);
        let speed = speed.clamp(0.0, 1.0).max(0.05);
        expect_unit(self.perform(DeviceOp::AdjustZoom { zoom, speed }).await?)
    }

    async fn send_pan_tilt_absolute(
        &self,
        pan: f64,
        tilt: f64,
        _speed: f64,
    ) -> TransportResult<()> {
        let (pan, tilt) = flip_pan_tilt(pan.clamp(-1.0, 1.0), tilt.clamp(-1.0, 1.0));
        expect_unit(self.perform(DeviceOp::SetPanTilt { pan, tilt }).await?)
    }

    async fn send_zoom_absolute(&self, zoom: f64, _speed: f64) -> TransportResult<()> {
        let zoom = zoom.clamp(-1.0, 1.0);
        expect_unit(self.perform(DeviceOp::SetZoom { zoom }).await?)
    }

    async fn recall_preset(
        &self,
        pan: f64,
        tilt: f64,
        zoom: f64,
        _focus: f64,
    ) -> TransportResult<()> {
        self.send_pan_tilt_absolute(pan, tilt, 0.5).await?;
        if zoom.abs() > 0.001 {
            self.send_zoom_absolute(zoom, 0.5).await?;
        }
        Ok(())
    }

    async fn send_command(&self, command: Vec<u8>) -> TransportResult<()> {
        self.send_async(command, 0).await
    }

    /// Hardware readback via `IAMCameraControl::Get`, normalized like the absolute set path.
    /// Axes the device does not expose read as 0.
    async fn query_pose(&self) -> TransportResult<Option<(f64, f64, f64)>> {
        let (pan, tilt, zoom) = match self.perform(DeviceOp::GetPose).await? {
            DeviceOut::Pose(pose) => pose,
            DeviceOut::Unit | DeviceOut::Text(_) => {
                return Err(AppError::Internal(
                    "UVC control returned an unexpected result".into(),
                ));
            }
        };
        let (pan, tilt) = flip_pan_tilt(pan.unwrap_or(0.0), tilt.unwrap_or(0.0));
        Ok(Some((pan, tilt, zoom.unwrap_or(0.0))))
    }
}

fn expect_unit(out: DeviceOut) -> TransportResult<()> {
    match out {
        DeviceOut::Unit => Ok(()),
        DeviceOut::Text(_) | DeviceOut::Pose(_) => Err(AppError::Internal(
            "UVC control returned an unexpected result".into(),
        )),
    }
}

// ── Platform backends ────────────────────────────────────────────────────────

/// Normalized `(pan, tilt, zoom)` readback; `None` for axes the device lacks.
type NormPose = (Option<f64>, Option<f64>, Option<f64>);

/// One control call for the platform backend. Relative pan/tilt keeps the sign
/// already applied by [`flip_pan_tilt`] at the transport boundary.
enum DeviceOp {
    Probe,
    AdjustPanTilt { pan: f64, tilt: f64, speed: f64 },
    AdjustZoom { zoom: f64, speed: f64 },
    SetPanTilt { pan: f64, tilt: f64 },
    SetZoom { zoom: f64 },
    GetPose,
}

enum DeviceOut {
    Unit,
    Text(String),
    Pose(NormPose),
}

#[cfg(windows)]
mod backend {
    use super::*;
    use std::cell::RefCell;
    use std::sync::{Mutex, OnceLock};
    use windows::core::{Interface, GUID};
    use windows::Win32::Media::DirectShow::{
        IBaseFilter, ICreateDevEnum, IAMCameraControl, CameraControl_Flags_Manual,
        CameraControl_Focus, CameraControl_Pan, CameraControl_Tilt, CameraControl_Zoom,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CreateBindCtx, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, IBindCtx, IEnumMoniker, IMoniker,
    };
    use std::time::Instant;

    use windows::Win32::System::Com::StructuredStorage::IPropertyBag;
    use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_BSTR};

    fn elapsed_ms(start: Instant) -> f64 {
        start.elapsed().as_secs_f64() * 1000.0
    }

    // Standard DirectShow CLSIDs (not always exported by the windows crate).
    const CLSID_SYSTEM_DEVICE_ENUM: GUID =
        GUID::from_u128(0x62be5d10_60eb_11d0_bd3b_00a0c911ce86);
    const CLSID_VIDEO_INPUT_DEVICE_CATEGORY: GUID =
        GUID::from_u128(0x860bb310_5d01_11d0_bd3b_00a0c911ce86);

    struct ComGuard;
    impl ComGuard {
        fn init() -> TransportResult<Self> {
            unsafe {
                let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                // S_OK (0), S_FALSE (1) = already initialized on this thread — both OK.
                if hr.is_err() && hr.0 != 1 {
                    // RPC_E_CHANGED_MODE etc.
                    if hr.0 as u32 != 0x80010106 {
                        return Err(AppError::Internal(format!(
                            "CoInitializeEx failed: 0x{:08X}",
                            hr.0 as u32
                        )));
                    }
                }
            }
            Ok(Self)
        }
    }
    impl Drop for ComGuard {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }

    struct DeviceCaps {
        pan: Option<PropRange>,
        tilt: Option<PropRange>,
        zoom: Option<PropRange>,
        #[allow(dead_code)]
        focus: Option<PropRange>,
    }

    fn open_camera_control(
        device_name: &str,
        device_index: u32,
    ) -> TransportResult<(IBaseFilter, IAMCameraControl, String)> {
        unsafe {
            let dev_enum: ICreateDevEnum =
                CoCreateInstance(&CLSID_SYSTEM_DEVICE_ENUM, None, CLSCTX_INPROC_SERVER).map_err(
                    |e| {
                        AppError::Internal(format!(
                            "Failed to create SystemDeviceEnum: {e}"
                        ))
                    },
                )?;

            let mut enum_mon: Option<IEnumMoniker> = None;
            dev_enum
                .CreateClassEnumerator(&CLSID_VIDEO_INPUT_DEVICE_CATEGORY, &mut enum_mon, 0)
                .map_err(|e| {
                    AppError::Internal(format!("CreateClassEnumerator failed: {e}"))
                })?;

            let enum_mon = enum_mon.ok_or_else(|| {
                AppError::Internal("No video input devices found".into())
            })?;

            let bind_ctx: IBindCtx = CreateBindCtx(0).map_err(|e| {
                AppError::Internal(format!("CreateBindCtx failed: {e}"))
            })?;

            let mut index: u32 = 0;
            let mut matched: Option<(IMoniker, String)> = None;
            let want_name = device_name.trim();

            loop {
                let mut monikers: [Option<IMoniker>; 1] = [None];
                let mut fetched = 0u32;
                let hr = enum_mon.Next(&mut monikers, Some(&mut fetched));
                if hr.is_err() || fetched == 0 {
                    break;
                }
                let moniker = match monikers[0].take() {
                    Some(m) => m,
                    None => break,
                };

                let friendly = moniker_friendly_name(&moniker).unwrap_or_else(|| {
                    format!("Video device {index}")
                });

                let name_match = !want_name.is_empty()
                    && (friendly.eq_ignore_ascii_case(want_name)
                        || friendly.to_lowercase().contains(&want_name.to_lowercase())
                        || want_name.to_lowercase().contains(&friendly.to_lowercase()));

                let index_match = want_name.is_empty() && index == device_index;

                if name_match || index_match {
                    matched = Some((moniker, friendly));
                    break;
                }

                index += 1;
            }

            let (moniker, friendly) = matched.ok_or_else(|| {
                if want_name.is_empty() {
                    AppError::Internal(format!(
                        "No UVC device at index {device_index}"
                    ))
                } else {
                    AppError::Internal(format!(
                        "UVC device not found: '{want_name}' (index hint {device_index})"
                    ))
                }
            })?;

            let filter: IBaseFilter = moniker.BindToObject(&bind_ctx, None).map_err(|e| {
                AppError::Internal(format!(
                    "Failed to bind video filter for '{friendly}': {e} (device may be busy)"
                ))
            })?;

            let cam_ctrl: IAMCameraControl = filter.cast().map_err(|e| {
                AppError::Internal(format!(
                    "Device '{friendly}' has no IAMCameraControl (not a UVC PTZ head?): {e}"
                ))
            })?;

            Ok((filter, cam_ctrl, friendly))
        }
    }

    unsafe fn moniker_friendly_name(moniker: &IMoniker) -> Option<String> {
        let bind_ctx = CreateBindCtx(0).ok()?;
        let bag: IPropertyBag = moniker.BindToStorage(&bind_ctx, None).ok()?;
        let mut var = VARIANT::default();
        let key = windows::core::w!("FriendlyName");
        if bag.Read(key, &mut var, None).is_err() {
            let _ = VariantClear(&mut var);
            return None;
        }
        let name = if var.Anonymous.Anonymous.vt == VT_BSTR {
            let bstr = &var.Anonymous.Anonymous.Anonymous.bstrVal;
            bstr.to_string()
        } else {
            String::new()
        };
        let _ = VariantClear(&mut var);
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    }

    unsafe fn get_range(ctrl: &IAMCameraControl, prop: i32) -> Option<PropRange> {
        let mut min = 0i32;
        let mut max = 0i32;
        let mut step = 1i32;
        let mut default = 0i32;
        let mut flags = 0i32;
        if ctrl
            .GetRange(prop, &mut min, &mut max, &mut step, &mut default, &mut flags)
            .is_err()
        {
            return None;
        }
        if max <= min {
            return None;
        }
        Some(PropRange {
            min,
            max,
            step: step.max(1),
        })
    }

    unsafe fn get_value(ctrl: &IAMCameraControl, prop: i32) -> TransportResult<i32> {
        let started = Instant::now();
        let mut value = 0i32;
        let mut flags = 0i32;
        let result = ctrl.Get(prop, &mut value, &mut flags).map_err(|e| {
            AppError::Internal(format!("IAMCameraControl::Get failed: {e}"))
        });
        tracing::debug!(
            prop,
            get_ms = elapsed_ms(started),
            ok = result.is_ok(),
            "UVC Get"
        );
        // Get writes the raw value through the pointer and returns Result<()>.
        result?;
        Ok(value)
    }

    unsafe fn set_value(ctrl: &IAMCameraControl, prop: i32, value: i32) -> TransportResult<()> {
        let started = Instant::now();
        let result = ctrl
            .Set(prop, value, CameraControl_Flags_Manual.0)
            .map_err(|e| {
                AppError::Internal(format!(
                    "IAMCameraControl::Set failed (prop={prop}, value={value}): {e}"
                ))
            });
        tracing::debug!(
            prop,
            value,
            set_ms = elapsed_ms(started),
            ok = result.is_ok(),
            "UVC Set"
        );
        result
    }

    unsafe fn query_caps(ctrl: &IAMCameraControl) -> DeviceCaps {
        DeviceCaps {
            pan: get_range(ctrl, CameraControl_Pan.0),
            tilt: get_range(ctrl, CameraControl_Tilt.0),
            zoom: get_range(ctrl, CameraControl_Zoom.0),
            focus: get_range(ctrl, CameraControl_Focus.0),
        }
    }

    /// One relative tick on one axis; see [`relative_target`](super::relative_target).
    unsafe fn step_axis(
        ctrl: &IAMCameraControl,
        device_name: &str,
        device_index: u32,
        r: PropRange,
        prop: i32,
        axis: f64,
        speed: f64,
    ) -> TransportResult<()> {
        let last = last_commanded::get(device_name, device_index, prop);
        // Skip the per-tick Get while our last command is still inside the settle
        // window. relative_target ignores the device readback in that window.
        let (cur, skipped_get) = if let Some(value) = settled_readback(last) {
            (value, true)
        } else {
            (get_value(ctrl, prop)?, false)
        };
        if let Some(next) = relative_target(&r, cur, last, axis, speed) {
            set_value(ctrl, prop, next)?;
            last_commanded::set(device_name, device_index, prop, next);
            tracing::debug!(prop, cur, ?last, next, skipped_get, "UVC relative step");
        }
        Ok(())
    }

    /// Absolute set that also becomes the base for the next relative tick.
    unsafe fn set_absolute(
        ctrl: &IAMCameraControl,
        device_name: &str,
        device_index: u32,
        prop: i32,
        value: i32,
    ) -> TransportResult<()> {
        set_value(ctrl, prop, value)?;
        last_commanded::set(device_name, device_index, prop, value);
        Ok(())
    }

    struct OpenDevice {
        ctrl: IAMCameraControl,
        // Held so the filter object stays alive with the control pointer.
        _filter: IBaseFilter,
        caps: DeviceCaps,
        friendly: String,
    }

    fn open_session(device_name: &str, device_index: u32) -> TransportResult<OpenDevice> {
        // COM is already initialized on this STA thread (see `worker_loop`).
        let open_started = Instant::now();
        let (filter, ctrl, friendly) = open_camera_control(device_name, device_index)?;
        tracing::debug!(
            device = device_name,
            index = device_index,
            open_ms = elapsed_ms(open_started),
            "UVC open_camera_control"
        );
        let caps_started = Instant::now();
        let caps = unsafe { query_caps(&ctrl) };
        tracing::debug!(
            device = device_name,
            index = device_index,
            caps_ms = elapsed_ms(caps_started),
            "UVC query_caps"
        );
        if caps.pan.is_none() && caps.tilt.is_none() && caps.zoom.is_none() {
            return Err(AppError::Internal(format!(
                "Device '{friendly}' exposes no pan/tilt/zoom camera controls"
            )));
        }
        Ok(OpenDevice {
            ctrl,
            _filter: filter,
            caps,
            friendly,
        })
    }

    fn exec_op(
        dev: &OpenDevice,
        device_name: &str,
        device_index: u32,
        op: &DeviceOp,
    ) -> TransportResult<DeviceOut> {
        match op {
            DeviceOp::Probe => {
                let mut parts = Vec::new();
                if dev.caps.pan.is_some() {
                    parts.push("pan");
                }
                if dev.caps.tilt.is_some() {
                    parts.push("tilt");
                }
                if dev.caps.zoom.is_some() {
                    parts.push("zoom");
                }
                Ok(DeviceOut::Text(format!(
                    "OK — UVC PTZ controls on '{}' ({})",
                    dev.friendly,
                    parts.join(", ")
                )))
            }
            DeviceOp::AdjustPanTilt { pan, tilt, speed } => {
                unsafe {
                    if pan.abs() >= 0.01 {
                        if let Some(r) = dev.caps.pan {
                            step_axis(
                                &dev.ctrl,
                                device_name,
                                device_index,
                                r,
                                CameraControl_Pan.0,
                                *pan,
                                *speed,
                            )?;
                        } else {
                            tracing::warn!("UVC pan not supported on this device");
                        }
                    }
                    if tilt.abs() >= 0.01 {
                        if let Some(r) = dev.caps.tilt {
                            // Screen-up is usually positive tilt stick; many UVC devices invert — leave raw.
                            step_axis(
                                &dev.ctrl,
                                device_name,
                                device_index,
                                r,
                                CameraControl_Tilt.0,
                                *tilt,
                                *speed,
                            )?;
                        } else {
                            tracing::warn!("UVC tilt not supported on this device");
                        }
                    }
                }
                Ok(DeviceOut::Unit)
            }
            DeviceOp::AdjustZoom { zoom, speed } => {
                let r = dev.caps.zoom.ok_or_else(|| {
                    AppError::Internal("UVC zoom not supported on this device".into())
                })?;
                unsafe {
                    step_axis(
                        &dev.ctrl,
                        device_name,
                        device_index,
                        r,
                        CameraControl_Zoom.0,
                        *zoom,
                        *speed,
                    )?;
                }
                Ok(DeviceOut::Unit)
            }
            DeviceOp::SetPanTilt { pan, tilt } => {
                unsafe {
                    if let Some(r) = dev.caps.pan {
                        set_absolute(
                            &dev.ctrl,
                            device_name,
                            device_index,
                            CameraControl_Pan.0,
                            r.denorm(*pan),
                        )?;
                    }
                    if let Some(r) = dev.caps.tilt {
                        set_absolute(
                            &dev.ctrl,
                            device_name,
                            device_index,
                            CameraControl_Tilt.0,
                            r.denorm(*tilt),
                        )?;
                    }
                }
                if dev.caps.pan.is_none() && dev.caps.tilt.is_none() {
                    return Err(AppError::Internal(
                        "UVC pan/tilt absolute not supported".into(),
                    ));
                }
                Ok(DeviceOut::Unit)
            }
            DeviceOp::SetZoom { zoom } => {
                let r = dev.caps.zoom.ok_or_else(|| {
                    AppError::Internal("UVC zoom absolute not supported".into())
                })?;
                unsafe {
                    set_absolute(
                        &dev.ctrl,
                        device_name,
                        device_index,
                        CameraControl_Zoom.0,
                        r.denorm(*zoom),
                    )?;
                }
                Ok(DeviceOut::Unit)
            }
            DeviceOp::GetPose => {
                let read = |range: Option<PropRange>, prop: i32| -> TransportResult<Option<f64>> {
                    match range {
                        Some(range) => {
                            Ok(Some(range.norm(unsafe { get_value(&dev.ctrl, prop) }?)))
                        }
                        None => Ok(None),
                    }
                };
                Ok(DeviceOut::Pose((
                    read(dev.caps.pan, CameraControl_Pan.0)?,
                    read(dev.caps.tilt, CameraControl_Tilt.0)?,
                    read(dev.caps.zoom, CameraControl_Zoom.0)?,
                )))
            }
        }
    }

    fn run_once(
        session: &RefCell<CachedSession<OpenDevice>>,
        device_name: &str,
        device_index: u32,
        op: &DeviceOp,
    ) -> TransportResult<DeviceOut> {
        let mut session = session.borrow_mut();
        let started = Instant::now();
        let cached = session.is_open();
        let mut open = || open_session(device_name, device_index);
        let mut call = |dev: &OpenDevice| exec_op(dev, device_name, device_index, op);
        let result = call_cached_reopen_once(&mut session, &mut open, &mut call);
        if matches!(op, DeviceOp::AdjustPanTilt { .. }) {
            tracing::debug!(
                device = device_name,
                index = device_index,
                cached,
                total_ms = elapsed_ms(started),
                ok = result.is_ok(),
                "UVC adjust_pan_tilt"
            );
        }
        result
    }

    fn serve(
        session: &RefCell<CachedSession<OpenDevice>>,
        req: &WorkerReq,
    ) -> TransportResult<DeviceOut> {
        let name = req.device_name.as_str();
        let index = req.device_index;
        let op = &req.op;
        // Same gate as before: fast path, then yield video and retry once on busy.
        crate::video::uvc_device_gate::with_control_access(
            name,
            index,
            || run_once(session, name, index, op),
            || run_once(session, name, index, op),
        )
    }

    struct WorkerReq {
        device_name: String,
        device_index: u32,
        op: DeviceOp,
        reply: tokio::sync::oneshot::Sender<TransportResult<DeviceOut>>,
    }

    fn device_key(device_name: &str, device_index: u32) -> String {
        format!(
            "{}#{device_index}",
            crate::video::uvc_device_gate::normalize_device_key(device_name, device_index)
        )
    }

    type WorkerTx = std::sync::mpsc::Sender<WorkerReq>;

    fn workers() -> &'static Mutex<WorkerRegistry<WorkerTx>> {
        static WORKERS: OnceLock<Mutex<WorkerRegistry<WorkerTx>>> = OnceLock::new();
        WORKERS.get_or_init(|| Mutex::new(WorkerRegistry::new()))
    }

    fn spawn_worker(device_index: u32) -> TransportResult<WorkerTx> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name(format!("uvc-sta-{device_index}"))
            .spawn(move || worker_loop(rx))
            .map_err(|err| {
                AppError::Internal(format!("UVC control thread failed to start: {err}"))
            })?;
        Ok(tx)
    }

    /// Register a transport as a user of the device worker. False when the
    /// thread could not start; calls then use a one-shot worker each.
    pub fn acquire(device_name: &str, device_index: u32) -> bool {
        let key = device_key(device_name, device_index);
        let mut guard = workers().lock().unwrap_or_else(|e| e.into_inner());
        match guard.acquire(&key, || spawn_worker(device_index)) {
            Ok(()) => true,
            Err(err) => {
                tracing::warn!(device = device_name, index = device_index, "{err}");
                false
            }
        }
    }

    pub fn release(device_name: &str, device_index: u32) {
        let key = device_key(device_name, device_index);
        let mut guard = workers().lock().unwrap_or_else(|e| e.into_inner());
        guard.release(&key);
        if !guard.contains(&key) {
            tracing::debug!(
                device = device_name,
                index = device_index,
                "UVC STA worker released"
            );
        }
    }

    fn sender_for(device_name: &str, device_index: u32) -> TransportResult<WorkerTx> {
        let key = device_key(device_name, device_index);
        let mut guard = workers().lock().unwrap_or_else(|e| e.into_inner());
        guard.handle(&key, || spawn_worker(device_index))
    }

    /// The worker thread died (panic). Start a fresh one for the next call.
    fn retire(device_name: &str, device_index: u32) {
        let key = device_key(device_name, device_index);
        let mut guard = workers().lock().unwrap_or_else(|e| e.into_inner());
        if let Err(err) = guard.respawn(&key, || spawn_worker(device_index)) {
            tracing::warn!(device = device_name, index = device_index, "{err}");
        }
    }

    /// One STA thread per device. `IBaseFilter` / `IAMCameraControl` are created
    /// here and never leave the thread. Callers await the oneshot reply.
    fn worker_loop(rx: std::sync::mpsc::Receiver<WorkerReq>) {
        let com = match ComGuard::init() {
            Ok(guard) => guard,
            Err(err) => {
                let message = err.to_string();
                while let Ok(req) = rx.recv() {
                    let _ = req.reply.send(Err(AppError::Internal(message.clone())));
                }
                return;
            }
        };
        let session = RefCell::new(CachedSession::<OpenDevice>::new());
        while let Ok(req) = rx.recv() {
            let result = serve(&session, &req);
            let _ = req.reply.send(result);
        }
        // Release the filter before CoUninitialize.
        drop(session);
        drop(com);
    }

    pub async fn submit(
        device_name: &str,
        device_index: u32,
        op: DeviceOp,
    ) -> TransportResult<DeviceOut> {
        let tx = sender_for(device_name, device_index)?;
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        let req = WorkerReq {
            device_name: device_name.to_string(),
            device_index,
            op,
            reply: reply_tx,
        };
        if tx.send(req).is_err() {
            retire(device_name, device_index);
            return Err(AppError::Internal("UVC control thread stopped".into()));
        }
        match reply_rx.await {
            Ok(result) => result,
            Err(_) => {
                retire(device_name, device_index);
                Err(AppError::Internal(
                    "UVC control thread dropped the reply".into(),
                ))
            }
        }
    }
}

#[cfg(not(windows))]
mod backend {
    use super::*;

    pub fn exec(device_name: &str, device_index: u32, op: &DeviceOp) -> TransportResult<DeviceOut> {
        // Same drop-on-error session policy as Windows, with nothing to open.
        // A failed first open is not retried, so this returns the stub error once.
        // The `call` arm still names every op so this build type-checks the same
        // command enum the STA thread executes on Windows.
        let mut session = CachedSession::<()>::new();
        let mut open = || -> Result<(), AppError> {
            Err(AppError::Internal(
                "UVC PTZ control is only supported on Windows in this build".into(),
            ))
        };
        let mut call = |_: &()| -> TransportResult<DeviceOut> {
            // Same user-count the Windows STA map uses. Open fails first, so
            // this does not run; it keeps the type live on this build.
            let mut workers = WorkerRegistry::<u32>::new();
            let _ = workers.acquire(device_name, || Ok::<_, ()>(device_index));
            let _ = workers.handle(device_name, || Ok::<_, ()>(device_index));
            let _ = workers.respawn(device_name, || Ok::<_, ()>(device_index));
            let _ = workers.contains(device_name);
            workers.release(device_name);
            let _built = match op {
                DeviceOp::Probe => DeviceOut::Text(format!("{device_name}#{device_index}")),
                DeviceOp::AdjustPanTilt { pan, tilt, speed } => {
                    let _ = (
                        pan,
                        tilt,
                        speed,
                        settled_readback(last_commanded::get(device_name, device_index, 0)),
                    );
                    DeviceOut::Unit
                }
                DeviceOp::AdjustZoom { zoom, speed } => {
                    let _ = (zoom, speed);
                    DeviceOut::Unit
                }
                DeviceOp::SetPanTilt { pan, tilt } => {
                    let _ = (pan, tilt);
                    DeviceOut::Unit
                }
                DeviceOp::SetZoom { zoom } => {
                    let _ = zoom;
                    DeviceOut::Unit
                }
                DeviceOp::GetPose => DeviceOut::Pose((None, None, None)),
            };
            Err(AppError::Internal(
                "UVC PTZ control is only supported on Windows in this build".into(),
            ))
        };
        call_cached_reopen_once(&mut session, &mut open, &mut call)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::CameraProtocol;

    #[tokio::test]
    async fn raw_commands_rejected() {
        let t = UvcControlTransport::new("none", 0);
        let err = t.send_async(vec![1, 2, 3], 0).await.unwrap_err();
        assert!(err.to_string().contains("raw byte"));
    }

    #[test]
    fn norm_round_trip_within_one_step() {
        let ranges = [
            PropRange { min: -170, max: 170, step: 1 },
            PropRange { min: -30, max: 90, step: 1 },
            PropRange { min: 0, max: 100, step: 1 },
            PropRange { min: -468_000, max: 468_000, step: 3600 },
        ];
        for r in ranges {
            for i in 0..=200 {
                let n = -1.0 + i as f64 * 0.01;
                let back = r.norm(r.denorm(n));
                let one_step = r.step as f64 * 2.0 / r.span() as f64;
                assert!((back - n).abs() <= one_step, "{r:?} n={n} back={back}");
            }
            for raw in [r.min, r.max, (r.min + r.max) / 2, r.min + r.step] {
                assert_eq!(r.denorm(r.norm(raw)), raw, "{r:?} raw={raw}");
            }
        }
    }

    #[test]
    fn to_norm_clamps_out_of_range() {
        let r = PropRange { min: 0, max: 10, step: 1 };
        assert_eq!(r.norm(-5), -1.0);
        assert_eq!(r.norm(50), 1.0);
    }

    const R: PropRange = PropRange { min: -170, max: 170, step: 1 };
    const TICK: Duration = Duration::from_millis(50);
    const SETTLED: Duration = Duration::from_secs(2);

    /// Fake OBSBOT axis: readback trails the commands by `lag` ticks and reads one
    /// above a negative value.
    struct ObsbotLikeAxis {
        sent: Vec<i32>,
        lag: usize,
    }

    impl ObsbotLikeAxis {
        fn new(start: i32, lag: usize) -> Self {
            Self { sent: vec![start], lag }
        }

        fn readback(&self) -> i32 {
            let i = self.sent.len().saturating_sub(1 + self.lag);
            let v = self.sent[i];
            if v < 0 {
                v + 1
            } else {
                v
            }
        }

        /// Let the camera catch up (readback = last commanded, quirk included).
        fn settle(&mut self) {
            let v = *self.sent.last().unwrap();
            self.sent.extend(std::iter::repeat(v).take(self.lag));
        }
    }

    /// Drive `ticks` held relative steps 50 ms apart, the way backend::step_axis does.
    /// `last` starts as the caller's (value, age); returns the values sent.
    fn drive(
        axis: &mut ObsbotLikeAxis,
        last: &mut Option<(i32, Duration)>,
        dir: f64,
        ticks: usize,
    ) -> Vec<i32> {
        let mut out = Vec::new();
        for _ in 0..ticks {
            match relative_target(&R, axis.readback(), *last, dir, 0.05) {
                Some(next) => {
                    axis.sent.push(next);
                    *last = Some((next, TICK));
                    out.push(next);
                }
                None => axis.sent.push(*axis.sent.last().unwrap()),
            }
        }
        out
    }

    fn strictly(sent: &[i32], dir: i32) -> bool {
        sent.windows(2).all(|w| (w[1] - w[0]).signum() == dir)
    }

    #[test]
    fn negative_steps_keep_moving_on_obsbot_readback() {
        let mut axis = ObsbotLikeAxis::new(0, 0);
        let mut last = None;
        let sent = drive(&mut axis, &mut last, -1.0, 20);
        assert_eq!(sent.len(), 20);
        assert!(strictly(&sent, -1), "{sent:?}");
    }

    #[test]
    fn lagging_readback_never_reverses_a_held_move() {
        for lag in [2, 3] {
            for (start, dir) in [(-10, -1.0), (-10, 1.0), (20, -1.0), (20, 1.0)] {
                let mut axis = ObsbotLikeAxis::new(start, lag);
                let mut last = Some((start, SETTLED));
                let sent = drive(&mut axis, &mut last, dir, 30);
                assert_eq!(sent.len(), 30, "lag={lag} start={start} dir={dir}");
                assert!(strictly(&sent, dir as i32), "lag={lag} {sent:?}");
                assert_eq!(*sent.last().unwrap(), start + 30 * dir as i32);
            }
        }
    }

    #[test]
    fn taps_return_exactly_with_lag() {
        // Left tap, settle, right tap of the same length lands on the start value.
        let mut axis = ObsbotLikeAxis::new(-12, 3);
        let mut last = Some((-12, SETTLED));
        drive(&mut axis, &mut last, -1.0, 5);
        axis.settle();
        last = last.map(|(v, _)| (v, SETTLED));
        let back = drive(&mut axis, &mut last, 1.0, 5);
        assert_eq!(*back.last().unwrap(), -12, "{back:?}");
    }

    #[test]
    fn negative_steps_continue_after_absolute_set() {
        // Absolute set of -12 recorded as last commanded; device reads -11.
        let mut axis = ObsbotLikeAxis::new(-12, 0);
        let mut last = Some((-12, SETTLED));
        assert_eq!(drive(&mut axis, &mut last, -1.0, 3), vec![-13, -14, -15]);
    }

    #[test]
    fn positive_steps_unchanged() {
        assert_eq!(relative_target(&R, 10, None, 1.0, 0.05), Some(11));
        assert_eq!(relative_target(&R, 10, Some((10, SETTLED)), 1.0, 0.05), Some(11));
        let mut axis = ObsbotLikeAxis::new(0, 0);
        let mut last = None;
        assert_eq!(drive(&mut axis, &mut last, 1.0, 3), vec![1, 2, 3]);
    }

    #[test]
    fn external_move_after_settle_trusts_readback() {
        assert_eq!(relative_target(&R, 50, Some((-5, SETTLED)), -1.0, 0.05), Some(49));
        // Mid-move the readback is ignored, even when far off.
        assert_eq!(relative_target(&R, 50, Some((-5, TICK)), -1.0, 0.05), Some(-6));
    }

    #[test]
    fn stops_at_range_limit() {
        assert_eq!(relative_target(&R, -169, Some((-170, TICK)), -1.0, 0.05), None);
        assert_eq!(relative_target(&R, -169, Some((-170, SETTLED)), -1.0, 0.05), None);
        assert_eq!(relative_target(&R, 170, Some((170, SETTLED)), 1.0, 0.05), None);
    }

    #[test]
    fn pan_flipped_tilt_kept() {
        // Hardware (UVC-NEG r3): pan must invert to move right; tilt already moves up.
        assert_eq!(flip_pan_tilt(1.0, 1.0), (-1.0, 1.0));
        assert_eq!(flip_pan_tilt(-0.5, -0.25), (0.5, -0.25));
    }

    #[test]
    fn pan_tilt_flip_round_trips_through_device_units() {
        // absolute set: app -> flip -> denorm; readback: norm -> flip -> app.
        for n in [-1.0, -0.37, 0.0, 0.25, 1.0] {
            let (dev_p, dev_t) = flip_pan_tilt(n, -n);
            let (raw_p, raw_t) = (R.denorm(dev_p), R.denorm(dev_t));
            let (app_p, app_t) = flip_pan_tilt(R.norm(raw_p), R.norm(raw_t));
            let one_step = 2.0 / R.span() as f64;
            assert!((app_p - n).abs() <= one_step, "pan n={n} back={app_p}");
            assert!((app_t - -n).abs() <= one_step, "tilt n={n} back={app_t}");
        }
    }

    #[test]
    fn with_uvc_identity_merges_name() {
        let settings = ControlConnectionSettings {
            protocol: CameraProtocol::Uvc,
            ..Default::default()
        };
        let uvc = UvcSettings {
            device_index: 2,
            device_name: "My Cam".into(),
            ..Default::default()
        };
        let merged = settings.with_uvc_identity(&uvc);
        assert_eq!(merged.uvc_device_name, "My Cam");
        assert_eq!(merged.uvc_device_index, 2);
    }

    #[test]
    fn worker_registry_starts_once_and_stops_after_last_user() {
        let mut reg = WorkerRegistry::<u32>::new();
        let spawned = std::cell::Cell::new(0u32);
        let spawn = || -> Result<u32, ()> {
            spawned.set(spawned.get() + 1);
            Ok(spawned.get())
        };
        reg.acquire("cam", spawn).unwrap();
        reg.acquire("cam", spawn).unwrap();
        assert_eq!(spawned.get(), 1);
        assert_eq!(reg.handle("cam", spawn), Ok(1));
        reg.release("cam");
        assert!(reg.contains("cam"));
        reg.release("cam");
        assert!(!reg.contains("cam"));
        reg.release("cam");
        assert!(!reg.contains("cam"));
    }

    #[test]
    fn worker_registry_unregistered_call_is_not_stored() {
        let mut reg = WorkerRegistry::<u32>::new();
        assert_eq!(reg.handle("cam", || Ok::<_, ()>(7)), Ok(7));
        assert!(!reg.contains("cam"));
        assert_eq!(reg.respawn("cam", || Ok::<_, ()>(8)), Ok(()));
        assert!(!reg.contains("cam"));
    }

    #[test]
    fn worker_registry_respawn_keeps_users() {
        let mut reg = WorkerRegistry::<u32>::new();
        reg.acquire("cam", || Ok::<_, ()>(1)).unwrap();
        reg.acquire("cam", || Ok::<_, ()>(99)).unwrap();
        reg.respawn("cam", || Ok::<_, ()>(2)).unwrap();
        assert_eq!(reg.handle("cam", || Ok::<_, ()>(99)), Ok(2));
        reg.release("cam");
        assert!(reg.contains("cam"));
        reg.release("cam");
        assert!(!reg.contains("cam"));
    }

    #[test]
    fn cached_session_reuses_handle_until_error_then_reopens() {
        let mut session = CachedSession::new();
        let opens = std::cell::Cell::new(0);
        let mut open = || {
            opens.set(opens.get() + 1);
            Ok::<i32, &'static str>(opens.get())
        };
        let mut call = |handle: &i32| Ok(*handle + 10);
        assert_eq!(call_cached(&mut session, &mut open, &mut call), Ok(11));
        assert_eq!(call_cached(&mut session, &mut open, &mut call), Ok(11));
        assert_eq!(opens.get(), 1);
        assert!(session.is_open());

        let mut fail = |_handle: &i32| Err::<i32, _>("removed");
        assert_eq!(
            call_cached(&mut session, &mut open, &mut fail),
            Err("removed")
        );
        assert!(!session.is_open());
        assert_eq!(opens.get(), 1);

        assert_eq!(call_cached(&mut session, &mut open, &mut call), Ok(12));
        assert_eq!(opens.get(), 2);
    }

    #[test]
    fn cached_handle_failure_reopens_once_and_surfaces_a_second_failure() {
        let mut session = CachedSession { inner: Some(1i32) };
        let opens = std::cell::Cell::new(0);
        let mut open = || {
            opens.set(opens.get() + 1);
            Ok(20 + opens.get())
        };
        let mut calls = 0;
        let mut call = |handle: &i32| {
            calls += 1;
            if calls == 1 {
                Err("stale")
            } else {
                Ok(*handle)
            }
        };
        assert_eq!(
            call_cached_reopen_once(&mut session, &mut open, &mut call),
            Ok(21)
        );
        assert_eq!(opens.get(), 1);
        assert!(session.is_open());

        let mut open_fail = || Err::<i32, _>("gone");
        let mut call_fail = |_handle: &i32| Err::<i32, _>("stale");
        assert_eq!(
            call_cached_reopen_once(&mut session, &mut open_fail, &mut call_fail),
            Err("gone")
        );
        assert!(!session.is_open());
    }

    #[test]
    fn fresh_open_failure_is_not_retried() {
        let mut session = CachedSession::<i32>::new();
        let opens = std::cell::Cell::new(0);
        let mut open = || {
            opens.set(opens.get() + 1);
            Err::<i32, _>("busy")
        };
        let mut call = |_handle: &i32| Ok(0);
        assert_eq!(
            call_cached_reopen_once(&mut session, &mut open, &mut call),
            Err("busy")
        );
        assert_eq!(opens.get(), 1);
        assert!(!session.is_open());
    }

    #[test]
    fn readback_skipped_inside_settle_window() {
        let last = Some((10, Duration::from_millis(50)));
        let cur = settled_readback(last).expect("inside settle");
        assert_eq!(cur, 10);
        assert_eq!(relative_target(&R, cur, last, 1.0, 0.05), Some(11));
        assert_eq!(
            settled_readback(Some((10, Duration::from_millis(499)))),
            Some(10)
        );
    }

    #[test]
    fn readback_required_on_first_tick_and_after_settle() {
        assert_eq!(settled_readback(None), None);
        assert_eq!(settled_readback(Some((10, READBACK_SETTLE))), None);
        assert_eq!(
            settled_readback(Some((10, Duration::from_millis(500)))),
            None
        );
        assert_eq!(settled_readback(Some((10, SETTLED))), None);
    }
}
