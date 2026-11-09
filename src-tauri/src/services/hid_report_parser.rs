#![cfg(target_os = "windows")]

use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::path::Path;
use std::ptr;

use tracing;
use windows::core::PCWSTR;
use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;

use crate::models::VendorProfile;

const USAGE_GENERIC_DESKTOP: u16 = 0x01;
const USAGE_BUTTON: u16 = 0x09;

const HID_USAGE_AXES: &[(u16, &str)] = &[
    (0x30, "left_x"),
    (0x31, "left_y"),
    (0x32, "lt"),
    (0x33, "right_x"),
    (0x34, "right_y"),
    (0x35, "rt"),
];

const HAT_SWITCH_USAGE: u16 = 0x39;

/// Cardinal hat axes used by discover_profile / extract_all (overlapping diagonals).
const HAT_DIRECTIONS: &[(u8, &str)] = &[
    (0, "dpad_up"),
    (1, "dpad_right"),
    (2, "dpad_down"),
    (3, "dpad_left"),
];

/// Discrete 8-way hat nibble (0–7) → button name for mapping / record mode.
const HAT_8_WAY: &[(u32, &str)] = &[
    (0, "dpad_up"),
    (1, "dpad_up_right"),
    (2, "dpad_right"),
    (3, "dpad_down_right"),
    (4, "dpad_down"),
    (5, "dpad_down_left"),
    (6, "dpad_left"),
    (7, "dpad_up_left"),
];

/// Bundled controller profile JSON embedded at compile time.
/// Files on disk use underscore (`VID_PID.json`); map keys stay `VID:PID`.
pub const BUNDLED_PROFILES: &[(&str, &str)] = &[
    ("054C:05C4", include_str!("../../controller-profiles/054C_05C4.json")),
    ("054C:09CC", include_str!("../../controller-profiles/054C_09CC.json")),
];

/// Load all vendor profiles from a directory of JSON files (named `VID_PID.json`),
/// falling back to embedded profiles if the directory is missing or empty.
/// Returns map keyed by `{VID}:{PID}` (underscores in the filename become colons).
pub fn load_vendor_profiles(dir: &Path) -> HashMap<String, VendorProfile> {
    // Try loading from directory first (user-editable)
    if let Ok(read_dir) = fs::read_dir(dir) {
        let mut profiles: HashMap<String, VendorProfile> = HashMap::new();
        for entry in read_dir.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let stem = match path.file_stem().and_then(|s| s.to_str()) {
                Some(s) => s.to_string(),
                None => continue,
            };
            match fs::read_to_string(&path) {
                Ok(content) => match serde_json::from_str::<VendorProfile>(&content) {
                    Ok(profile) => {
                        let key = stem.replace('_', ":");
                        tracing::debug!("load_vendor_profiles: loaded '{}' [{}]", key, profile.name);
                        profiles.insert(key, profile);
                    }
                    Err(e) => {
                        tracing::warn!("load_vendor_profiles: failed to parse '{}': {}", stem, e);
                    }
                },
                Err(e) => {
                    tracing::warn!("load_vendor_profiles: failed to read '{}': {}", path.display(), e);
                }
            }
        }
        if !profiles.is_empty() {
            tracing::debug!("load_vendor_profiles: loaded {} profile(s) from '{}'", profiles.len(), dir.display());
            return profiles;
        }
    }

    // Fall back to embedded profiles
    let mut profiles: HashMap<String, VendorProfile> = HashMap::new();
    for (key, json) in BUNDLED_PROFILES {
        match serde_json::from_str::<VendorProfile>(json) {
            Ok(profile) => {
                tracing::info!("load_vendor_profiles: embedded '{}' [{}]", key, profile.name);
                profiles.insert(key.to_string(), profile);
            }
            Err(e) => {
                tracing::warn!("load_vendor_profiles: failed to parse embedded '{}': {}", key, e);
            }
        }
    }
    tracing::info!("load_vendor_profiles: using {} embedded profile(s)", profiles.len());
    profiles
}

/// Pre-filtered vendor axes for a specific controller, for fast lookup during polling.
struct VendorOverride {
    name: String,
    offset: usize,
    logical_min: i32,
    logical_max: i32,
    inverted: bool,
    bit_index: Option<u8>,
    mapping_type: String,
    bit_size: u16,
}

