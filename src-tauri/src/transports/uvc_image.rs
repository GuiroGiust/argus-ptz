//! UVC image pipeline controls — `IAMVideoProcAmp` + camera exposure (EPIC-007).
//! Windows DirectShow; dual-open via `uvc_device_gate`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::models::AppError;

pub type ImageResult<T> = Result<T, AppError>;

pub(crate) type BatchProp = (String, i32, Option<bool>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchCheck {
    Write,
    Skip,
    Stop,
}

pub(crate) trait BatchDevice {
    fn set(&mut self, prop_id: &str, value: i32, auto: Option<bool>) -> ImageResult<UvcImageProp>;
}

pub(crate) trait ImageSessionDevice: BatchDevice {
    fn caps(&mut self) -> ImageResult<UvcImageCaps>;
}

pub(crate) fn with_image_session_using<D: ImageSessionDevice, R>(
    device_name: &str,
    device_index: u32,
    open: impl FnMut() -> ImageResult<D>,
    run: impl FnMut(&mut D) -> ImageResult<R>,
) -> ImageResult<R> {
    let shared = std::cell::RefCell::new((open, run));
    let attempt = || {
        let mut shared = shared.borrow_mut();
        let mut device = (shared.0)()?;
        (shared.1)(&mut device)
    };
    crate::video::uvc_device_gate::with_control_access(
        device_name,
        device_index,
        attempt,
        attempt,
    )
}

pub(crate) fn open_image_session(
    device_name: &str,
    device_index: u32,
) -> ImageResult<impl ImageSessionDevice> {
    backend::open_batch_device(device_name, device_index)
}

/// One discoverable / settable image property.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UvcImageProp {
    /// Stable id: brightness, contrast, white_balance, exposure, …
    pub id: String,
    pub label: String,
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub default: i32,
    pub value: i32,
    pub supports_auto: bool,
    pub auto: bool,
    /// "procamp" | "camera_control"
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UvcImageCaps {
    pub device_name: String,
    pub props: Vec<UvcImageProp>,
}

/// Probe all supported image properties on a UVC device.
pub fn get_image_caps(device_name: &str, device_index: u32) -> ImageResult<UvcImageCaps> {
    crate::video::uvc_device_gate::with_control_access(
        device_name,
        device_index,
        || backend::read_caps(device_name, device_index),
        || backend::read_caps(device_name, device_index),
    )
}

/// Set one property. `auto: Some(true/false)` when supported; `value` used in manual mode.
pub fn set_image_prop(
    device_name: &str,
    device_index: u32,
    prop_id: &str,
    value: i32,
    auto: Option<bool>,
) -> ImageResult<UvcImageProp> {
    let id = prop_id.to_string();
    crate::video::uvc_device_gate::with_control_access(
        device_name,
        device_index,
        || backend::set_prop(device_name, device_index, &id, value, auto),
        || backend::set_prop(device_name, device_index, &id, value, auto),
    )
}

struct BatchShared<'a, O> {
    check: &'a mut dyn FnMut(&BatchProp) -> BatchCheck,
    open: O,
}

fn run_batch<D, O>(
    props: &[BatchProp],
    shared: &std::cell::RefCell<BatchShared<'_, O>>,
) -> ImageResult<()>
where
    D: BatchDevice,
    O: FnMut() -> ImageResult<D>,
{
    let mut shared = shared.borrow_mut();
    let Some(first) = props.first() else {
        return Ok(());
    };
    if (shared.check)(first) == BatchCheck::Stop {
        return Ok(());
    }
    let mut device = (shared.open)()?;
    for prop in props {
        match (shared.check)(prop) {
            BatchCheck::Write => {
                if let Err(e) = device.set(&prop.0, prop.1, prop.2) {
                    tracing::warn!(
                        error = %e,
                        prop_id = %prop.0,
                        "UVC image prop set failed"
                    );
                }
            }
            BatchCheck::Skip => {}
            BatchCheck::Stop => break,
        }
    }
    drop(device);
    Ok(())
}

