//! Minimal NDI Runtime FFI (dynamic load of `Processing.NDI.Lib.x64.dll`).
//! Inspired by Argus_PTZ `PTZControl.NDI.Interop` (find + recv only for MVP).

#![cfg(windows)]

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_float, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use libloading::{Library, Symbol};

use crate::models::AppError;
use crate::video::ndi_source::{frame_to_free, FrameToFree};

pub type FindInstance = *mut c_void;
pub type RecvInstance = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NdiSource {
    pub p_ndi_name: *const c_char,
    pub p_url_address: *const c_char,
}

#[repr(C)]
struct FindCreate {
    show_local_sources: bool,
    p_groups: *const c_char,
    p_extra_ips: *const c_char,
}

#[repr(C)]
struct RecvCreateV3 {
    source_to_connect_to: NdiSource,
    color_format: i32,
    bandwidth: i32,
    allow_video_fields: bool,
    p_ndi_recv_name: *const c_char,
}

/// Prefer BGRX/BGRA for easy JPEG encode (NDI enum value 0 on v5/v6).
const COLOR_BGRX_BGRA: i32 = 0;
/// Highest quality bandwidth.
const BANDWIDTH_HIGHEST: i32 = 100;

#[repr(C)]
pub struct VideoFrameV2 {
    pub xres: c_int,
    pub yres: c_int,
    pub four_cc: u32,
    pub frame_rate_n: c_int,
    pub frame_rate_d: c_int,
    pub picture_aspect_ratio: c_float,
    pub frame_format_type: c_int,
    pub timecode: i64,
    pub p_data: *const u8,
    pub line_stride_in_bytes: c_int,
    pub p_metadata: *const c_char,
    pub timestamp: i64,
}

#[repr(C)]
struct AudioFrameV2 {
    _sample_rate: c_int,
    _no_channels: c_int,
    _no_samples: c_int,
    _timecode: i64,
    _p_data: *mut c_float,
    _channel_stride: c_int,
    _p_metadata: *const c_char,
    _timestamp: i64,
}

#[repr(C)]
struct MetadataFrame {
    _length: c_int,
    _timecode: i64,
    _p_data: *mut c_char,
}

type FnInitialize = unsafe extern "C" fn() -> bool;
type FnDestroy = unsafe extern "C" fn();
type FnFindCreateV2 = unsafe extern "C" fn(*const FindCreate) -> FindInstance;
type FnFindDestroy = unsafe extern "C" fn(FindInstance);
type FnFindWait = unsafe extern "C" fn(FindInstance, u32) -> bool;
type FnFindGetSources = unsafe extern "C" fn(FindInstance, *mut u32) -> *const NdiSource;
type FnRecvCreateV3 = unsafe extern "C" fn(*const RecvCreateV3) -> RecvInstance;
type FnRecvDestroy = unsafe extern "C" fn(RecvInstance);
type FnRecvConnect = unsafe extern "C" fn(RecvInstance, *const NdiSource);
type FnRecvCaptureV2 = unsafe extern "C" fn(
    RecvInstance,
    *mut VideoFrameV2,
    *mut AudioFrameV2,
    *mut MetadataFrame,
    u32,
) -> i32;
type FnRecvFreeVideoV2 = unsafe extern "C" fn(RecvInstance, *const VideoFrameV2);
type FnRecvFreeAudioV2 = unsafe extern "C" fn(RecvInstance, *const AudioFrameV2);
type FnRecvFreeMetadata = unsafe extern "C" fn(RecvInstance, *const MetadataFrame);
type FnRecvPtzIsSupported = unsafe extern "C" fn(RecvInstance) -> bool;
type FnRecvPtzPanTiltSpeed = unsafe extern "C" fn(RecvInstance, f32, f32) -> bool;
type FnRecvPtzZoomSpeed = unsafe extern "C" fn(RecvInstance, f32) -> bool;
type FnRecvPtzPanTilt = unsafe extern "C" fn(RecvInstance, f32, f32) -> bool;
type FnRecvPtzZoom = unsafe extern "C" fn(RecvInstance, f32) -> bool;
type FnRecvPtzRecallPreset = unsafe extern "C" fn(RecvInstance, i32, f32) -> bool;

