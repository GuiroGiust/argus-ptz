#![cfg(target_os = "windows")]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use hidapi::{HidApi, HidDevice};
use tauri::{AppHandle, Emitter, Manager};

use crate::events;
use crate::models::{
    ActiveProfileChanged, AxisDetail, ByteDelta, ControllerInfo, ControllerProfile, JoystickValues,
    RawReportPayload, VendorProfile,
};
use crate::services::hid_report_parser;
use crate::services::input_service::{apply_vendor_reload, newly_pressed, tilt_from_source, AxisUpdate};
use crate::services::latency_window::LatencyWindow;

/// Path to the last-used-profiles mapping file
fn last_used_profiles_path(app: &AppHandle) -> Result<PathBuf, String> {
    let mut dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to resolve app data dir: {e}"))?;
    dir.push("last_used_profiles.json");
    Ok(dir)
}

/// Load the last-used-profiles mapping from disk
fn load_last_used_profiles(app: &AppHandle) -> HashMap<String, String> {
    let path = match last_used_profiles_path(app) {
        Ok(p) => p,
        Err(_) => return HashMap::new(),
    };
    load_last_used_profiles_from_path(&path)
}

fn quarantine_corrupt(path: &std::path::Path, reason: &str) {
    match crate::models::persist::quarantine_corrupt_file(path, "last_used_profiles.json") {
        Ok(backup) => tracing::warn!(
            path = %backup.display(),
            "Quarantined unreadable last_used_profiles.json ({reason})"
        ),
        Err(e) => tracing::warn!(
            path = %path.display(),
            "Failed to quarantine corrupt last_used_profiles.json: {e} ({reason})"
        ),
    }
}

/// Load the mapping at the given path. A missing file yields an empty map; an
/// unreadable or corrupt file is renamed aside first, matching
/// controller_commands::load_last_used_profiles_from_path, so the next save
/// does not silently overwrite the other controllers' entries.
fn load_last_used_profiles_from_path(path: &std::path::Path) -> HashMap<String, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return HashMap::new(),
        Err(e) => {
            quarantine_corrupt(path, &format!("read error: {e}"));
            return HashMap::new();
        }
    };
    let json = match String::from_utf8(bytes) {
        Ok(json) => json,
        Err(e) => {
            quarantine_corrupt(path, &format!("invalid UTF-8: {e}"));
            return HashMap::new();
        }
    };
    match serde_json::from_str(&json) {
        Ok(mapping) => mapping,
        Err(e) => {
            quarantine_corrupt(path, &format!("parse error: {e}"));
            HashMap::new()
        }
    }
}

/// Get the last used profile name for a controller (key = `VID:PID`).
pub fn get_last_used_profile(app_handle: &AppHandle, vid_pid_key: &str) -> Option<String> {
    let mapping = load_last_used_profiles(app_handle);
    let key = vid_pid_key.to_ascii_uppercase();
    mapping
        .get(&key)
        .cloned()
        // Legacy entries may have been saved under full controller_id or display name.
        .or_else(|| mapping.get(vid_pid_key).cloned())
}

fn load_app_vendor_profiles(app_handle: &AppHandle) -> HashMap<String, VendorProfile> {
    let Some(dir) = app_handle
        .path()
        .app_data_dir()
        .ok()
        .map(|d| d.join("controller-profiles"))
    else {
        tracing::warn!("load_app_vendor_profiles: no app data dir");
        return HashMap::new();
    };
    hid_report_parser::load_vendor_profiles(&dir)
}

const POLL_INTERVAL: Duration = Duration::from_millis(50);
/// Short pause between HidApi::new retries on failure.
const RETRY_INTERVAL: Duration = Duration::from_millis(200);
/// When no gamepad is present, avoid hammering SetupAPI via refresh_devices().
const EMPTY_REDISCOVERY_INTERVAL: Duration = Duration::from_secs(2);

/// Log rolling input p50/p95 every N axis emits (~5 s of continuous stick at 50 ms polls).
const INPUT_LAT_LOG_EVERY: u64 = 100;