#[derive(Clone)]
pub struct DiscoveredAxis {
    pub name: &'static str,
    pub usage_page: u16,
    pub usage: u16,
    pub link_collection: u16,
    pub report_id: u8,
    pub logical_min: i32,
    pub logical_max: i32,
    pub bit_size: u16,
    pub byte_offset: u8,
    pub hat_direction: Option<u8>,
}

pub struct RuntimeHandle {
    pub preparsed_data: PHIDP_PREPARSED_DATA,
    pub report_size: u16,
    pub output_report_size: u16,
    pub axes: Vec<DiscoveredAxis>,
    device_handle: Option<HANDLE>,
    vendor_overrides: Vec<VendorOverride>,
    /// Preferred HID input report ID for control (from vendor profile or primary axes).
    pub preferred_report_id: Option<u8>,
}

impl RuntimeHandle {
    pub fn read_value(&self, axis: &DiscoveredAxis, report: &[u8]) -> f64 {
        if let Some(dir) = axis.hat_direction {
            let mut raw: u32 = 0;
            let status = unsafe {
                HidP_GetUsageValue(
                    HIDP_REPORT_TYPE(0),
                    axis.usage_page,
                    Some(axis.link_collection),
                    axis.usage,
                    &mut raw,
                    self.preparsed_data,
                    report,
                )
            };
            if status == HIDP_STATUS_SUCCESS {
                let lo = axis.logical_min as u32;
                let hi = axis.logical_max as u32;
                return if raw >= lo && raw <= hi {
                    let adjusted = raw - lo;
                    let pressed = match dir {
                        0 => adjusted == 0 || adjusted == 1 || adjusted == 7,
                        1 => adjusted >= 1 && adjusted <= 3,
                        2 => adjusted >= 3 && adjusted <= 5,
                        3 => adjusted >= 5 && adjusted <= 7,
                        _ => false,
                    };
                    if pressed { 1.0 } else { 0.0 }
                } else {
                    0.0
                };
            }
            let report_id = report.first().copied().unwrap_or(0);
            return self.try_vendor_extract(axis.name, report_id, report).unwrap_or(0.0);
        }

        let mut raw: u32 = 0;
        let status = unsafe {
            HidP_GetUsageValue(
                HIDP_REPORT_TYPE(0),
                axis.usage_page,
                Some(axis.link_collection),
                axis.usage,
                &mut raw,
                self.preparsed_data,
                report,
            )
        };
        if status == HIDP_STATUS_SUCCESS {
            return normalize_hid_value(raw, axis.logical_min, axis.logical_max, axis.bit_size);
        }

        // HID extraction failed â€” try vendor report fallback (raw byte offset)
        let report_id = report.first().copied().unwrap_or(0);
        let val = self.try_vendor_extract(axis.name, report_id, report);
        if val.is_some() {
            return val.unwrap();
        }

        tracing::trace!(
            "HidP_GetUsageValue failed for '{}' usage=0x{:04X} rid=0x{:02X} coll={} buf_rid=0x{:02X} status=0x{:08X} report_len={}",
            axis.name, axis.usage, axis.report_id, axis.link_collection, report_id, status.0, report.len()
        );
        0.0
    }

    /// Try extracting an axis value from a vendor report at a known byte offset.
    /// Returns `None` if no vendor override exists for this axis+report combination.
    fn try_vendor_extract(&self, name: &str, _report_id: u8, report: &[u8]) -> Option<f64> {
        let ov = self.vendor_overrides.iter().find(|o| o.name == name)?;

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
                    Some(1) => adjusted >= 1 && adjusted <= 3,
                    Some(2) => adjusted >= 3 && adjusted <= 5,
                    Some(3) => adjusted >= 5 && adjusted <= 7,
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

    /// Whether the device exposes more than one HID report ID on value caps.
    fn has_multiple_report_ids(&self) -> bool {
        let mut seen: Option<u8> = None;
        for a in &self.axes {
            match seen {
                None => seen = Some(a.report_id),
                Some(id) if id != a.report_id => return true,
                _ => {}
            }
        }
        false
    }

    /// Axes relevant to the report currently in `report` (first byte = report ID when multi-RID).
    fn axes_for_report<'a>(&'a self, report: &[u8]) -> impl Iterator<Item = &'a DiscoveredAxis> + 'a {
        let multi = self.has_multiple_report_ids();
        let report_id = report.first().copied().unwrap_or(0);
        self.axes
            .iter()
            .filter(move |a| should_poll_axis(multi, a.report_id, report_id))
    }