struct NdiPtzApi {
    is_supported: FnRecvPtzIsSupported,
    pan_tilt_speed: FnRecvPtzPanTiltSpeed,
    zoom_speed: FnRecvPtzZoomSpeed,
    pan_tilt: FnRecvPtzPanTilt,
    zoom: FnRecvPtzZoom,
    // Resolved so the PTZ API loads exactly as before; no caller yet.
    _recall_preset: FnRecvPtzRecallPreset,
}

struct NdiApi {
    _lib: Library,
    initialize: FnInitialize,
    // Required export (load still fails without it); never called.
    _destroy: FnDestroy,
    find_create_v2: FnFindCreateV2,
    find_destroy: FnFindDestroy,
    find_wait: FnFindWait,
    find_get_sources: FnFindGetSources,
    recv_create_v3: FnRecvCreateV3,
    recv_destroy: FnRecvDestroy,
    recv_connect: FnRecvConnect,
    recv_capture_v2: FnRecvCaptureV2,
    recv_free_video_v2: FnRecvFreeVideoV2,
    recv_free_audio_v2: Option<FnRecvFreeAudioV2>,
    recv_free_metadata: Option<FnRecvFreeMetadata>,
    ptz: Option<NdiPtzApi>,
}

static API: OnceLock<Result<NdiApi, String>> = OnceLock::new();

fn candidate_dll_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    // Prefer NDI 6 Runtime (user machine has this).
    let pf = std::env::var_os("ProgramFiles").map(PathBuf::from);
    if let Some(pf) = pf {
        paths.push(pf.join(r"NDI\NDI 6 Runtime\v6\Processing.NDI.Lib.x64.dll"));
        paths.push(pf.join(r"NDI\NDI 5 Runtime\v5\Processing.NDI.Lib.x64.dll"));
        paths.push(pf.join(r"NDI\NDI 6 SDK\Bin\x64\Processing.NDI.Lib.x64.dll"));
        paths.push(pf.join(r"NDI\NDI 5 SDK\Bin\x64\Processing.NDI.Lib.x64.dll"));
    }
    paths.push(PathBuf::from("Processing.NDI.Lib.x64.dll"));
    paths
}

fn load_api() -> Result<&'static NdiApi, AppError> {
    let slot = API.get_or_init(|| {
        let mut last_err = String::from("NDI Runtime DLL not found");
        for path in candidate_dll_paths() {
            match unsafe { load_from_path(&path) } {
                Ok(api) => {
                    tracing::info!(path = %path.display(), "NDI Runtime loaded");
                    return Ok(api);
                }
                Err(e) => {
                    last_err = format!("{}: {e}", path.display());
                }
            }
        }
        Err(last_err)
    });
    match slot {
        Ok(api) => Ok(api),
        Err(e) => Err(AppError::VideoError(format!(
            "NDI unavailable ({e}). Install NDI Runtime 5/6 (x64)."
        ))),
    }
}