/// HID report in hand → CONTROLLER_AXIS_CHANGED emit returned. In-thread bookkeeping, no locks.
fn record_input(window: &mut LatencyWindow, report_in_hand: Instant) {
    window.record(report_in_hand.elapsed());
    if window.total() % INPUT_LAT_LOG_EVERY != 0 {
        return;
    }
    if let Some(s) = window.summary() {
        tracing::info!(
            target: "argus_ptz_lat",
            stage = "input",
            n = s.n,
            p50_ms = s.p50_ms,
            p95_ms = s.p95_ms,
            max_ms = s.max_ms,
            total = window.total(),
            "controller input->ipc latency"
        );
    }
}

/// Case-insensitive axis lookup so profile keys like `LEFT_X` match HID `left_x`.
fn get_axis_by_name(axes: &HashMap<String, f64>, name: &str) -> f64 {
    if name.is_empty() {
        return 0.0;
    }
    if let Some(v) = axes.get(name) {
        return *v;
    }
    let want = name.trim().replace(' ', "_").to_ascii_uppercase();
    axes.iter()
        .find(|(k, _)| k.replace(' ', "_").to_ascii_uppercase() == want)
        .map(|(_, v)| *v)
        .unwrap_or(0.0)
}

fn profiles_dir(app_handle: &AppHandle) -> Option<PathBuf> {
    let mut dir = app_handle.path().app_data_dir().ok()?;
    dir.push("profiles");
    Some(dir)
}

fn sanitize_name(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect::<String>()
}

/// Try to load a controller profile from disk by display name.
fn load_profile_by_name(app_handle: &AppHandle, display_name: &str) -> Option<ControllerProfile> {
    let dir = profiles_dir(app_handle)?;
    let path = dir.join(format!("{}.json", sanitize_name(display_name)));
    let json = std::fs::read_to_string(&path).ok()?;
    serde_json::from_str(&json).ok()
}

struct HidPollEntry {
    device: HidDevice,
    profile: hid_report_parser::RuntimeProfile,
    id: String,
    name: String,
    vendor_id: u16,
    product_id: u16,
}

fn build_info_list(poll_list: &[HidPollEntry], vendor_profiles: &HashMap<String, VendorProfile>) -> Vec<ControllerInfo> {
    poll_list
        .iter()
        .map(|e| {
            let profile_key = format!("{:04X}:{:04X}", e.vendor_id, e.product_id);
            let display_name = vendor_profiles
                .get(&profile_key)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| e.name.clone());
            ControllerInfo {
                display_name,
                id: e.id.clone(),
                controller_type: "Gamepad".to_string(),
                available_axes: e.profile.ui_axes.clone(),
                button_count: e.profile.button_count,
                has_vendor_profile: vendor_profiles.contains_key(&profile_key),
                axes: e.profile.runtime.axes.iter().map(|a| AxisDetail {
                    name: a.name.to_string(),
                    usage_page: a.usage_page,
                    usage: a.usage,
                    link_collection: a.link_collection,
                    report_id: a.report_id,
                    logical_min: a.logical_min,
                    logical_max: a.logical_max,
                    bit_size: a.bit_size,
                    byte_offset: a.byte_offset as usize,
                    hat_direction: a.hat_direction,
                }).collect(),
                button_byte_offsets: e.profile.button_byte_offsets.iter().map(|&b| b as usize).collect(),
            }
        })
        .collect()
}

pub struct HidPoller {
    running: Arc<AtomicBool>,
    handle: Mutex<Option<thread::JoinHandle<()>>>,
}

impl Default for HidPoller {
    fn default() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            handle: Mutex::new(None),
        }
    }
}