pub(crate) fn set_image_props_with<D, O>(
    device_name: &str,
    device_index: u32,
    props: &[BatchProp],
    check: &mut dyn FnMut(&BatchProp) -> BatchCheck,
    open: O,
) -> ImageResult<()>
where
    D: BatchDevice,
    O: FnMut() -> ImageResult<D>,
{
    if props.is_empty() {
        return Ok(());
    }
    let shared = std::cell::RefCell::new(BatchShared { check, open });
    crate::video::uvc_device_gate::with_control_access(
        device_name,
        device_index,
        || run_batch::<D, O>(props, &shared),
        || run_batch::<D, O>(props, &shared),
    )
}

pub(crate) fn set_image_props(
    device_name: &str,
    device_index: u32,
    props: &[BatchProp],
    check: &mut dyn FnMut(&BatchProp) -> BatchCheck,
) -> ImageResult<()> {
    set_image_props_with(device_name, device_index, props, check, || {
        backend::open_batch_device(device_name, device_index)
    })
}

fn image_op_locks() -> &'static Mutex<HashMap<Uuid, Arc<Mutex<()>>>> {
    static LOCKS: OnceLock<Mutex<HashMap<Uuid, Arc<Mutex<()>>>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Per-camera lock serializing UVC image operations.
///
/// Lock order: image-op lock -> device gate -> short camera-manager access.
/// Never hold the camera-manager lock while waiting for the image-op lock.
pub(crate) fn image_op_lock(camera_id: Uuid) -> Arc<Mutex<()>> {
    let mut map = image_op_locks().lock().unwrap_or_else(|e| e.into_inner());
    map.entry(camera_id)
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

fn restore_epochs() -> &'static Mutex<HashMap<Uuid, u64>> {
    static EPOCHS: OnceLock<Mutex<HashMap<Uuid, u64>>> = OnceLock::new();
    EPOCHS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Register a new restore for a camera and return its epoch.
pub(crate) fn begin_restore(camera_id: Uuid) -> u64 {
    let mut epochs = restore_epochs().lock().unwrap_or_else(|e| e.into_inner());
    let epoch = epochs.entry(camera_id).or_insert(0);
    *epoch = epoch.wrapping_add(1);
    *epoch
}

pub(crate) fn restore_epoch(camera_id: Uuid) -> u64 {
    restore_epochs()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&camera_id)
        .copied()
        .unwrap_or(0)
}

// ── Platform backends ────────────────────────────────────────────────────────