unsafe fn load_from_path(path: &Path) -> Result<NdiApi, String> {
    let lib = Library::new(path).map_err(|e| e.to_string())?;
    let initialize: Symbol<FnInitialize> = lib
        .get(b"NDIlib_initialize\0")
        .map_err(|e| e.to_string())?;
    let destroy: Symbol<FnDestroy> = lib.get(b"NDIlib_destroy\0").map_err(|e| e.to_string())?;
    let find_create_v2: Symbol<FnFindCreateV2> = lib
        .get(b"NDIlib_find_create_v2\0")
        .map_err(|e| e.to_string())?;
    let find_destroy: Symbol<FnFindDestroy> = lib
        .get(b"NDIlib_find_destroy\0")
        .map_err(|e| e.to_string())?;
    let find_wait: Symbol<FnFindWait> = lib
        .get(b"NDIlib_find_wait_for_sources\0")
        .map_err(|e| e.to_string())?;
    let find_get_sources: Symbol<FnFindGetSources> = lib
        .get(b"NDIlib_find_get_current_sources\0")
        .map_err(|e| e.to_string())?;
    let recv_create_v3: Symbol<FnRecvCreateV3> = lib
        .get(b"NDIlib_recv_create_v3\0")
        .map_err(|e| e.to_string())?;
    let recv_destroy: Symbol<FnRecvDestroy> = lib
        .get(b"NDIlib_recv_destroy\0")
        .map_err(|e| e.to_string())?;
    let recv_connect: Symbol<FnRecvConnect> = lib
        .get(b"NDIlib_recv_connect\0")
        .map_err(|e| e.to_string())?;
    let recv_capture_v2: Symbol<FnRecvCaptureV2> = lib
        .get(b"NDIlib_recv_capture_v2\0")
        .map_err(|e| e.to_string())?;
    let recv_free_video_v2: Symbol<FnRecvFreeVideoV2> = lib
        .get(b"NDIlib_recv_free_video_v2\0")
        .map_err(|e| e.to_string())?;
    let recv_free_audio_v2: Option<Symbol<FnRecvFreeAudioV2>> =
        lib.get(b"NDIlib_recv_free_audio_v2\0").ok();
    let recv_free_metadata: Option<Symbol<FnRecvFreeMetadata>> =
        lib.get(b"NDIlib_recv_free_metadata\0").ok();

    let ptz = (|| -> Option<NdiPtzApi> {
        let is_supported: Symbol<FnRecvPtzIsSupported> =
            lib.get(b"NDIlib_recv_ptz_is_supported\0").ok()?;
        let pan_tilt_speed: Symbol<FnRecvPtzPanTiltSpeed> =
            lib.get(b"NDIlib_recv_ptz_pan_tilt_speed\0").ok()?;
        let zoom_speed: Symbol<FnRecvPtzZoomSpeed> =
            lib.get(b"NDIlib_recv_ptz_zoom_speed\0").ok()?;
        let pan_tilt: Symbol<FnRecvPtzPanTilt> = lib.get(b"NDIlib_recv_ptz_pan_tilt\0").ok()?;
        let zoom: Symbol<FnRecvPtzZoom> = lib.get(b"NDIlib_recv_ptz_zoom\0").ok()?;
        let recall_preset: Symbol<FnRecvPtzRecallPreset> =
            lib.get(b"NDIlib_recv_ptz_recall_preset\0").ok()?;
        Some(NdiPtzApi {
            is_supported: *is_supported,
            pan_tilt_speed: *pan_tilt_speed,
            zoom_speed: *zoom_speed,
            pan_tilt: *pan_tilt,
            zoom: *zoom,
            _recall_preset: *recall_preset,
        })
    })();

    // Copy function pointers out of Symbol (valid while Library lives).
    let api = NdiApi {
        initialize: *initialize,
        _destroy: *destroy,
        find_create_v2: *find_create_v2,
        find_destroy: *find_destroy,
        find_wait: *find_wait,
        find_get_sources: *find_get_sources,
        recv_create_v3: *recv_create_v3,
        recv_destroy: *recv_destroy,
        recv_connect: *recv_connect,
        recv_capture_v2: *recv_capture_v2,
        recv_free_video_v2: *recv_free_video_v2,
        recv_free_audio_v2: recv_free_audio_v2.map(|s| *s),
        recv_free_metadata: recv_free_metadata.map(|s| *s),
        ptz,
        _lib: lib,
    };

    if !(api.initialize)() {
        return Err("NDIlib_initialize failed".into());
    }
    Ok(api)
}