impl HidPoller {
    pub fn start(
        &self,
        app_handle: AppHandle,
        active_profiles: Arc<RwLock<HashMap<String, ControllerProfile>>>,
        joystick_values: Arc<RwLock<JoystickValues>>,
        controllers: Arc<Mutex<Vec<ControllerInfo>>>,
        vendor_profiles_dirty: Arc<AtomicBool>,
        button_action_service: std::sync::Arc<crate::services::button_action_service::ButtonActionService>,
    ) {
        let running = self.running.clone();
        running.store(true, Ordering::SeqCst);

        let handle = thread::spawn(move || {
            let thread_id = std::thread::current().id();
            tracing::info!("HidPoller: thread started, id={:?}", thread_id);

            // Load vendor controller profiles (byte-offset fallbacks for PS4 etc.)
            let mut vendor_profiles = load_app_vendor_profiles(&app_handle);
            tracing::info!("HidPoller: loaded {} vendor profile(s)", vendor_profiles.len());

            // Create HidApi once — HidApi::new() can be slow on Windows
            // (2-5s) when enumerating Bluetooth HID devices.
            let mut api = loop {
                let t0 = std::time::Instant::now();
                match HidApi::new() {
                    Ok(a) => {
                        tracing::info!(
                            "HidPoller: HidApi::new() ok in {}ms",
                            t0.elapsed().as_millis()
                        );
                        break a;
                    }
                    Err(e) => {
                        tracing::error!(
                            "HidPoller: HidApi::new() FAILED after {}ms: {e:?}",
                            t0.elapsed().as_millis()
                        );
                        thread::sleep(RETRY_INTERVAL);
                        if !running.load(Ordering::SeqCst) {
                            tracing::info!("HidPoller stopped during init");
                            return;
                        }
                    }
                }
            };
            let mut first_discovery = true;

            'outer: loop {
                if !running.load(Ordering::SeqCst) {
                    break;
                }

                // Reload vendor profiles from disk if save_vendor_profile wrote one
                if vendor_profiles_dirty.swap(false, Ordering::SeqCst) {
                    vendor_profiles = load_app_vendor_profiles(&app_handle);
                    tracing::info!("HidPoller: reloaded {} vendor profile(s)", vendor_profiles.len());
                }

                // On re-discovery cycles, refresh the device list instead of
                // recreating HidApi (avoids the expensive SetupAPI enumeration
                // on Windows when Bluetooth HID devices are present).
                if !first_discovery {
                    let t0 = std::time::Instant::now();
                    if let Err(e) = api.refresh_devices() {
                        tracing::error!("HidPoller: refresh_devices FAILED: {e:?}");
                        thread::sleep(RETRY_INTERVAL);
                        continue 'outer;
                    }
                    tracing::debug!(
                        "HidPoller: refresh_devices in {}ms",
                        t0.elapsed().as_millis()
                    );
                }
                first_discovery = false;

                let mut poll_list: Vec<HidPollEntry> = Vec::new();

                if tracing::enabled!(tracing::Level::DEBUG) {
                    tracing::debug!("HidPoller: HID devices available:");
                    for info in api.device_list() {
                        tracing::debug!(
                            "  {:04X}:{:04X} usage={:04X}:{:04X} path={} mfg={} prod={}",
                            info.vendor_id(),
                            info.product_id(),
                            info.usage_page(),
                            info.usage(),
                            info.path().to_string_lossy(),
                            info.manufacturer_string().unwrap_or("?"),
                            info.product_string().unwrap_or("?")
                        );
                    }
                }

                for info in api.device_list() {
                    let vid = info.vendor_id();
                    let pid = info.product_id();

                    // All controllers go through runtime HID report descriptor discovery
                    if info.usage_page() != 1 || info.usage() != 5 {
                        continue;
                    }

                    // Skip if VID:PID already in poll_list (avoid duplicates from composite devices)
                    let dev_key = format!("{:04X}:{:04X}", vid, pid);
                    if poll_list.iter().any(|e| e.id.starts_with(&dev_key)) {
                        continue;
                    }

                    let product_name = info
                        .product_string()
                        .unwrap_or("Unknown Controller")
                        .to_string();

                    match hid_report_parser::discover_profile(
                        &info.path().to_string_lossy(),
                        &product_name,
                        vid, pid,
                        &vendor_profiles,
                    ) {
                        Ok(mut rp) => {
                            let entry_id = format!("{:04X}:{:04X}_{}", vid, pid, poll_list.len());
                            match api.open_path(info.path()) {
                                Ok(device) => {
                                    let axis_names: Vec<String> = rp.runtime.axes.iter()
                                        .map(|a| a.name.to_string())
                                        .collect();
                                    // Initialize controller: send output report to enable
                                    // standard gamepad input reports (required for PS4 DS4).
                                    if rp.runtime.output_report_size > 0 {
                                        let mut init_buf = vec![0u8; rp.runtime.output_report_size as usize];
                                        init_buf[0] = 0x05; // output report ID (standard DS4)
                                        init_buf[1] = 0xFF; // enable all features
                                        if rp.runtime.send_output_report(&init_buf) {
                                            tracing::info!("HidPoller: sent init output report for '{}'", entry_id);
                                        } else {
                                            tracing::debug!("HidPoller: init output report not supported for '{}'", entry_id);
                                        }
                                    }

                                    // Write discovery dump to app data dir
                                    if let Ok(dump_dir) = app_handle.path().app_data_dir() {
                                        let _ = std::fs::create_dir_all(&dump_dir);
                                        let dump_path = dump_dir.join(format!("hid_discovery_{:04X}_{:04X}.txt", vid, pid));
                                        if let Err(e) = std::fs::write(&dump_path, &rp.discovery_dump) {
                                            tracing::warn!("HidPoller: failed to write discovery dump: {e}");
                                        }
                                    }

                                    // Close the CreateFileW handle from discover_profile().
                                    // The poll loop uses the hidapi handle from open_path(),
                                    // so keeping two handles to the same device causes
                                    // Windows HID driver contention on HidD_* calls.
                                    rp.runtime.close_device();

                                    tracing::info!(
                                        "HidPoller: discovered '{}' (id={}) — {:04X}:{:04X} axes=[{}] buttons={}",
                                        product_name, entry_id, vid, pid,
                                        axis_names.join(", "),
                                        rp.button_count,
                                    );
                                    poll_list.push(HidPollEntry {
                                        device,
                                        profile: rp,
                                        id: entry_id,
                                        name: product_name,
                                        vendor_id: vid,
                                        product_id: pid,
                                    });
                                }
                                Err(e) => {
                                    tracing::warn!(
                                        "HidPoller: failed to open discovered device ({:04X}:{:04X}): {e:?}",
                                        vid, pid
                                    );
                                }
                            }
                        }
                        Err(e) => {
                            tracing::debug!(
                                "HidPoller: discovery failed for {:04X}:{:04X}: {}",
                                vid, pid, e
                            );
                        }
                    }
                }

                if poll_list.is_empty() {
                    // Quiet: empty HID is normal (keyboard/hotkeys only). Avoid spam every 2s.
                    tracing::trace!(
                        "HidPoller: no controllers found — retrying in {}ms",
                        EMPTY_REDISCOVERY_INTERVAL.as_millis()
                    );
                    thread::sleep(EMPTY_REDISCOVERY_INTERVAL);
                    continue 'outer;
                }

                let info_list = build_info_list(&poll_list, &vendor_profiles);

                *controllers.lock().unwrap() = info_list.clone();
                let _ = app_handle.emit(events::CONTROLLER_LIST_CHANGED, info_list);

                let mut poll_count: u64 = 0;
                let mut previous_bytes: HashMap<String, Vec<u8>> = HashMap::new();
                let mut previous_buttons: HashMap<String, std::collections::HashSet<String>> = HashMap::new();
                // Offsets that change almost every poll (clocks/counters) — suppress for raw UI spam.
                let mut noise_hits: HashMap<String, HashMap<usize, u32>> = HashMap::new();
                let mut noise_mask: HashMap<String, std::collections::HashSet<usize>> = HashMap::new();
                const NOISE_HIT_THRESHOLD: u32 = 25; // ~1.25s of continuous change at 50ms
                const NOISE_ONLY_EMIT_EVERY: u64 = 8; // still refresh UI occasionally for clocks
                let mut input_lat = LatencyWindow::new(200);

                'poll: while running.load(Ordering::SeqCst) {
                    poll_count += 1;
                    // Byte Map saved while controllers stay connected: rebuild matching
                    // entries in place (no rediscovery). Clean path = one atomic swap.
                    if let Some(rebuilt) = apply_vendor_reload(
                        &vendor_profiles_dirty,
                        &mut vendor_profiles,
                        || load_app_vendor_profiles(&app_handle),
                        poll_list.as_mut_slice(),
                        |e| format!("{:04X}:{:04X}", e.vendor_id, e.product_id),
                        |e, vp| {
                            e.profile.runtime.reload_vendor(vp);
                            tracing::info!("HidPoller: hot-reloaded vendor profile for '{}'", e.id);
                        },
                    ) {
                        tracing::info!(
                            "HidPoller: reloaded {} vendor profile(s), rebuilt {} connected controller(s)",
                            vendor_profiles.len(),
                            rebuilt
                        );
                        if rebuilt > 0 {
                            let info_list = build_info_list(&poll_list, &vendor_profiles);
                            *controllers.lock().unwrap() = info_list.clone();
                            let _ = app_handle.emit(events::CONTROLLER_LIST_CHANGED, info_list);
                        }
                    }
                    let mut i = 0;

                    while i < poll_list.len() {
                        // set once the HID queue is drained: the report is in hand from there on.
                        let report_in_hand;
                        let (raw_axes, removed, buf_bytes) = {
                            let entry = &mut poll_list[i];
                            let report_len = entry.profile.runtime.report_size as usize;
                            let preferred_rid = entry.profile.runtime.preferred_report_id;

                            // Drain the HID interrupt queue. High-rate secondary reports
                            // (touchpad / clocks) otherwise starve gamepad reports and
                            // make sticks feel laggy on multi-RID devices.
                            let mut by_rid: HashMap<u8, Vec<u8>> = HashMap::new();
                            let mut last_buf: Option<Vec<u8>> = None;
                            let mut should_remove = false;

                            let mut first = vec![0u8; report_len];
                            match entry.device.read_timeout(&mut first, 1) {
                                Ok(n) if n > 0 => {
                                    let rid = first.first().copied().unwrap_or(0);
                                    let owned = first[..report_len.min(n.max(1))].to_vec();
                                    // Keep full report_len buffer for delta compares
                                    let mut full = vec![0u8; report_len];
                                    let copy_n = owned.len().min(report_len);
                                    full[..copy_n].copy_from_slice(&owned[..copy_n]);
                                    by_rid.insert(rid, full.clone());
                                    last_buf = Some(full);
                                }
                                Ok(_) => {}
                                Err(e) => {
                                    tracing::warn!(
                                        "HidPoller: read error on '{}' — removing: {e:?}",
                                        entry.id
                                    );
                                    should_remove = true;
                                }
                            }

                            if !should_remove {
                                // Non-blocking drain of any queued reports
                                for _ in 0..32 {
                                    let mut b = vec![0u8; report_len];
                                    match entry.device.read_timeout(&mut b, 0) {
                                        Ok(n) if n > 0 => {
                                            let rid = b.first().copied().unwrap_or(0);
                                            let mut full = vec![0u8; report_len];
                                            let copy_n = n.min(report_len);
                                            full[..copy_n].copy_from_slice(&b[..copy_n]);
                                            by_rid.insert(rid, full.clone());
                                            last_buf = Some(full);
                                        }
                                        _ => break,
                                    }
                                }
                            }
                            report_in_hand = Instant::now();

                            if should_remove {
                                (HashMap::new(), true, vec![0u8; report_len])
                            } else if let Some(buf) = preferred_rid
                                .and_then(|rid| by_rid.remove(&rid))
                                .or(last_buf)
                            {
                                if poll_count <= 15 || poll_count % 50 == 0 {
                                    tracing::debug!(
                                        "HidPoller: poll#{} rid=0x{:02X} (preferred={:?}) bytes={} vendor_mapped={} queued_rids={}",
                                        poll_count,
                                        buf.first().copied().unwrap_or(0),
                                        preferred_rid,
                                        buf.len(),
                                        entry.profile.runtime.has_vendor_mappings(),
                                        by_rid.len() + 1
                                    );
                                }
                                let axes_map = entry.profile.runtime.extract_for_control(&buf);
                                (axes_map, false, buf)
                            } else {
                                (HashMap::new(), false, vec![0u8; report_len])
                            }
                        };

                        let controller_id = poll_list[i].id.clone();

                        if removed {
                            previous_bytes.remove(&controller_id);
                            // Clear active profile on disconnect
                            if let Ok(mut profiles) = active_profiles.write() {
                                profiles.remove(&controller_id);
                                tracing::info!("HidPoller: cleared active profile for disconnected controller '{}'", controller_id);
                            }
                            let _ = app_handle.emit(
                                events::ACTIVE_PROFILE_CHANGED,
                                ActiveProfileChanged {
                                    controller_id: controller_id.clone(),
                                    profile_name: None,
                                },
                            );
                            poll_list.remove(i);
                            if poll_list.is_empty() {
                                break 'poll;
                            }
                            continue;
                        }

                        // Byte deltas + noise masking (clocks/counters change every report).
                        let all_deltas: Vec<ByteDelta> = if let Some(prev) = previous_bytes.get(&controller_id)
                        {
                            let max_len = prev.len().max(buf_bytes.len());
                            (0..max_len)
                                .filter(|&j| {
                                    j >= buf_bytes.len()
                                        || j >= prev.len()
                                        || buf_bytes[j] != prev[j]
                                })
                                .map(|j| ByteDelta {
                                    offset: j,
                                    is_active: true,
                                })
                                .collect()
                        } else {
                            (0..buf_bytes.len())
                                .map(|j| ByteDelta {
                                    offset: j,
                                    is_active: true,
                                })
                                .collect()
                        };

                        let hits = noise_hits.entry(controller_id.clone()).or_default();
                        let mask = noise_mask.entry(controller_id.clone()).or_default();
                        let changed: std::collections::HashSet<usize> =
                            all_deltas.iter().map(|d| d.offset).collect();
                        for off in 0..buf_bytes.len() {
                            if changed.contains(&off) {
                                let c = hits.entry(off).or_insert(0);
                                *c = c.saturating_add(1);
                                if *c >= NOISE_HIT_THRESHOLD {
                                    mask.insert(off);
                                }
                            } else {
                                hits.insert(off, 0);
                            }
                        }

                        let signal_deltas: Vec<ByteDelta> = all_deltas
                            .iter()
                            .filter(|d| !mask.contains(&d.offset))
                            .cloned()
                            .collect();
                        let only_noise =
                            signal_deltas.is_empty() && !all_deltas.is_empty() && !mask.is_empty();

                        let report_id = buf_bytes.first().copied().unwrap_or(0);
                        // Emit when meaningful signal changed, or occasionally for full truth
                        // (so noisy clocks still update slowly without flooding the WebView).
                        let should_emit_raw = !signal_deltas.is_empty()
                            || poll_count <= 3
                            || (only_noise && poll_count % NOISE_ONLY_EMIT_EVERY == 0);

                        if should_emit_raw && (!buf_bytes.is_empty()) {
                            let emit_deltas = if only_noise {
                                Vec::new() // no green "delta" spam for pure noise
                            } else {
                                signal_deltas
                            };
                            let _ = app_handle.emit(
                                events::CONTROLLER_RAW_REPORT,
                                RawReportPayload {
                                    controller_id: controller_id.clone(),
                                    report_id,
                                    bytes: buf_bytes.clone(),
                                    deltas: emit_deltas,
                                },
                            );
                        }

                        if poll_count == 40 && !mask.is_empty() {
                            tracing::info!(
                                "HidPoller: noise-masked {} byte offset(s) on '{}' (likely clocks/counters)",
                                mask.len(),
                                controller_id
                            );
                        }

                        // Extract pressed digital controls, emit set changes, dispatch combos (≤2).
                        {
                            use crate::services::button_action_service::normalize_control_name;

                            let entry = &poll_list[i];
                            let mut current_buttons: std::collections::HashSet<String> =
                                std::collections::HashSet::new();

                            if entry.profile.runtime.has_vendor_mappings() {
                                // Vendor SSOT: named buttons + dpad (already UPPERCASE).
                                for name in entry
                                    .profile
                                    .runtime
                                    .extract_pressed_control_buttons(&buf_bytes)
                                {
                                    current_buttons.insert(name);
                                }
                            } else {
                                // Fallback: raw bit labels + dpad direction names.
                                for &byte_offset in &entry.profile.button_byte_offsets {
                                    if byte_offset as usize >= buf_bytes.len() {
                                        continue;
                                    }
                                    let byte = buf_bytes[byte_offset as usize];
                                    for bit in 0..8 {
                                        if byte & (1 << bit) != 0 {
                                            current_buttons.insert(normalize_control_name(
                                                &format!("button_{}_{}", byte_offset, bit),
                                            ));
                                        }
                                    }
                                }
                                for dpad_btn in
                                    entry.profile.runtime.extract_dpad_buttons(&buf_bytes)
                                {
                                    current_buttons.insert(normalize_control_name(&dpad_btn));
                                }
                            }

                            let prev = previous_buttons.entry(controller_id.clone()).or_default();
                            let set_changed = *prev != current_buttons;

                            if set_changed {
                                let pressed_now: Vec<String> =
                                    newly_pressed(prev, &current_buttons);

                                // Full pressed set for Last Button / Command UI.
                                let mut buttons_list: Vec<String> =
                                    current_buttons.iter().cloned().collect();
                                buttons_list.sort();
                                let _ = app_handle.emit(
                                    events::CONTROLLER_BUTTONS_CHANGED,
                                    serde_json::json!({
                                        "controller_id": controller_id,
                                        "buttons": buttons_list,
                                    }),
                                );

                                // Individual presses for record mode (already friendly UPPERCASE).
                                for button_name in &pressed_now {
                                    let _ = app_handle.emit(
                                        events::CONTROLLER_BUTTON_PRESSED,
                                        serde_json::json!({
                                            "controller_id": controller_id,
                                            "button": button_name,
                                        }),
                                    );
                                }

                                // Dispatch only when something was *pressed* (not pure release).
                                // X then L1 while holding X → first fires X, then fires L1+X.
                                // 3+ buttons (incl. dpad) → ignored inside dispatch_pressed_set.
                                if !pressed_now.is_empty() {
                                    let profiles =
                                        active_profiles.read().unwrap_or_else(|e| e.into_inner());
                                    if let Some(profile) = profiles.get(&controller_id) {
                                        button_action_service
                                            .dispatch_pressed_set(&current_buttons, profile);
                                    }
                                }
                            }

                            previous_buttons.insert(controller_id.clone(), current_buttons);
                        }

                        previous_bytes.insert(controller_id.clone(), buf_bytes);
                        // Get per-controller active profile (with auto-activation on first poll)
                        let profile_mapping = {
                            let profiles = active_profiles.read().unwrap_or_else(|e| e.into_inner());
                            if let Some(profile) = profiles.get(&controller_id) {
                                profile.clone()
                            } else {
                                // Auto-activate via stable VID:PID key (matches set_active_profile persist).
                                drop(profiles);
                                let vid_pid = format!(
                                    "{:04X}:{:04X}",
                                    poll_list[i].vendor_id, poll_list[i].product_id
                                );
                                if let Some(profile_name) =
                                    get_last_used_profile(&app_handle, &vid_pid)
                                {
                                    tracing::info!(
                                        "HidPoller: auto-activating last-used profile '{}' for {} ({})",
                                        profile_name, controller_id, vid_pid
                                    );
                                    let mut profiles =
                                        active_profiles.write().unwrap_or_else(|e| e.into_inner());
                                    if let Some(profile) = profiles.get(&controller_id).cloned() {
                                        profile
                                    } else if let Some(profile) =
                                        load_profile_by_name(&app_handle, &profile_name)
                                    {
                                        profiles.insert(controller_id.clone(), profile.clone());
                                        let _ = app_handle.emit(
                                            events::ACTIVE_PROFILE_CHANGED,
                                            ActiveProfileChanged {
                                                controller_id: controller_id.clone(),
                                                profile_name: Some(profile_name),
                                            },
                                        );
                                        profile
                                    } else {
                                        tracing::warn!(
                                            "HidPoller: last-used profile '{}' not found on disk for {}",
                                            profile_name, vid_pid
                                        );
                                        ControllerProfile::default()
                                    }
                                } else {
                                    ControllerProfile::default()
                                }
                            }
                        };

                        // Tilt sign contract (stick up = +) applied below via tilt_from_source; invert_tilt is only a user flip.
                        let mut mapped_axes = raw_axes.clone();

                        let lt_raw = get_axis_by_name(&mapped_axes, "lt");
                        let rt_raw = get_axis_by_name(&mapped_axes, "rt");
                        let z_axis = (rt_raw - lt_raw).clamp(-1.0, 1.0);
                        mapped_axes.insert("z_axis".to_string(), z_axis);

                        // Only push axis UI updates when we got a real HID report this tick.
                        // Empty read_timeout would otherwise flood the WebView with zero frames.
                        if !raw_axes.is_empty() {
                            let pan = get_axis_by_name(&mapped_axes, &profile_mapping.pan_axis);
                            let tilt = tilt_from_source(
                                get_axis_by_name(&mapped_axes, &profile_mapping.tilt_axis),
                                &profile_mapping.tilt_axis,
                                poll_list[i]
                                    .profile
                                    .runtime
                                    .vendor_axis_inverted(&profile_mapping.tilt_axis),
                            );
                            let zoom = get_axis_by_name(&mapped_axes, &profile_mapping.zoom_axis);
                            let pan_speed =
                                get_axis_by_name(&mapped_axes, &profile_mapping.pan_tilt_speed_axis);
                            let zoom_speed =
                                get_axis_by_name(&mapped_axes, &profile_mapping.zoom_speed_axis);
                            let left_x = get_axis_by_name(&mapped_axes, "left_x");
                            let left_y = get_axis_by_name(&mapped_axes, "left_y");
                            let right_x = get_axis_by_name(&mapped_axes, "right_x");
                            let right_y = get_axis_by_name(&mapped_axes, "right_y");

                            if let Ok(mut js) = joystick_values.write() {
                                js.pan = pan;
                                js.tilt = tilt;
                                js.zoom = zoom;
                                js.pan_speed = pan_speed;
                                js.zoom_speed = zoom_speed;
                                js.left_x = left_x;
                                js.left_y = left_y;
                                js.right_x = right_x;
                                js.right_y = right_y;
                                js.z_axis = z_axis;
                                js.named_axes = mapped_axes.clone();
                            }

                            let _ = app_handle.emit(
                                events::CONTROLLER_AXIS_CHANGED,
                                AxisUpdate {
                                    controller_id: controller_id.clone(),
                                    pan,
                                    tilt,
                                    zoom,
                                    pan_speed,
                                    zoom_speed,
                                    left_x,
                                    left_y,
                                    right_x,
                                    right_y,
                                    z_axis,
                                    named_axes: mapped_axes.clone(),
                                },
                            );
                            record_input(&mut input_lat, report_in_hand);
                        }

                        i += 1;
                    }

                    thread::sleep(POLL_INTERVAL);
                }
            }

            tracing::info!("HidPoller stopped");
        });

        *self.handle.lock().unwrap() = Some(handle);
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(handle) = self.handle.lock().unwrap().take() {
            handle.join().ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_input_samples_from_report_in_hand() {
        let mut w = LatencyWindow::new(10);
        let t = Instant::now() - Duration::from_millis(5);
        record_input(&mut w, t);
        assert_eq!(w.total(), 1);
        assert!(w.percentile(95.0).unwrap() >= 5.0);
    }

    fn last_used_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("argus_win_lup_{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("last_used_profiles.json")
    }

    /// Every file in dir other than the original mapping file.
    fn other_files(dir: &std::path::Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.file_name().and_then(|n| n.to_str()) != Some("last_used_profiles.json"))
            .collect()
    }

    #[test]
    fn missing_last_used_profiles_returns_empty_without_backup() {
        let path = last_used_path("missing");
        let dir = path.parent().unwrap();
        assert!(super::load_last_used_profiles_from_path(&path).is_empty());
        assert!(!path.exists());
        assert!(other_files(dir).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_last_used_profiles_is_quarantined_and_returns_empty() {
        for (label, contents) in [
            ("corrupt_json", b"{not json".to_vec()),
            ("corrupt_utf8", vec![0xff, 0xfe, 0xfd]),
        ] {
            let path = last_used_path(label);
            let dir = path.parent().unwrap();
            std::fs::write(&path, &contents).unwrap();
            assert!(super::load_last_used_profiles_from_path(&path).is_empty());
            assert!(!path.exists(), "corrupt file should be renamed away");
            let backups = other_files(dir);
            assert_eq!(backups.len(), 1, "expected one backup: {backups:?}");
            assert_eq!(std::fs::read(&backups[0]).unwrap(), contents);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn valid_last_used_profiles_is_loaded_without_quarantine() {
        let path = last_used_path("valid");
        let dir = path.parent().unwrap();
        let contents = r#"{"1234:5678":"Studio A"}"#;
        std::fs::write(&path, contents).unwrap();
        let mapping = super::load_last_used_profiles_from_path(&path);
        assert_eq!(
            mapping.get("1234:5678").map(String::as_str),
            Some("Studio A")
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
        assert!(other_files(dir).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