    /// Extract axis values for the current report only (skips other report IDs).
    /// Avoids wasted `HidP_GetUsageValue` calls that fail when the buffer is for a different RID.
    pub fn extract_all(&self, report: &[u8]) -> Vec<(&'static str, f64)> {
        self.axes_for_report(report)
            .map(|a| (a.name, self.read_value(a, report)))
            .collect()
    }

    pub fn has_vendor_mappings(&self) -> bool {
        !self.vendor_overrides.is_empty()
    }

    /// Fast path for Controller Remap / PTZ: only evaluate vendor-profile mappings
    /// (byte offsets / bits) — no HidP_GetUsageValue over every discovered axis.
    pub fn extract_vendor_mapped(&self, report: &[u8]) -> std::collections::HashMap<String, f64> {
        use std::collections::HashMap;
        let report_id = report.first().copied().unwrap_or(0);
        let mut map = HashMap::with_capacity(self.vendor_overrides.len());
        for ov in &self.vendor_overrides {
            if map.contains_key(&ov.name) {
                continue;
            }
            if let Some(v) = self.try_vendor_extract(&ov.name, report_id, report) {
                map.insert(ov.name.clone(), v);
            }
        }
        map
    }

    /// Prefer vendor mappings when present; otherwise HID axes for this report ID.
    pub fn extract_for_control(&self, report: &[u8]) -> std::collections::HashMap<String, f64> {
        if self.has_vendor_mappings() {
            self.extract_vendor_mapped(report)
        } else {
            self.extract_all(report)
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect()
        }
    }

    /// Currently pressed digital controls as **UPPERCASE** names (buttons + dpad).
    /// Uses vendor overrides when present; otherwise returns empty (caller may fall back).
    pub fn extract_pressed_control_buttons(&self, report: &[u8]) -> Vec<String> {
        use crate::services::button_action_service::normalize_control_name;

        let mut out: Vec<String> = Vec::new();
        if !self.has_vendor_mappings() {
            return out;
        }

        let report_id = report.first().copied().unwrap_or(0);
        for ov in &self.vendor_overrides {
            if ov.mapping_type != "button" {
                continue;
            }
            if let Some(v) = self.try_vendor_extract(&ov.name, report_id, report) {
                if v > 0.5 {
                    let n = normalize_control_name(&ov.name);
                    if !n.is_empty() && !out.iter().any(|x| x == &n) {
                        out.push(n);
                    }
                }
            }
        }

        for dpad in self.extract_dpad_buttons(report) {
            let n = normalize_control_name(&dpad);
            if !n.is_empty() && !out.iter().any(|x| x == &n) {
                out.push(n);
            }
        }
        out
    }