/// Discover NDI source names (blocking, ~1s).
pub fn list_source_names() -> Result<Vec<String>, AppError> {
    let api = load_api()?;
    unsafe {
        let create = FindCreate {
            show_local_sources: true,
            p_groups: std::ptr::null(),
            p_extra_ips: std::ptr::null(),
        };
        let find = (api.find_create_v2)(&create);
        if find.is_null() {
            return Err(AppError::VideoError("NDI find_create failed".into()));
        }
        let _ = (api.find_wait)(find, 1000);
        let mut count: u32 = 0;
        let sources = (api.find_get_sources)(find, &mut count);
        let mut out = Vec::with_capacity(count as usize);
        if !sources.is_null() && count > 0 {
            for i in 0..count as isize {
                let s = *sources.offset(i);
                if !s.p_ndi_name.is_null() {
                    let name = CStr::from_ptr(s.p_ndi_name).to_string_lossy().into_owned();
                    if !name.is_empty() {
                        out.push(name);
                    }
                }
            }
        }
        (api.find_destroy)(find);
        out.sort();
        out.dedup();
        Ok(out)
    }
}

pub struct NdiReceiver {
    api: &'static NdiApi,
    recv: RecvInstance,
    /// Keep CString alive for connected source name.
    _name: CString,
}

impl NdiReceiver {
    pub fn connect(source_name: &str) -> Result<Self, AppError> {
        let api = load_api()?;
        let name = CString::new(source_name.trim())
            .map_err(|_| AppError::VideoError("Invalid NDI source name".into()))?;
        if name.as_bytes().is_empty() {
            return Err(AppError::VideoError("NDI source name is empty".into()));
        }
        unsafe {
            let src = NdiSource {
                p_ndi_name: name.as_ptr(),
                p_url_address: std::ptr::null(),
            };
            let create = RecvCreateV3 {
                source_to_connect_to: src,
                color_format: COLOR_BGRX_BGRA,
                bandwidth: BANDWIDTH_HIGHEST,
                allow_video_fields: false,
                p_ndi_recv_name: std::ptr::null(),
            };
            let recv = (api.recv_create_v3)(&create);
            if recv.is_null() {
                return Err(AppError::VideoError(
                    "NDI recv_create failed (is Runtime installed?)".into(),
                ));
            }
            (api.recv_connect)(recv, &src);
            Ok(Self {
                api,
                recv,
                _name: name,
            })
        }
    }