#[cfg(windows)]
mod backend {
    use super::*;
    use windows::core::{Interface, GUID};
    use windows::Win32::Media::DirectShow::{
        IBaseFilter, ICreateDevEnum, IAMCameraControl, IAMVideoProcAmp, CameraControl_Flags_Auto,
        CameraControl_Flags_Manual, CameraControl_Exposure, CameraControl_Focus,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CreateBindCtx, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, IBindCtx, IEnumMoniker, IMoniker,
    };
    use windows::Win32::System::Com::StructuredStorage::IPropertyBag;
    use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_BSTR};

    const CLSID_SYSTEM_DEVICE_ENUM: GUID =
        GUID::from_u128(0x62be5d10_60eb_11d0_bd3b_00a0c911ce86);
    const CLSID_VIDEO_INPUT_DEVICE_CATEGORY: GUID =
        GUID::from_u128(0x860bb310_5d01_11d0_bd3b_00a0c911ce86);

    // VideoProcAmpProperty (MSDN) — integer property ids.
    const PA_BRIGHTNESS: i32 = 0;
    const PA_CONTRAST: i32 = 1;
    const PA_HUE: i32 = 2;
    const PA_SATURATION: i32 = 3;
    const PA_SHARPNESS: i32 = 4;
    const PA_GAMMA: i32 = 5;
    const PA_WHITE_BALANCE: i32 = 7;
    const PA_BACKLIGHT: i32 = 8;
    const PA_GAIN: i32 = 9;

    const FLAGS_AUTO: i32 = 0x0001;
    const FLAGS_MANUAL: i32 = 0x0002;

    struct ComGuard;
    impl ComGuard {
        fn init() -> ImageResult<Self> {
            unsafe {
                let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                if hr.is_err() && hr.0 != 1 && hr.0 as u32 != 0x80010106 {
                    return Err(AppError::Internal(format!(
                        "CoInitializeEx failed: 0x{:08X}",
                        hr.0 as u32
                    )));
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

    fn open_filter(
        device_name: &str,
        device_index: u32,
    ) -> ImageResult<(IBaseFilter, String)> {
        unsafe {
            let dev_enum: ICreateDevEnum =
                CoCreateInstance(&CLSID_SYSTEM_DEVICE_ENUM, None, CLSCTX_INPROC_SERVER).map_err(
                    |e| AppError::Internal(format!("SystemDeviceEnum: {e}")),
                )?;
            let mut enum_mon: Option<IEnumMoniker> = None;
            dev_enum
                .CreateClassEnumerator(&CLSID_VIDEO_INPUT_DEVICE_CATEGORY, &mut enum_mon, 0)
                .map_err(|e| AppError::Internal(format!("CreateClassEnumerator: {e}")))?;
            let enum_mon = enum_mon
                .ok_or_else(|| AppError::Internal("No video input devices found".into()))?;
            let bind_ctx: IBindCtx = CreateBindCtx(0)
                .map_err(|e| AppError::Internal(format!("CreateBindCtx: {e}")))?;

            let mut index: u32 = 0;
            let want = device_name.trim();
            loop {
                let mut monikers: [Option<IMoniker>; 1] = [None];
                let mut fetched = 0u32;
                let hr = enum_mon.Next(&mut monikers, Some(&mut fetched));
                if hr.is_err() || fetched == 0 {
                    break;
                }
                let moniker = monikers[0].take().ok_or_else(|| {
                    AppError::Internal("Moniker enumeration ended unexpectedly".into())
                })?;
                let friendly =
                    moniker_friendly_name(&moniker).unwrap_or_else(|| format!("Video device {index}"));
                let name_match = !want.is_empty()
                    && (friendly.eq_ignore_ascii_case(want)
                        || friendly.to_lowercase().contains(&want.to_lowercase())
                        || want.to_lowercase().contains(&friendly.to_lowercase()));
                let index_match = want.is_empty() && index == device_index;
                if name_match || index_match {
                    let filter: IBaseFilter =
                        moniker.BindToObject(&bind_ctx, None).map_err(|e| {
                            crate::video::uvc_device_gate::bind_error(&friendly, &e, e.code().0)
                        })?;
                    return Ok((filter, friendly));
                }
                index += 1;
            }
            Err(if want.is_empty() {
                AppError::Internal(format!("No UVC device at index {device_index}"))
            } else {
                AppError::Internal(format!(
                    "UVC device not found: '{want}' (index hint {device_index})"
                ))
            })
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
            var.Anonymous.Anonymous.Anonymous.bstrVal.to_string()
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

    struct Range {
        min: i32,
        max: i32,
        step: i32,
        default: i32,
        caps_flags: i32,
    }

    unsafe fn procamp_range(amp: &IAMVideoProcAmp, prop: i32) -> Option<Range> {
        let mut min = 0i32;
        let mut max = 0i32;
        let mut step = 1i32;
        let mut default = 0i32;
        let mut flags = 0i32;
        if amp
            .GetRange(prop, &mut min, &mut max, &mut step, &mut default, &mut flags)
            .is_err()
            || max <= min
        {
            return None;
        }
        Some(Range {
            min,
            max,
            step: step.max(1),
            default,
            caps_flags: flags,
        })
    }

    unsafe fn procamp_get(amp: &IAMVideoProcAmp, prop: i32) -> ImageResult<(i32, i32)> {
        let mut value = 0i32;
        let mut flags = 0i32;
        amp.Get(prop, &mut value, &mut flags)
            .map_err(|e| AppError::Internal(format!("IAMVideoProcAmp::Get: {e}")))?;
        Ok((value, flags))
    }

    unsafe fn camctrl_range(ctrl: &IAMCameraControl, prop: i32) -> Option<Range> {
        let mut min = 0i32;
        let mut max = 0i32;
        let mut step = 1i32;
        let mut default = 0i32;
        let mut flags = 0i32;
        if ctrl
            .GetRange(prop, &mut min, &mut max, &mut step, &mut default, &mut flags)
            .is_err()
            || max <= min
        {
            return None;
        }
        Some(Range {
            min,
            max,
            step: step.max(1),
            default,
            caps_flags: flags,
        })
    }

    unsafe fn camctrl_get(ctrl: &IAMCameraControl, prop: i32) -> ImageResult<(i32, i32)> {
        let mut value = 0i32;
        let mut flags = 0i32;
        ctrl.Get(prop, &mut value, &mut flags)
            .map_err(|e| AppError::Internal(format!("IAMCameraControl::Get: {e}")))?;
        Ok((value, flags))
    }

    fn supports_auto(caps_flags: i32) -> bool {
        (caps_flags & FLAGS_AUTO) != 0
    }

    fn is_auto(flags: i32) -> bool {
        (flags & FLAGS_AUTO) != 0
    }

    fn make_prop(
        id: &str,
        label: &str,
        r: &Range,
        value: i32,
        flags: i32,
        source: &str,
    ) -> UvcImageProp {
        UvcImageProp {
            id: id.into(),
            label: label.into(),
            min: r.min,
            max: r.max,
            step: r.step,
            default: r.default,
            value,
            supports_auto: supports_auto(r.caps_flags),
            auto: is_auto(flags),
            source: source.into(),
        }
    }

    pub fn read_caps(device_name: &str, device_index: u32) -> ImageResult<UvcImageCaps> {
        let _com = ComGuard::init()?;
        let (filter, friendly) = open_filter(device_name, device_index)?;
        read_caps_on_filter(&filter, &friendly)
    }

    fn read_caps_on_filter(filter: &IBaseFilter, friendly: &str) -> ImageResult<UvcImageCaps> {
        let mut props = Vec::new();

        unsafe {
            if let Ok(amp) = filter.cast::<IAMVideoProcAmp>() {
                let catalog = [
                    (PA_BRIGHTNESS, "brightness", "Brightness"),
                    (PA_CONTRAST, "contrast", "Contrast"),
                    (PA_SATURATION, "saturation", "Saturation"),
                    (PA_SHARPNESS, "sharpness", "Sharpness"),
                    (PA_GAMMA, "gamma", "Gamma"),
                    (PA_HUE, "hue", "Hue"),
                    (PA_WHITE_BALANCE, "white_balance", "White balance (K)"),
                    (PA_GAIN, "gain", "Gain"),
                    (PA_BACKLIGHT, "backlight", "Backlight compensation"),
                ];
                for (prop, id, label) in catalog {
                    if let Some(r) = procamp_range(&amp, prop) {
                        if let Ok((v, f)) = procamp_get(&amp, prop) {
                            props.push(make_prop(id, label, &r, v, f, "procamp"));
                        }
                    }
                }
            }

            if let Ok(ctrl) = filter.cast::<IAMCameraControl>() {
                if let Some(r) = camctrl_range(&ctrl, CameraControl_Exposure.0) {
                    if let Ok((v, f)) = camctrl_get(&ctrl, CameraControl_Exposure.0) {
                        props.push(make_prop(
                            "exposure",
                            "Exposure",
                            &r,
                            v,
                            f,
                            "camera_control",
                        ));
                    }
                }
                if let Some(r) = camctrl_range(&ctrl, CameraControl_Focus.0) {
                    if let Ok((v, f)) = camctrl_get(&ctrl, CameraControl_Focus.0) {
                        props.push(make_prop("focus", "Focus", &r, v, f, "camera_control"));
                    }
                }
            }
        }

        tracing::debug!(device = %friendly, n = props.len(), "UVC image caps");
        Ok(UvcImageCaps {
            device_name: friendly.to_string(),
            props,
        })
    }

    fn set_prop_on_filter(
        filter: &IBaseFilter,
        friendly: &str,
        prop_id: &str,
        value: i32,
        auto: Option<bool>,
    ) -> ImageResult<UvcImageProp> {
        let procamp_map: &[(&str, i32, &str)] = &[
            ("brightness", PA_BRIGHTNESS, "Brightness"),
            ("contrast", PA_CONTRAST, "Contrast"),
            ("saturation", PA_SATURATION, "Saturation"),
            ("sharpness", PA_SHARPNESS, "Sharpness"),
            ("gamma", PA_GAMMA, "Gamma"),
            ("hue", PA_HUE, "Hue"),
            ("white_balance", PA_WHITE_BALANCE, "White balance (K)"),
            ("gain", PA_GAIN, "Gain"),
            ("backlight", PA_BACKLIGHT, "Backlight compensation"),
        ];

        unsafe {
            if let Some(&(id, prop, label)) = procamp_map.iter().find(|x| x.0 == prop_id) {
                let amp: IAMVideoProcAmp = filter.cast().map_err(|e| {
                    AppError::Internal(format!("No IAMVideoProcAmp on '{friendly}': {e}"))
                })?;
                let r = procamp_range(&amp, prop).ok_or_else(|| {
                    AppError::Internal(format!("Property '{id}' not supported on '{friendly}'"))
                })?;
                let flags = if auto == Some(true) && supports_auto(r.caps_flags) {
                    FLAGS_AUTO
                } else {
                    FLAGS_MANUAL
                };
                let v = if flags == FLAGS_AUTO {
                    value
                } else {
                    value.clamp(r.min, r.max)
                };
                amp.Set(prop, v, flags).map_err(|e| {
                    AppError::Internal(format!("IAMVideoProcAmp::Set {id}: {e}"))
                })?;
                let (nv, nf) = procamp_get(&amp, prop)?;
                return Ok(make_prop(id, label, &r, nv, nf, "procamp"));
            }

            if prop_id == "exposure" || prop_id == "focus" {
                let ctrl: IAMCameraControl = filter.cast().map_err(|e| {
                    AppError::Internal(format!("No IAMCameraControl on '{friendly}': {e}"))
                })?;
                let (prop, label) = if prop_id == "exposure" {
                    (CameraControl_Exposure.0, "Exposure")
                } else {
                    (CameraControl_Focus.0, "Focus")
                };
                let r = camctrl_range(&ctrl, prop).ok_or_else(|| {
                    AppError::Internal(format!("Property '{prop_id}' not supported on '{friendly}'"))
                })?;
                let flags = if auto == Some(true) && supports_auto(r.caps_flags) {
                    CameraControl_Flags_Auto.0
                } else {
                    CameraControl_Flags_Manual.0
                };
                let v = if flags == CameraControl_Flags_Auto.0 {
                    value
                } else {
                    value.clamp(r.min, r.max)
                };
                ctrl.Set(prop, v, flags).map_err(|e| {
                    AppError::Internal(format!("IAMCameraControl::Set {prop_id}: {e}"))
                })?;
                let (nv, nf) = camctrl_get(&ctrl, prop)?;
                return Ok(make_prop(prop_id, label, &r, nv, nf, "camera_control"));
            }
        }

        Err(AppError::Internal(format!(
            "Unknown image property id: {prop_id}"
        )))
    }

    pub fn set_prop(
        device_name: &str,
        device_index: u32,
        prop_id: &str,
        value: i32,
        auto: Option<bool>,
    ) -> ImageResult<UvcImageProp> {
        let _com = ComGuard::init()?;
        let (filter, friendly) = open_filter(device_name, device_index)?;
        set_prop_on_filter(&filter, &friendly, prop_id, value, auto)
    }

    pub(super) struct BatchFilter {
        filter: IBaseFilter,
        friendly: String,
        _com: ComGuard,
    }

    impl BatchDevice for BatchFilter {
        fn set(
            &mut self,
            prop_id: &str,
            value: i32,
            auto: Option<bool>,
        ) -> ImageResult<UvcImageProp> {
            set_prop_on_filter(&self.filter, &self.friendly, prop_id, value, auto)
        }
    }

    impl ImageSessionDevice for BatchFilter {
        fn caps(&mut self) -> ImageResult<UvcImageCaps> {
            read_caps_on_filter(&self.filter, &self.friendly)
        }
    }

    pub(super) fn open_batch_device(
        device_name: &str,
        device_index: u32,
    ) -> ImageResult<BatchFilter> {
        let com = ComGuard::init()?;
        let (filter, friendly) = open_filter(device_name, device_index)?;
        Ok(BatchFilter {
            filter,
            friendly,
            _com: com,
        })
    }
}

#[cfg(not(windows))]
mod backend {
    use super::*;

    pub fn read_caps(_device_name: &str, _device_index: u32) -> ImageResult<UvcImageCaps> {
        Err(AppError::Internal(
            "UVC image controls are only supported on Windows".into(),
        ))
    }

    pub fn set_prop(
        _device_name: &str,
        _device_index: u32,
        _prop_id: &str,
        _value: i32,
        _auto: Option<bool>,
    ) -> ImageResult<UvcImageProp> {
        Err(AppError::Internal(
            "UVC image controls are only supported on Windows".into(),
        ))
    }

    pub(super) struct BatchUnsupported;

    impl BatchDevice for BatchUnsupported {
        fn set(
            &mut self,
            _prop_id: &str,
            _value: i32,
            _auto: Option<bool>,
        ) -> ImageResult<UvcImageProp> {
            Err(AppError::Internal(
                "UVC image controls are only supported on Windows".into(),
            ))
        }
    }

    impl ImageSessionDevice for BatchUnsupported {
        fn caps(&mut self) -> ImageResult<UvcImageCaps> {
            read_caps("", 0)
        }
    }

    pub(super) fn open_batch_device(
        _device_name: &str,
        _device_index: u32,
    ) -> ImageResult<BatchUnsupported> {
        Err(AppError::Internal(
            "UVC image controls are only supported on Windows".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prop_dto_roundtrip() {
        let p = UvcImageProp {
            id: "brightness".into(),
            label: "Brightness".into(),
            min: 0,
            max: 255,
            step: 1,
            default: 128,
            value: 100,
            supports_auto: false,
            auto: false,
            source: "procamp".into(),
        };
        let j = serde_json::to_string(&p).unwrap();
        let back: UvcImageProp = serde_json::from_str(&j).unwrap();
        assert_eq!(back.id, "brightness");
        assert_eq!(back.max, 255);
    }
    #[test]
    fn batch_apply_yields_at_most_once_for_n_props() {
        use std::cell::{Cell, RefCell};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        struct Device<'a>(&'a RefCell<Vec<String>>);
        impl BatchDevice for Device<'_> {
            fn set(
                &mut self,
                prop_id: &str,
                value: i32,
                auto: Option<bool>,
            ) -> ImageResult<UvcImageProp> {
                self.0.borrow_mut().push(prop_id.to_string());
                if prop_id == "contrast" {
                    return Err(AppError::Internal("unsupported property".into()));
                }
                Ok(UvcImageProp {
                    id: prop_id.to_string(),
                    label: String::new(),
                    min: 0,
                    max: 100,
                    step: 1,
                    default: 0,
                    value,
                    supports_auto: false,
                    auto: auto.unwrap_or(false),
                    source: String::new(),
                })
            }
        }

        let name = "uvc-image-batch-test";
        let index = 61;
        let gate = crate::video::uvc_device_gate::gate_for(name, index);
        gate.set_video_holding(true);
        let yields = Arc::new(AtomicUsize::new(0));
        let helper_gate = Arc::clone(&gate);
        let helper_yields = Arc::clone(&yields);
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let helper_done = Arc::clone(&done);
        let helper = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline && !helper_done.load(Ordering::SeqCst) {
                if helper_gate.should_yield() && helper_gate.video_holding() {
                    helper_yields.fetch_add(1, Ordering::SeqCst);
                    helper_gate.set_video_holding(false);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        });

        let written = RefCell::new(Vec::new());
        let opens = Cell::new(0);
        let props: Vec<BatchProp> = ["brightness", "contrast", "saturation", "sharpness"]
            .into_iter()
            .map(|id| (id.to_string(), 10, Some(false)))
            .collect();
        let result = set_image_props_with(name, index, &props, &mut |_| BatchCheck::Write, || {
            if gate.video_holding() {
                Err(AppError::Internal("device busy 0x80070020".into()))
            } else {
                opens.set(opens.get() + 1);
                Ok(Device(&written))
            }
        });
        done.store(true, Ordering::SeqCst);
        helper.join().unwrap();
        gate.set_video_holding(false);

        result.unwrap();
        assert_eq!(yields.load(Ordering::SeqCst), 1);
        assert_eq!(opens.get(), 1);
        assert_eq!(
            *written.borrow(),
            ["brightness", "contrast", "saturation", "sharpness"]
        );
        assert!(!gate.should_yield());
    }

}