    /// Discrete dpad directions currently pressed, as button names (8-way).
    /// Used for CONTROLLER_BUTTON_PRESSED / action combos (e.g. `DPAD_UP_LEFT`).
    pub fn extract_dpad_buttons(&self, report: &[u8]) -> Vec<String> {
        let mut out = Vec::new();

        // HID hat switch (usage 0x39) → single discrete direction including diagonals.
        // Prefer a hat on the current report ID when the device has multiple RIDs.
        if let Some(axis) = self
            .axes_for_report(report)
            .find(|a| a.hat_direction.is_some())
            .or_else(|| self.axes.iter().find(|a| a.hat_direction.is_some()))
        {
            let mut raw: u32 = 0;
            let status = unsafe {
                HidP_GetUsageValue(
                    HIDP_REPORT_TYPE(0),
                    axis.usage_page,
                    Some(axis.link_collection),
                    axis.usage,
                    &mut raw,
                    self.preparsed_data,
                    report,
                )
            };
            if status == HIDP_STATUS_SUCCESS {
                let lo = axis.logical_min as u32;
                let hi = axis.logical_max as u32;
                if raw >= lo && raw <= hi {
                    let adjusted = raw - lo;
                    if let Some((_, name)) = HAT_8_WAY.iter().find(|(v, _)| *v == adjusted) {
                        out.push((*name).to_string());
                    }
                }
            }
        }

        // Vendor nibble hat (mapping_type dpad, multi-bit) → same 8-way mapping.
        for ov in &self.vendor_overrides {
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
        for ov in &self.vendor_overrides {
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

        out
    }

    /// Request a specific input report by ID using HidD_GetInputReport.
    /// buf must be at least `report_size` bytes.
    /// On success, buf[0] contains the report ID and buf[1..] the report data.
    /// Returns false if the device handle has been closed.
    pub fn read_report(&self, report_id: u8, buf: &mut [u8]) -> bool {
        let handle = match self.device_handle.as_ref() {
            Some(h) => *h,
            None => return false,
        };
        if buf.len() < self.report_size as usize {
            return false;
        }
        buf[0] = report_id;
        unsafe {
            HidD_GetInputReport(
                handle,
                buf.as_mut_ptr() as *mut _,
                buf.len() as u32,
            )
        }
    }

    /// Send an output report to the device (used to initialize PS4 controllers
    /// so they start sending the standard gamepad input report 0x01).
    /// buf[0] is the output report ID, rest is the report data.
    /// Returns false if the device handle has been closed.
    pub fn send_output_report(&self, buf: &[u8]) -> bool {
        let handle = match self.device_handle.as_ref() {
            Some(h) => *h,
            None => return false,
        };
        unsafe {
            HidD_SetOutputReport(
                handle,
                buf.as_ptr() as *const _,
                buf.len() as u32,
            )
        }
    }

    /// Close the underlying device handle (CreateFileW) to avoid holding
    /// a duplicate handle when hidapi's open_path provides its own.
    /// After calling this, read_report() and send_output_report() return false.
    /// extract_all() continues to work because it only needs preparsed_data.
    pub fn close_device(&mut self) {
        if let Some(handle) = self.device_handle.take() {
            unsafe {
                let _ = CloseHandle(handle);
            }
            tracing::trace!("RuntimeHandle::close_device: closed device handle");
        }
    }
}

impl Drop for RuntimeHandle {
    fn drop(&mut self) {
        unsafe {
            HidD_FreePreparsedData(self.preparsed_data);
        }
        if let Some(handle) = self.device_handle.take() {
            unsafe {
                let _ = CloseHandle(handle);
            }
        }
    }
}

/// Center-map a raw HID logical value to [-1, 1].
/// Sticks rest near 0; triggers that rest at the low end of an unsigned range rest near -1.
fn normalize_hid_value(raw: u32, logical_min: i32, logical_max: i32, bit_size: u16) -> f64 {
    let val: f64 = if logical_min < 0 {
        let v = if bit_size <= 8 {
            (raw as i8) as f64
        } else if bit_size <= 16 {
            (raw as i16) as f64
        } else {
            raw as f64
        };
        v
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

pub struct RuntimeProfile {
    pub name: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub runtime: RuntimeHandle,
    pub ui_axes: Vec<String>,
    pub button_count: u16,
    pub button_byte_offsets: Vec<u8>,
    pub discovery_dump: String,
}

impl RuntimeProfile {
    pub fn report_size(&self) -> usize {
        self.runtime.report_size as usize
    }

    pub fn axis_names(&self) -> Vec<&str> {
        self.runtime.axes.iter().map(|a| a.name).collect()
    }
}

pub fn discover_profile(device_path: &str, product_name: &str, vendor_id: u16, product_id: u16, vendor_profiles: &HashMap<String, VendorProfile>) -> Result<RuntimeProfile, String> {
    let wide: Vec<u16> = device_path
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let handle = unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            0x80000000u32 | 0x40000000u32, // GENERIC_READ | GENERIC_WRITE
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .map_err(|e| format!("CreateFileW failed: {}", e))?;

    let mut preparsed: PHIDP_PREPARSED_DATA = PHIDP_PREPARSED_DATA(ptr::null_mut::<c_void>() as isize);
    if unsafe { HidD_GetPreparsedData(handle, &mut preparsed) } == false
        || preparsed.0 == ptr::null_mut::<c_void>() as isize
    {
        unsafe { let _ = CloseHandle(handle); }
        return Err("HidD_GetPreparsedData failed".into());
    }

    let mut caps = HIDP_CAPS::default();
    let status = unsafe { HidP_GetCaps(preparsed, &mut caps) };
    if status != HIDP_STATUS_SUCCESS {
        unsafe { HidD_FreePreparsedData(preparsed); let _ = CloseHandle(handle); }
        return Err("HidP_GetCaps failed".into());
    }

    let report_size = caps.InputReportByteLength;
    tracing::trace!(
        "discover_profile: InputReportByteLength={} NumberInputValueCaps={} NumberInputButtonCaps={}",
        report_size, caps.NumberInputValueCaps, caps.NumberInputButtonCaps
    );

    let mut value_caps_len = caps.NumberInputValueCaps;
    if value_caps_len == 0 {
        unsafe { HidD_FreePreparsedData(preparsed); let _ = CloseHandle(handle); }
        return Err("No input value caps".into());
    }

    let mut value_caps = vec![HIDP_VALUE_CAPS::default(); value_caps_len as usize];
    let status = unsafe {
        HidP_GetValueCaps(
            HIDP_REPORT_TYPE(0),
            value_caps.as_mut_ptr(),
            &mut value_caps_len,
            preparsed,
        )
    };
    if status != HIDP_STATUS_SUCCESS {
        unsafe { HidD_FreePreparsedData(preparsed); let _ = CloseHandle(handle); }
        return Err("HidP_GetValueCaps failed".into());
    }
    value_caps.truncate(value_caps_len as usize);

    unsafe {
        for (i, cap) in value_caps.iter().enumerate() {
            let u = if cap.IsRange {
                cap.Anonymous.Range.UsageMin
            } else {
                cap.Anonymous.NotRange.Usage
            };
            tracing::info!(
                "discover_profile: cap[{}] page=0x{:04X} usage=0x{:04X} rid=0x{:02X} coll={} bits={} range=[{},{}] isRange={}",
                i, cap.UsagePage, u, cap.ReportID, cap.LinkCollection,
                cap.BitSize, cap.LogicalMin, cap.LogicalMax, cap.IsRange
            );
        }
    }

    let mut axes: Vec<DiscoveredAxis> = Vec::new();
    let mut has_z = false;
    let mut has_rz = false;
    let mut has_hat = false;
    let mut report_bit_positions = [0u16; 256];
    let mut cap_start_bits: Vec<u16> = Vec::new();
    let mut button_byte_offsets: Vec<u8> = Vec::new();
    let has_report_id = value_caps.iter().any(|c| c.ReportID > 0);
    let report_id_offset: u8 = if has_report_id { 1 } else { 0 };
    tracing::info!(
        "discover_profile: has_report_id={} report_id_offset={}",
        has_report_id, report_id_offset
    );

    for (cap_idx, cap) in value_caps.iter().enumerate() {
        cap_start_bits.push(report_bit_positions[cap.ReportID as usize]);
        if cap.ReportCount == 0 {
            continue;
        }

        let total_bits = if cap.IsRange {
            unsafe {
                (cap.Anonymous.Range.UsageMax - cap.Anonymous.Range.UsageMin + 1) as u16 * cap.BitSize
            }
        } else {
            cap.ReportCount * cap.BitSize
        };

        if cap.UsagePage == USAGE_GENERIC_DESKTOP {
            unsafe {
                if cap.IsRange {
                    let range = &cap.Anonymous.Range;
                    let mut u = range.UsageMin;
                    let max = range.UsageMax;
                    let mut cap_bit = report_bit_positions[cap.ReportID as usize];
                    while u <= max {
                        if let Some(&(_, name)) = HID_USAGE_AXES.iter().find(|&&(uu, _)| uu == u) {
                            if name == "lt" { has_z = true; }
                            if name == "rt" { has_rz = true; }
                            axes.push(DiscoveredAxis {
                                name,
                                usage_page: USAGE_GENERIC_DESKTOP,
                                usage: u,
                                link_collection: cap.LinkCollection,
                                report_id: cap.ReportID,
                                logical_min: cap.LogicalMin,
                                logical_max: cap.LogicalMax,
                                bit_size: cap.BitSize,
                                byte_offset: ((cap_bit / 8) + u16::from(report_id_offset)) as u8,
                                hat_direction: None,
                            });
                        }
                        cap_bit += cap.BitSize;
                        u += 1;
                    }
                } else {
                    let not_range = &cap.Anonymous.NotRange;
                    let usage_val = not_range.Usage;
                    if let Some(&(_, name)) = HID_USAGE_AXES.iter().find(|&&(u, _)| u == usage_val) {
                        if name == "lt" { has_z = true; }
                        if name == "rt" { has_rz = true; }
                        axes.push(DiscoveredAxis {
                            name,
                            usage_page: USAGE_GENERIC_DESKTOP,
                            usage: usage_val,
                            link_collection: cap.LinkCollection,
                            report_id: cap.ReportID,
                            logical_min: cap.LogicalMin,
                            logical_max: cap.LogicalMax,
                            bit_size: cap.BitSize,
                            byte_offset: ((report_bit_positions[cap.ReportID as usize] / 8) + u16::from(report_id_offset)) as u8,
                            hat_direction: None,
                        });
                    } else if usage_val == HAT_SWITCH_USAGE {
                        has_hat = true;
                        for &(dir, dir_name) in HAT_DIRECTIONS {
                            axes.push(DiscoveredAxis {
                                name: dir_name,
                                usage_page: USAGE_GENERIC_DESKTOP,
                                usage: HAT_SWITCH_USAGE,
                                link_collection: cap.LinkCollection,
                                report_id: cap.ReportID,
                                logical_min: cap.LogicalMin,
                                logical_max: cap.LogicalMax,
                                bit_size: cap.BitSize,
                                byte_offset: ((report_bit_positions[cap.ReportID as usize] / 8) + u16::from(report_id_offset)) as u8,
                                hat_direction: Some(dir),
                            });
                        }
                    }
                }
            }
        }

        report_bit_positions[cap.ReportID as usize] += total_bits;
        tracing::trace!(
            "discover_profile: cap[{}] rid=0x{:02X} page=0x{:04X} +{}bits → report_bit_positions[0x{:02X}]={}",
            cap_idx, cap.ReportID, cap.UsagePage, total_bits,
            cap.ReportID, report_bit_positions[cap.ReportID as usize]
        );
    }

    for ax in &axes {
        tracing::info!(
            "discover_profile: axis '{}' usage=0x{:04X} reportID=0x{:02X} coll={} logical=[{},{}] bits={}",
            ax.name, ax.usage, ax.report_id, ax.link_collection, ax.logical_min, ax.logical_max, ax.bit_size
        );
    }

    // â”€â”€ Build discovery dump â”€â”€
    let mut dump = String::new();
    dump.push_str(&format!("=== HID Discovery Dump ===\n"));
    dump.push_str(&format!("Device: {}\n", product_name));
    dump.push_str(&format!("InputReportByteLength: {}\n", caps.InputReportByteLength));
    dump.push_str(&format!("NumberInputValueCaps: {}\n", caps.NumberInputValueCaps));
    dump.push_str(&format!("NumberInputButtonCaps: {}\n", caps.NumberInputButtonCaps));
    dump.push_str(&format!("\n--- Value Caps ---\n"));

    unsafe {
        for (i, cap) in value_caps.iter().enumerate() {
            let u = if cap.IsRange {
                cap.Anonymous.Range.UsageMin
            } else {
                cap.Anonymous.NotRange.Usage
            };
            dump.push_str(&format!(
                "cap[{}] page=0x{:04X} usage=0x{:04X} rid=0x{:02X} coll={} bits={} logical=[{},{}] isRange={} reportCount={}\n",
                i, cap.UsagePage, u, cap.ReportID, cap.LinkCollection,
                cap.BitSize, cap.LogicalMin, cap.LogicalMax, cap.IsRange, cap.ReportCount
            ));
        }
    }

    // ── Dump per-report bit positions ──
    dump.push_str(&format!("\n--- Per-Cap Starting Bit Positions ---\n"));
    unsafe {
        for (i, cap) in value_caps.iter().enumerate() {
            if i >= cap_start_bits.len() { break; }
            let start_bit = cap_start_bits[i];
            let usage_val = if cap.IsRange {
                cap.Anonymous.Range.UsageMin
            } else {
                cap.Anonymous.NotRange.Usage
            };
            let byte_off = if cap.UsagePage == USAGE_GENERIC_DESKTOP {
                ((start_bit / 8) + u16::from(report_id_offset)) as u8
            } else {
                0
            };
            dump.push_str(&format!(
                "cap[{}] page=0x{:04X} usage=0x{:04X} rid=0x{:02X} startBit={} startByte={} bits={}\n",
                i, cap.UsagePage, usage_val, cap.ReportID,
                start_bit, byte_off, cap.BitSize
            ));
        }
    }
    dump.push_str(&format!("\n--- Report Bit Positions ---\n"));
    for rid in 0..256u16 {
        if report_bit_positions[rid as usize] > 0 {
            dump.push_str(&format!(
                "  report 0x{:02X}: {} bits = {} bytes\n",
                rid, report_bit_positions[rid as usize], report_bit_positions[rid as usize] / 8
            ));
        }
    }

    // Count buttons: primary from button caps (HidP_GetButtonCaps),
    // fallback from value caps with Button usage page
    let mut button_count: u16 = 0;

    dump.push_str(&format!("\n--- Button Caps ---\n"));
    if caps.NumberInputButtonCaps > 0 {
        let mut btn_caps_len = caps.NumberInputButtonCaps;
        let mut btn_caps = vec![HIDP_BUTTON_CAPS::default(); btn_caps_len as usize];
        let status = unsafe {
            HidP_GetButtonCaps(
                HIDP_REPORT_TYPE(0),
                btn_caps.as_mut_ptr(),
                &mut btn_caps_len,
                preparsed,
            )
        };
        if status == HIDP_STATUS_SUCCESS {
            btn_caps.truncate(btn_caps_len as usize);
            for (i, cap) in btn_caps.iter().enumerate() {
                dump.push_str(&format!(
                    "btn[{}] page=0x{:04X} rid=0x{:02X} IsRange={} ReportCount={} LinkCollection={}\n",
                    i, cap.UsagePage, cap.ReportID, cap.IsRange, cap.ReportCount, cap.LinkCollection
                ));
                if cap.UsagePage != USAGE_BUTTON {
                    continue;
                }
                tracing::info!(
                    "discover_profile: button cap UsagePage=0x{:04X} IsRange={} ReportCount={}",
                    cap.UsagePage, cap.IsRange, cap.ReportCount
                );
                let num_bits: u16 = unsafe {
                    if cap.IsRange {
                        let range_count = (cap.Anonymous.Range.UsageMax - cap.Anonymous.Range.UsageMin) + 1;
                        dump.push_str(&format!(
                            "  â†’ range: [{},{}] count={}\n",
                            cap.Anonymous.Range.UsageMin, cap.Anonymous.Range.UsageMax, range_count
                        ));
                        button_count += range_count;
                        range_count
                    } else {
                        button_count += cap.ReportCount;
                        cap.ReportCount
                    }
                };
                // Track approximate byte offsets (assumes buttons follow axes sequentially)
                let btn_rid = cap.ReportID as usize;
                let btn_cur = report_bit_positions[btn_rid];
                let btn_byte = ((btn_cur / 8) + u16::from(report_id_offset)) as u8;
                let btn_byte_end = (((btn_cur + num_bits - 1) / 8) + u16::from(report_id_offset)) as u8;
                dump.push_str(&format!(
                    "  -> btn_cur={} report_id_offset={} -> btn_byte={} btn_byte_end={}\n",
                    btn_cur, report_id_offset, btn_byte, btn_byte_end
                ));
                for b in btn_byte..=btn_byte_end {
                    if !button_byte_offsets.contains(&b) {
                        button_byte_offsets.push(b);
                    }
                }
                report_bit_positions[btn_rid] += num_bits;
            }
        }
    }

    if button_count == 0 {
        dump.push_str(&format!("  (no button caps â€” checking value caps)\n"));
        for cap in &value_caps {
            if cap.UsagePage == USAGE_BUTTON {
                button_count += cap.ReportCount;
            }
        }
    }

    dump.push_str(&format!("\n--- Discovered Axes ---\n"));
    for ax in &axes {
        let hat_info = match ax.hat_direction {
            Some(d) => format!(" hat_dir={}", d),
            None => String::new(),
        };
        dump.push_str(&format!(
            "'{}' usage=0x{:04X} rid=0x{:02X} coll={} logical=[{},{}] bits={} byte_offset={}{}\n",
            ax.name, ax.usage, ax.report_id, ax.link_collection,
            ax.logical_min, ax.logical_max, ax.bit_size, ax.byte_offset, hat_info
        ));
        tracing::info!(
            "discover_profile: axis '{}' usage=0x{:04X} reportID=0x{:02X} coll={} logical=[{},{}] bits={} byte_offset={}{}",
            ax.name, ax.usage, ax.report_id, ax.link_collection,
            ax.logical_min, ax.logical_max, ax.bit_size, ax.byte_offset, hat_info
        );
    }

    tracing::info!(
        "discover_profile: button_count={} (NumberInputButtonCaps={})",
        button_count, caps.NumberInputButtonCaps
    );

    dump.push_str(&format!("\nTotal buttons: {}\n", button_count));
    dump.push_str(&format!("Total axes: {}\n", axes.len()));
    dump.push_str(&format!(
        "Button byte offsets: {:?}\n",
        button_byte_offsets
    ));

    // Build vendor overrides from external controller-profiles
    let profile_key = format!("{:04X}:{:04X}", vendor_id, product_id);
    dump.push_str(&format!("Profile key: {}\n", profile_key));
    dump.push_str(&format!(
        "Has vendor profile: {}\n",
        vendor_profiles.contains_key(&profile_key)
    ));

    if axes.is_empty() {
        unsafe { HidD_FreePreparsedData(preparsed); let _ = CloseHandle(handle); }
        return Err("No gamepad axes found".into());
    }

    let ui_base: Vec<&str> = if has_z && has_rz {
        vec!["left_x", "left_y", "right_x", "right_y", "z_axis"]
    } else if has_z || has_rz {
        vec!["left_x", "left_y", "right_x", "right_y", "lt", "rt"]
    } else {
        vec!["left_x", "left_y", "right_x", "right_y"]
    };

    let mut ui_axes: Vec<String> = ui_base.into_iter().map(String::from).collect();
    if has_hat {
        for (_, name) in HAT_DIRECTIONS {
            ui_axes.push(name.to_string());
        }
    }

    // Build vendor overrides from external controller-profiles
    let vendor_overrides: Vec<VendorOverride> = vendor_profiles
        .get(&profile_key)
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
            for (_name, dpad) in &vp.dpads {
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

    if !vendor_overrides.is_empty() {
        tracing::info!(
            "discover_profile: loaded {} vendor axis overrides for {:04X}:{:04X}",
            vendor_overrides.len(), vendor_id, product_id
        );
    }

    dump.push_str(&format!("\n--- Discovery Context ---\n"));
    dump.push_str(&format!("InputReportByteLength: {}\n", caps.InputReportByteLength));
    dump.push_str(&format!("OutputReportByteLength: {}\n", caps.OutputReportByteLength));
    dump.push_str(&format!("has_report_id: {}\n", has_report_id));
    dump.push_str(&format!("report_id_offset: {}\n", report_id_offset));
    dump.push_str(&format!("has_z (lt): {}\n", has_z));
    dump.push_str(&format!("has_rz (rt): {}\n", has_rz));
    dump.push_str(&format!("has_hat (dpad): {}\n", has_hat));
    dump.push_str(&format!("ui_axes: [{}]\n", ui_axes.join(", ")));
    dump.push_str(&format!("vendor_overrides ({}):\n", vendor_overrides.len()));
    for ov in &vendor_overrides {
        dump.push_str(&format!(
            "  '{}' offset={} logical=[{},{}] inverted={} bit_index={:?}\n",
            ov.name, ov.offset, ov.logical_min, ov.logical_max, ov.inverted, ov.bit_index
        ));
    }

    let preferred_report_id = vendor_profiles
        .get(&profile_key)
        .map(|vp| vp.report_id)
        .filter(|&id| id != 0)
        .or_else(|| {
            axes.iter()
                .find(|a| matches!(a.name, "left_x" | "left_y" | "right_x" | "right_y"))
                .map(|a| a.report_id)
        });

    Ok(RuntimeProfile {
        name: product_name.to_string(),
        vendor_id,
        product_id,
        runtime: RuntimeHandle {
            preparsed_data: preparsed,
            report_size,
            output_report_size: caps.OutputReportByteLength,
            axes,
            device_handle: Some(handle),
            vendor_overrides,
            preferred_report_id,
        },
        ui_axes,
        button_count,
        button_byte_offsets,
        discovery_dump: dump,
    })
}

/// Whether an axis belongs to the report currently being polled (B-020).
#[inline]
fn should_poll_axis(multi_report_ids: bool, axis_report_id: u8, buffer_report_id: u8) -> bool {
    !multi_report_ids || axis_report_id == buffer_report_id
}

#[cfg(test)]
mod tests {
    use super::{normalize_hid_value, should_poll_axis};

    #[test]
    fn poll_all_axes_when_single_report_id() {
        assert!(should_poll_axis(false, 0, 0));
        assert!(should_poll_axis(false, 1, 17));
        assert!(should_poll_axis(false, 17, 1));
    }

    #[test]
    fn poll_only_matching_report_id_when_multi() {
        assert!(should_poll_axis(true, 17, 17));
        assert!(!should_poll_axis(true, 1, 17));
        assert!(!should_poll_axis(true, 17, 1));
        assert!(should_poll_axis(true, 0, 0));
    }

    #[test]
    fn unsigned_axis_maps_full_bipolar_range() {
        // raw 0 → -1, mid → ~0, max → +1 (full [-1, 1] range preserved)
        let low = normalize_hid_value(0, 0, 255, 8);
        assert!((low - (-1.0)).abs() < 1e-9);
        let mid = normalize_hid_value(127, 0, 255, 8);
        assert!(mid.abs() < 0.02);
        let high = normalize_hid_value(255, 0, 255, 8);
        assert!((high - 1.0).abs() < 1e-9);
    }
}