    /// Capture one video frame (timeout ms). Returns BGRA bytes + size.
    pub fn capture_bgra(&self, timeout_ms: u32) -> Result<Option<(u32, u32, Vec<u8>)>, AppError> {
        struct VideoFrameGuard<'a> {
            free: FnRecvFreeVideoV2,
            recv: RecvInstance,
            frame: &'a VideoFrameV2,
        }
        impl Drop for VideoFrameGuard<'_> {
            fn drop(&mut self) {
                unsafe { (self.free)(self.recv, self.frame) }
            }
        }

        unsafe {
            let mut video = std::mem::zeroed::<VideoFrameV2>();
            let mut audio = std::mem::zeroed::<AudioFrameV2>();
            let mut meta = std::mem::zeroed::<MetadataFrame>();
            let ty = (self.api.recv_capture_v2)(
                self.recv,
                &mut video,
                &mut audio,
                &mut meta,
                timeout_ms,
            );
            match frame_to_free(ty) {
                FrameToFree::Audio => {
                    if let Some(free) = self.api.recv_free_audio_v2 {
                        (free)(self.recv, &audio as *const AudioFrameV2);
                    }
                    return Ok(None);
                }
                FrameToFree::Metadata => {
                    if let Some(free) = self.api.recv_free_metadata {
                        (free)(self.recv, &meta as *const MetadataFrame);
                    }
                    return Ok(None);
                }
                FrameToFree::Error => {
                    return Err(AppError::VideoError("NDI receive error".into()));
                }
                FrameToFree::None => return Ok(None),
                FrameToFree::Video => {}
            }
            let _guard = VideoFrameGuard {
                free: self.api.recv_free_video_v2,
                recv: self.recv,
                frame: &video,
            };
            if video.p_data.is_null() || video.xres <= 0 || video.yres <= 0 {
                return Ok(None);
            }
            let w = video.xres as u32;
            let h = video.yres as u32;
            let row_bytes = match (w as usize).checked_mul(4) {
                Some(n) => n,
                None => return Ok(None),
            };
            let stride = if video.line_stride_in_bytes <= 0 {
                row_bytes
            } else {
                video.line_stride_in_bytes as usize
            };
            if stride < row_bytes {
                return Ok(None);
            }
            let total = match (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(4))
            {
                Some(n) => n,
                None => return Ok(None),
            };
            let mut bgra = vec![0u8; total];
            for y in 0..h as usize {
                let row = match y.checked_mul(stride) {
                    Some(n) => n,
                    None => return Ok(None),
                };
                let src = video.p_data.add(row);
                let dst = y * row_bytes;
                std::ptr::copy_nonoverlapping(src, bgra[dst..].as_mut_ptr(), row_bytes);
            }
            Ok(Some((w, h, bgra)))
        }
    }

    pub fn ptz_is_supported(&self) -> bool {
        let Some(ptz) = self.api.ptz.as_ref() else {
            return false;
        };
        unsafe { (ptz.is_supported)(self.recv) }
    }

    /// Relative pan/tilt speed (NDI: typically −1…1).
    pub fn ptz_pan_tilt_speed(&self, pan: f32, tilt: f32) -> Result<(), AppError> {
        let ptz = self.api.ptz.as_ref().ok_or_else(|| {
            AppError::Internal("NDI Runtime has no PTZ exports".into())
        })?;
        let ok = unsafe { (ptz.pan_tilt_speed)(self.recv, pan, tilt) };
        if ok {
            Ok(())
        } else {
            Err(AppError::Internal(
                "NDI PTZ pan/tilt speed rejected (source may not support PTZ)".into(),
            ))
        }
    }

    pub fn ptz_zoom_speed(&self, zoom: f32) -> Result<(), AppError> {
        let ptz = self.api.ptz.as_ref().ok_or_else(|| {
            AppError::Internal("NDI Runtime has no PTZ exports".into())
        })?;
        let ok = unsafe { (ptz.zoom_speed)(self.recv, zoom) };
        if ok {
            Ok(())
        } else {
            Err(AppError::Internal(
                "NDI PTZ zoom speed rejected (source may not support PTZ)".into(),
            ))
        }
    }

    pub fn ptz_pan_tilt_absolute(&self, pan: f32, tilt: f32) -> Result<(), AppError> {
        let ptz = self.api.ptz.as_ref().ok_or_else(|| {
            AppError::Internal("NDI Runtime has no PTZ exports".into())
        })?;
        let ok = unsafe { (ptz.pan_tilt)(self.recv, pan, tilt) };
        if ok {
            Ok(())
        } else {
            Err(AppError::Internal("NDI PTZ absolute pan/tilt rejected".into()))
        }
    }

    pub fn ptz_zoom_absolute(&self, zoom: f32) -> Result<(), AppError> {
        let ptz = self.api.ptz.as_ref().ok_or_else(|| {
            AppError::Internal("NDI Runtime has no PTZ exports".into())
        })?;
        let ok = unsafe { (ptz.zoom)(self.recv, zoom) };
        if ok {
            Ok(())
        } else {
            Err(AppError::Internal("NDI PTZ absolute zoom rejected".into()))
        }
    }
}

impl Drop for NdiReceiver {
    fn drop(&mut self) {
        if !self.recv.is_null() {
            unsafe {
                (self.api.recv_destroy)(self.recv);
            }
            self.recv = std::ptr::null_mut();
        }
    }
}

// NdiApi must be Sync for OnceLock; function pointers are Sync.
unsafe impl Send for NdiApi {}
unsafe impl Sync for NdiApi {}
unsafe impl Send for NdiReceiver {}
// PTZ + capture share the receiver under a Mutex (see ndi_registry / NdiVideoSource).
unsafe impl Sync for NdiReceiver {}
