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
#[cfg(any(windows, test))]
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

    /// Drop a remembered position so the next separate step reads the device.
    /// Velocity control does not know the absolute position it left the gimbal in.
    pub fn forget(device: &str, index: u32, prop: i32) {
        let mut m = map().lock().unwrap_or_else(|e| e.into_inner());
        m.remove(&(device.to_string(), index, prop));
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

/// How one tick sends pan and tilt. Chosen once per open, and again if a
/// combined SET fails.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanTiltMode {
    /// `KSPROPERTY_CAMERACONTROL_PANTILT_RELATIVE`: both speeds, one call.
    CombinedRelative,
    /// `KSPROPERTY_CAMERACONTROL_PANTILT`: both positions, one call.
    CombinedAbsolute,
    /// Today's path: `IAMCameraControl` Pan, then Tilt.
    Separate,
}

#[cfg(any(windows, test))]
impl PanTiltMode {
    fn as_log(self) -> &'static str {
        match self {
            Self::CombinedRelative => "combined_relative",
            Self::CombinedAbsolute => "combined_absolute",
            Self::Separate => "separate",
        }
    }
}

/// Signed or unsigned speed limits reported by the camera.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SpeedRange {
    min: i32,
    max: i32,
}

/// Joystick path. Relative wins. A failed combined SET forces the separate path
/// even when the other combined property is still available for presets.
#[cfg(any(windows, test))]
fn select_move_mode(relative_ok: bool, absolute_ok: bool, force_separate: bool) -> PanTiltMode {
    if force_separate {
        PanTiltMode::Separate
    } else if relative_ok {
        PanTiltMode::CombinedRelative
    } else if absolute_ok {
        PanTiltMode::CombinedAbsolute
    } else {
        PanTiltMode::Separate
    }
}

/// Map one stick axis onto the device speed range. A released axis is 0 so a
/// combined relative stop is the pair `(0, 0)`.
#[cfg(any(windows, test))]
fn map_axis_speed(axis: f64, speed: f64, range: SpeedRange) -> i32 {
    if axis.abs() < 0.01 || speed.abs() < 0.01 {
        return 0;
    }
    let t = (axis.signum() * (axis.abs() * speed).min(1.0)).clamp(-1.0, 1.0);
    if range.min < 0 && range.max > 0 {
        let value = if t > 0.0 {
            (t * range.max as f64).round() as i32
        } else {
            (t.abs() * range.min as f64).round() as i32
        };
        let value = if value == 0 {
            if t > 0.0 { 1 } else { -1 }
        } else {
            value
        };
        return value.clamp(range.min, range.max);
    }
    // Unsigned range: the magnitude sits inside what the device reported, and
    // the sign is the direction. A live stick must not round down to 0, including
    // when the reported minimum is 0 — that would drop a tiny deflection.
    let lo = range.min.max(0);
    let hi = range.max.max(lo);
    if hi == 0 {
        return 0;
    }
    let mag = (lo as f64 + (hi - lo) as f64 * t.abs()).round() as i32;
    let mut mag = mag.clamp(lo, hi);
    if mag == 0 {
        mag = 1.min(hi);
    }
    let signed = if t < 0.0 { -mag } else { mag };
    let mag = signed.saturating_abs().clamp(lo.min(mag), hi);
    if signed < 0 && mag > 0 { -mag } else { mag }
}

#[cfg(any(windows, test))]
fn combined_relative_axes(
    pan: f64,
    tilt: f64,
    speed: f64,
    pan_range: SpeedRange,
    tilt_range: SpeedRange,
) -> (i32, i32) {
    (
        map_axis_speed(pan, speed, pan_range),
        map_axis_speed(tilt, speed, tilt_range),
    )
}

/// `KSPROPERTY_TYPE_SET` bit in a `KSPROPERTY_DESCRIPTION.AccessFlags`.
#[cfg(any(windows, test))]
const KS_SUPPORT_SET: u32 = 2;
/// `KSPROPERTY_MEMBER_RANGES` / `KSPROPERTY_MEMBER_STEPPEDRANGES`.
#[cfg(any(windows, test))]
const KS_MEMBER_RANGES: u32 = 1;
#[cfg(any(windows, test))]
const KS_MEMBER_STEPPED: u32 = 2;

#[cfg(any(windows, test))]
fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let bytes: [u8; 4] = buf.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

#[cfg(any(windows, test))]
fn read_i32_le(buf: &[u8], off: usize) -> Option<i32> {
    let bytes: [u8; 4] = buf.get(off..off + 4)?.try_into().ok()?;
    Some(i32::from_le_bytes(bytes))
}

#[cfg(any(windows, test))]
fn basic_support_can_set(buf: &[u8]) -> bool {
    read_u32_le(buf, 0).is_some_and(|flags| flags & KS_SUPPORT_SET != 0)
}

/// Pan and tilt speed ranges from a `KSPROPERTY_TYPE_BASICSUPPORT` buffer.
/// The header is the 40-byte `KSPROPERTY_DESCRIPTION` from the windows 0.61
/// bindings (`KSIDENTIFIER` is 24 bytes). Member lists follow that header.
/// `DescriptionSize` is the whole blob, so it bounds the read rather than
/// locating the lists. The first list is pan, the second is tilt. One list
/// is used for both axes.
#[cfg(any(windows, test))]
fn speed_ranges_from_basic_support(buf: &[u8]) -> Option<(SpeedRange, SpeedRange)> {
    if buf.len() < 40 {
        return None;
    }
    let desc_size = read_u32_le(buf, 4)? as usize;
    // A size of exactly the header is often left at `sizeof` while the member
    // bytes still follow. A larger size is the documented end of the blob.
    let end = if desc_size > 40 {
        desc_size.min(buf.len())
    } else {
        buf.len()
    };
    let members = read_u32_le(buf, 32)? as usize;
    let mut off = 40;
    let mut ranges = Vec::new();
    for _ in 0..members.min(4) {
        if off + 16 > end {
            break;
        }
        let flags = read_u32_le(buf, off)?;
        let members_size = read_u32_le(buf, off + 4)? as usize;
        let count = read_u32_le(buf, off + 8)? as usize;
        off += 16;
        let stride = if members_size == 0 {
            if flags == KS_MEMBER_RANGES { 8 } else { 16 }
        } else {
            members_size
        };
        if (flags == KS_MEMBER_RANGES || flags == KS_MEMBER_STEPPED) && count > 0 {
            let base = if flags == KS_MEMBER_STEPPED { off + 8 } else { off };
            if base + 8 <= end {
                if let (Some(min), Some(max)) = (read_i32_le(buf, base), read_i32_le(buf, base + 4))
                {
                    if max >= min {
                        ranges.push(SpeedRange { min, max });
                    }
                }
            }
        }
        off = off.saturating_add(stride.saturating_mul(count.max(1)));
    }
    match ranges.as_slice() {
        [pan, tilt, ..] => Some((*pan, *tilt)),
        [only] => Some((*only, *only)),
        [] => None,
    }
}

/// One axis limit from a basicsupport blob. `step` is `SteppingDelta` when
/// the member is stepped, and absent for a plain bounds range.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KsProbeRange {
    min: i32,
    max: i32,
    step: Option<u32>,
}

/// Access flags and ranges for the diagnostic line. This does not decide the
/// pan/tilt mode; [`speed_ranges_from_basic_support`] still does that.
#[cfg(any(windows, test))]
fn ks_probe_details(buf: &[u8]) -> (Option<u32>, Vec<KsProbeRange>) {
    let access = read_u32_le(buf, 0);
    if buf.len() < 40 {
        return (access, Vec::new());
    }
    let desc_size = read_u32_le(buf, 4).unwrap_or(0) as usize;
    let end = if desc_size > 40 {
        desc_size.min(buf.len())
    } else {
        buf.len()
    };
    let members = read_u32_le(buf, 32).unwrap_or(0) as usize;
    let mut off = 40usize;
    let mut ranges = Vec::new();
    for _ in 0..members.min(4) {
        if off + 16 > end {
            break;
        }
        let Some(flags) = read_u32_le(buf, off) else {
            break;
        };
        let members_size = read_u32_le(buf, off + 4).unwrap_or(0) as usize;
        let count = read_u32_le(buf, off + 8).unwrap_or(0) as usize;
        off += 16;
        let stride = if members_size == 0 {
            if flags == KS_MEMBER_RANGES { 8 } else { 16 }
        } else {
            members_size
        };
        if count > 0 && (flags == KS_MEMBER_RANGES || flags == KS_MEMBER_STEPPED) {
            let (base, step) = if flags == KS_MEMBER_STEPPED {
                (off + 8, read_u32_le(buf, off))
            } else {
                (off, None)
            };
            if base + 8 <= end {
                if let (Some(min), Some(max)) = (read_i32_le(buf, base), read_i32_le(buf, base + 4))
                {
                    if max >= min {
                        ranges.push(KsProbeRange { min, max, step });
                    }
                }
            }
        }
        off = off.saturating_add(stride.saturating_mul(count.max(1)));
    }
    (access, ranges)
}

/// `hr=0x<8 hex digits>` for a signed HRESULT, including failure codes.
#[cfg(any(windows, test))]
fn format_hresult(hr: i32) -> String {
    format!("0x{:08x}", hr as u32)
}

/// One open-time probe. `get_hr` is set only when a GET was issued. A failed
/// GET stays in the line so the HRESULT is not dropped.
#[cfg(any(windows, test))]
struct KsProbeLine<'a> {
    id: u32,
    hr: i32,
    bytes: u32,
    access: Option<u32>,
    ranges: &'a [KsProbeRange],
    get_hr: Option<i32>,
    values: &'a [i32],
}

#[cfg(any(windows, test))]
fn format_ks_probe_line(line: &KsProbeLine<'_>) -> String {
    let access = match line.access {
        Some(flags) => format!("0x{flags:08x}"),
        None => "-".to_string(),
    };
    let range = if line.ranges.is_empty() {
        "-".to_string()
    } else {
        line.ranges
            .iter()
            .map(|range| match range.step {
                Some(step) => format!("{}..{} {step}", range.min, range.max),
                None => format!("{}..{}", range.min, range.max),
            })
            .collect::<Vec<_>>()
            .join(",")
    };
    let default = if line.values.is_empty() {
        "-".to_string()
    } else {
        line.values
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut text = format!(
        "uvc ks probe id={} hr={} bytes={} access={} range={} default={}",
        line.id,
        format_hresult(line.hr),
        line.bytes,
        access,
        range,
        default,
    );
    if let Some(get_hr) = line.get_hr.filter(|hr| *hr != 0) {
        text.push_str(&format!(" get={}", format_hresult(get_hr)));
    }
    text
}

/// How long a combined move has to show up before a "didn't move" verdict.
/// 500 ms of real travel, plus the 2-3 tick (~150 ms) readback lag.
#[cfg(any(windows, test))]
fn motion_window() -> Duration {
    Duration::from_millis(500) + Duration::from_millis(150)
}

/// One axis of the motion check. `command` is the signed speed or step sent
/// this tick. `min`/`max` are the position limits.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug)]
struct MotionAxis {
    baseline: i32,
    command: i32,
    min: i32,
    max: i32,
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MotionGate {
    /// Too soon, or the stick is still at the slowest nonzero speed.
    Defer,
    /// Already against the stop in the commanded direction. Not evidence.
    Skip,
    /// Enough time on a free axis faster than ±1. Compare readback.
    Ready,
}

#[cfg(any(windows, test))]
fn axis_at_commanded_limit(axis: MotionAxis) -> bool {
    if axis.command > 0 {
        axis.baseline >= axis.max
    } else if axis.command < 0 {
        axis.baseline <= axis.min
    } else {
        false
    }
}

/// Whether this sample may decide that a combined SET is not driving the gimbal.
/// A minimum ±1 speed is deferred, and a baseline already on the commanded
/// stop is skipped. Neither locks the verdict.
#[cfg(any(windows, test))]
fn motion_gate(elapsed: Duration, pan: MotionAxis, tilt: MotionAxis) -> MotionGate {
    let mut any_fast = false;
    let mut any_free = false;
    for axis in [pan, tilt] {
        if axis.command == 0 || axis.command.abs() <= 1 {
            continue;
        }
        any_fast = true;
        if !axis_at_commanded_limit(axis) {
            any_free = true;
        }
    }
    if !any_fast {
        MotionGate::Defer
    } else if !any_free {
        MotionGate::Skip
    } else if elapsed < motion_window() {
        MotionGate::Defer
    } else {
        MotionGate::Ready
    }
}

/// What to do with an unresolved motion check on this tick.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MotionWatchStep {
    /// Resolved, or this tick is not a move. Leave the baseline alone.
    Hold,
    /// Same press. Keep the baseline and the clock.
    Continue,
    /// A new press started while the check is still unresolved. Drop the
    /// baseline and start the 650 ms window over.
    Reset,
}

/// The window belongs to the current press. The first moving tick of a new
/// press, while the previous check has not decided, starts it again.
#[cfg(any(windows, test))]
fn motion_watch_step(resolved: bool, press_open: bool, moving: bool) -> MotionWatchStep {
    if resolved || !moving {
        MotionWatchStep::Hold
    } else if press_open {
        MotionWatchStep::Continue
    } else {
        MotionWatchStep::Reset
    }
}

/// Sub-step threshold: any raw change on a free axis counts. A full step is
/// too coarse for a slow stick measured over this window.
#[cfg(any(windows, test))]
fn motion_moved(pan: MotionAxis, tilt: MotionAxis, now: (i32, i32)) -> bool {
    [(pan, now.0), (tilt, now.1)].into_iter().any(|(axis, pos)| {
        axis.command.abs() > 1 && !axis_at_commanded_limit(axis) && (pos - axis.baseline).abs() > 0
    })
}

/// What a "didn't move" verdict changes. Relative failure cancels the latched
/// speed and leaves combined absolute available. Absolute failure does not
/// clear relative, and it does not pretend a velocity needs cancelling.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NoMoveEffect {
    cancel_speed: bool,
    clear_relative: bool,
    clear_absolute: bool,
}

#[cfg(any(windows, test))]
fn no_move_effect(checking_relative: bool) -> NoMoveEffect {
    if checking_relative {
        NoMoveEffect {
            cancel_speed: true,
            clear_relative: true,
            clear_absolute: false,
        }
    } else {
        NoMoveEffect {
            cancel_speed: false,
            clear_relative: false,
            clear_absolute: true,
        }
    }
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RelativeStop {
    /// Nothing is latched, or this tick already sent the failed `(0, 0)`.
    None,
    /// Send a best-effort combined `(0, 0)` so a latched speed cannot coast.
    Cancel,
}

/// While a combined relative speed is latched, a stop and the fallback of a
/// failed move must emit `(0, 0)`. The separate path sends nothing for a stop.
/// A failed stop already was that `(0, 0)`; the next stop retries it.
#[cfg(any(windows, test))]
fn relative_stop_action(speed_active: bool, is_stop: bool, set_failed: bool) -> RelativeStop {
    if !speed_active || (set_failed && is_stop) {
        RelativeStop::None
    } else if set_failed || is_stop {
        RelativeStop::Cancel
    } else {
        RelativeStop::None
    }
}

/// `returned` bigger than the buffer we offered. `Some` is the next size to
/// ask for, capped so a wild length cannot allocate without bound.
#[cfg(any(windows, test))]
fn larger_probe_buffer(returned: u32, buf_len: usize, cap: usize) -> Option<usize> {
    let n = usize::try_from(returned).unwrap_or(0);
    if n > buf_len {
        Some(n.min(cap).max(buf_len.saturating_add(1)))
    } else {
        None
    }
}

/// A released stick. An open failure on this command must not feed the
/// link-dead streak: idle debounce would otherwise mark a quiet camera Error.
fn is_idle_stop(op: &DeviceOp) -> bool {
    matches!(
        op,
        DeviceOp::AdjustPanTilt { pan, tilt, .. } if pan.abs() < 0.01 && tilt.abs() < 0.01
    )
}

/// Idle debounce fires about every 300 ms. Opening a session or writing KS
/// `(0, 0)` on each of those is enumeration and bus traffic while nothing is
/// moving.
///
/// `worker_latched` lives on the STA thread, not in the open session, so it
/// survives a device error that drops the session mid-hold. While it is set,
/// a stop reopens the device and sends `(0, 0)`. With the flag clear, an idle
/// stop does not open the device and does not write KS.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IdleStopPlan {
    Noop,
    SendStop,
}

#[cfg(any(windows, test))]
fn idle_stop_plan(session_open: bool, worker_latched: bool) -> IdleStopPlan {
    match (session_open, worker_latched) {
        (_, true) => IdleStopPlan::SendStop,
        (_, false) => IdleStopPlan::Noop,
    }
}

/// An idle stop ends the current press, including one the worker skips.
/// Combined absolute never latches a speed, so those stops do not reach the
/// device and would otherwise leave the motion window stuck open.
#[cfg(any(windows, test))]
fn press_open_after_command(press_open: bool, idle_stop: bool) -> bool {
    press_open && !idle_stop
}

/// A fresh session is born unlatched. Hand it the worker latch so a preset
/// recall cancels a speed that was in flight when the previous handle dropped.
#[cfg(any(windows, test))]
fn restore_latch_on_fresh(worker_latched: bool, fresh: bool) -> bool {
    fresh && worker_latched
}

/// Which successful calls may replace the worker latch.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LatchCommit {
    /// Pan/tilt move, stop, or preset. The session flag after the call is truth.
    FollowSession,
    /// Pose, zoom, probe. A fresh session's default false must not wipe a latch.
    KeepWorker,
}

#[cfg(any(windows, test))]
fn latch_commit_for(op: &DeviceOp) -> LatchCommit {
    match op {
        DeviceOp::AdjustPanTilt { .. } | DeviceOp::SetPanTilt { .. } => LatchCommit::FollowSession,
        DeviceOp::Probe
        | DeviceOp::AdjustZoom { .. }
        | DeviceOp::SetZoom { .. }
        | DeviceOp::GetPose => LatchCommit::KeepWorker,
    }
}

/// Pose, zoom, and probe keep the worker latch. Stops, moves, and preset
/// recall publish the session flag, which those calls actually change.
#[cfg(any(windows, test))]
fn worker_latch_after_success(
    worker_latched: bool,
    session_latched: bool,
    commit: LatchCommit,
) -> bool {
    match commit {
        LatchCommit::FollowSession => session_latched,
        LatchCommit::KeepWorker => worker_latched,
    }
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
#[cfg(any(windows, test))]
struct WorkerRegistry<H> {
    entries: std::collections::HashMap<String, (H, usize)>,
}

#[cfg(any(windows, test))]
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
        let (pan, tilt) = flip_pan_tilt(pan.clamp(-1.0, 1.0), tilt.clamp(-1.0, 1.0));
        // Near-zero is a stop. Combined relative must deliver (0, 0). The
        // separate Pan/Tilt path treats that as a no-op inside the worker,
        // because an absolute position has nothing to cancel.
        let stopping = pan.abs() < 0.01 && tilt.abs() < 0.01;
        let speed = if stopping {
            0.0
        } else {
            speed.clamp(0.0, 1.0).max(0.05)
        };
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
    use std::cell::{Cell, RefCell};
    use std::sync::{Mutex, OnceLock};
    use windows::core::{Interface, GUID};
    use windows::Win32::Media::DirectShow::{
        IBaseFilter, ICreateDevEnum, IAMCameraControl, CameraControl_Flags_Manual,
        CameraControl_Focus, CameraControl_Pan, CameraControl_Tilt, CameraControl_Zoom,
    };
    use windows::Win32::Media::KernelStreaming::{
        IKsControl, KSIDENTIFIER, KSPROPERTY_CAMERACONTROL_FLAGS_MANUAL,
        KSPROPERTY_CAMERACONTROL_PAN_RELATIVE, KSPROPERTY_CAMERACONTROL_PANTILT,
        KSPROPERTY_CAMERACONTROL_PANTILT_RELATIVE, KSPROPERTY_CAMERACONTROL_S,
        KSPROPERTY_CAMERACONTROL_S2, KSPROPERTY_CAMERACONTROL_TILT_RELATIVE,
        KSPROPERTY_TYPE_BASICSUPPORT, KSPROPERTY_TYPE_GET, KSPROPERTY_TYPE_SET,
        PROPSETID_VIDCAP_CAMERACONTROL,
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

    fn u32_len(len: usize) -> u32 {
        u32::try_from(len).unwrap_or(u32::MAX)
    }

    fn prop_id(id: i32) -> u32 {
        u32::try_from(id).unwrap_or(0)
    }

    fn announce_mode(logged: &Cell<Option<PanTiltMode>>, mode: PanTiltMode) {
        if logged.get() == Some(mode) {
            return;
        }
        logged.set(Some(mode));
        // Static messages so the line is exactly `uvc pantilt mode=<mode>`.
        // `as_log` is what the non-Windows build and the tests call; matching
        // on it keeps that method live in this build too.
        match mode.as_log() {
            "combined_relative" => tracing::info!("uvc pantilt mode=combined_relative"),
            "combined_absolute" => tracing::info!("uvc pantilt mode=combined_absolute"),
            _ => tracing::info!("uvc pantilt mode=separate"),
        }
    }

    unsafe fn write_property_id(id: &mut KSIDENTIFIER, prop_id: u32, flags: u32) {
        id.Anonymous.Anonymous.Set = PROPSETID_VIDCAP_CAMERACONTROL;
        id.Anonymous.Anonymous.Id = prop_id;
        id.Anonymous.Anonymous.Flags = flags;
    }

    fn parse_probe(buf: &[u8], returned: u32) -> (bool, Option<(SpeedRange, SpeedRange)>) {
        let n = if returned == 0 {
            buf.len()
        } else {
            usize::try_from(returned).unwrap_or(0).min(buf.len())
        };
        let slice = &buf[..n];
        (
            basic_support_can_set(slice),
            speed_ranges_from_basic_support(slice),
        )
    }

    /// `KSPROPERTY_TYPE_BASICSUPPORT` for one camera-control property.
    /// `(false, None)` when the property is missing. A reply larger than the
    /// first buffer is asked again; that size is not treated as "unsupported".
    unsafe fn probe_property(
        ks: &IKsControl,
        prop_id: u32,
    ) -> (bool, Option<(SpeedRange, SpeedRange)>) {
        const FIRST: usize = 512;
        const CAP: usize = 64 * 1024;
        let mut buf = vec![0u8; FIRST];
        let mut returned = 0u32;
        let first_ok = ks_basicsupport(ks, prop_id, &mut buf, &mut returned).is_ok();
        let first_returned = returned;
        if let Some(bigger) = larger_probe_buffer(first_returned, buf.len(), CAP) {
            let first = if first_ok { Some(buf.clone()) } else { None };
            buf.resize(bigger, 0);
            returned = 0;
            if ks_basicsupport(ks, prop_id, &mut buf, &mut returned).is_ok() {
                return parse_probe(&buf, returned);
            }
            if let Some(first) = first {
                return parse_probe(&first, first_returned);
            }
            return (false, None);
        }
        if !first_ok {
            return (false, None);
        }
        parse_probe(&buf, returned)
    }

    unsafe fn ks_basicsupport(
        ks: &IKsControl,
        prop_id: u32,
        buf: &mut [u8],
        returned: &mut u32,
    ) -> windows::core::Result<()> {
        let mut prop = KSPROPERTY_CAMERACONTROL_S2::default();
        write_property_id(&mut prop.Property, prop_id, KSPROPERTY_TYPE_BASICSUPPORT);
        let len = u32_len(std::mem::size_of::<KSPROPERTY_CAMERACONTROL_S2>());
        let ptr = &mut prop as *mut KSPROPERTY_CAMERACONTROL_S2;
        *returned = 0;
        ks.KsProperty(
            ptr.cast::<KSIDENTIFIER>(),
            len,
            buf.as_mut_ptr().cast::<std::ffi::c_void>(),
            u32_len(buf.len()),
            returned,
        )
    }

    fn ks_hresult(result: windows::core::Result<()>) -> i32 {
        match result {
            Ok(()) => 0,
            Err(err) => err.code().0,
        }
    }

    /// BASICSUPPORT with the same size retry as the mode probe. The HRESULT of
    /// the call we keep is returned, including a failed retry.
    unsafe fn query_basicsupport(ks: &IKsControl, id: u32) -> (i32, u32, Vec<u8>) {
        const FIRST: usize = 512;
        const CAP: usize = 64 * 1024;
        let mut buf = vec![0u8; FIRST];
        let mut returned = 0u32;
        let hr = ks_hresult(ks_basicsupport(ks, id, &mut buf, &mut returned));
        if let Some(bigger) = larger_probe_buffer(returned, buf.len(), CAP) {
            buf.resize(bigger, 0);
            returned = 0;
            let hr = ks_hresult(ks_basicsupport(ks, id, &mut buf, &mut returned));
            return (hr, returned, buf);
        }
        (hr, returned, buf)
    }

    /// GET of a relative property. A pair reads Value1 and Value2. A single
    /// axis reads Value. The HRESULT is the call's, not a swallowed failure.
    unsafe fn query_relative_get(ks: &IKsControl, id: u32, pair: bool) -> (i32, Vec<i32>) {
        let mut returned = 0u32;
        if pair {
            let mut prop = KSPROPERTY_CAMERACONTROL_S2::default();
            write_property_id(&mut prop.Property, id, KSPROPERTY_TYPE_GET);
            let len = u32_len(std::mem::size_of::<KSPROPERTY_CAMERACONTROL_S2>());
            let ptr = &mut prop as *mut KSPROPERTY_CAMERACONTROL_S2;
            let hr = ks_hresult(ks.KsProperty(
                ptr.cast::<KSIDENTIFIER>(),
                len,
                ptr.cast::<std::ffi::c_void>(),
                len,
                &mut returned,
            ));
            let values = if hr == 0 {
                vec![prop.Value1, prop.Value2]
            } else {
                Vec::new()
            };
            (hr, values)
        } else {
            let mut prop = KSPROPERTY_CAMERACONTROL_S::default();
            write_property_id(&mut prop.Property, id, KSPROPERTY_TYPE_GET);
            let len = u32_len(std::mem::size_of::<KSPROPERTY_CAMERACONTROL_S>());
            let ptr = &mut prop as *mut KSPROPERTY_CAMERACONTROL_S;
            let hr = ks_hresult(ks.KsProperty(
                ptr.cast::<KSIDENTIFIER>(),
                len,
                ptr.cast::<std::ffi::c_void>(),
                len,
                &mut returned,
            ));
            let values = if hr == 0 { vec![prop.Value] } else { Vec::new() };
            (hr, values)
        }
    }

    /// One info line per camera-control id. Ids 10, 11 and 17 also GET.
    /// Nothing here is passed to [`select_move_mode`].
    unsafe fn log_ks_probes(ks: &IKsControl) {
        // (id, relative GET, pair values)
        let specs = [
            (KSPROPERTY_CAMERACONTROL_PANTILT.0, false, false),
            (KSPROPERTY_CAMERACONTROL_PAN_RELATIVE.0, true, false),
            (KSPROPERTY_CAMERACONTROL_TILT_RELATIVE.0, true, false),
            (KSPROPERTY_CAMERACONTROL_PANTILT_RELATIVE.0, true, true),
        ];
        for (id, get, pair) in specs {
            let prop = prop_id(id);
            let (hr, bytes, buf) = query_basicsupport(ks, prop);
            let n = usize::try_from(bytes).unwrap_or(0).min(buf.len());
            let (access, ranges) = if n >= 4 {
                ks_probe_details(&buf[..n])
            } else {
                (None, Vec::new())
            };
            let (get_hr, values) = if get {
                let (get_hr, values) = query_relative_get(ks, prop, pair);
                (Some(get_hr), values)
            } else {
                (None, Vec::new())
            };
            let line = format_ks_probe_line(&KsProbeLine {
                id: prop,
                hr,
                bytes,
                access,
                ranges: &ranges,
                get_hr,
                values: &values,
            });
            tracing::info!("{line}");
        }
    }

    /// One probe per open. A missing `IKsControl` or a failed basicsupport
    /// query leaves the session on separate Pan/Tilt.
    fn probe_pantilt(
        filter: &IBaseFilter,
    ) -> (Option<IKsControl>, bool, bool, SpeedRange, SpeedRange) {
        // 1 is the slowest non-zero speed. 1..=10 still scales with the stick.
        let fallback = SpeedRange { min: 1, max: 10 };
        let ks = match filter.cast::<IKsControl>() {
            Ok(ks) => ks,
            Err(e) => {
                let hr = format_hresult(e.code().0);
                tracing::info!("uvc IKsControl unavailable hr={hr}");
                return (None, false, false, fallback, fallback);
            }
        };
        // Read-only. The lines are not an input to mode selection below.
        unsafe { log_ks_probes(&ks) };
        let (relative_ok, ranges) =
            unsafe { probe_property(&ks, prop_id(KSPROPERTY_CAMERACONTROL_PANTILT_RELATIVE.0)) };
        let (absolute_ok, _) =
            unsafe { probe_property(&ks, prop_id(KSPROPERTY_CAMERACONTROL_PANTILT.0)) };
        let (pan_speed, tilt_speed) = if relative_ok {
            ranges.unwrap_or_else(|| {
                tracing::info!("uvc pantilt relative range defaulted");
                (fallback, fallback)
            })
        } else {
            (fallback, fallback)
        };
        (Some(ks), relative_ok, absolute_ok, pan_speed, tilt_speed)
    }

    /// One `KSPROPERTY_CAMERACONTROL_S2` set: Value1 is pan, Value2 is tilt.
    unsafe fn ks_set_pair(
        ks: &IKsControl,
        prop_id: u32,
        value1: i32,
        value2: i32,
    ) -> TransportResult<()> {
        let started = Instant::now();
        let mut prop = KSPROPERTY_CAMERACONTROL_S2::default();
        write_property_id(&mut prop.Property, prop_id, KSPROPERTY_TYPE_SET);
        prop.Value1 = value1;
        prop.Value2 = value2;
        prop.Flags = u32::try_from(KSPROPERTY_CAMERACONTROL_FLAGS_MANUAL).unwrap_or(2);
        let mut returned = 0u32;
        let len = u32_len(std::mem::size_of::<KSPROPERTY_CAMERACONTROL_S2>());
        // The identifier is the first field. Both pointers alias that one
        // struct for the duration of the call, which is the KS SET shape.
        let ptr = &mut prop as *mut KSPROPERTY_CAMERACONTROL_S2;
        let result = ks
            .KsProperty(
                ptr.cast::<KSIDENTIFIER>(),
                len,
                ptr.cast::<std::ffi::c_void>(),
                len,
                &mut returned,
            )
            .map_err(|e| {
                AppError::Internal(format!(
                    "KsProperty pantilt set failed (id={prop_id}, pan={value1}, tilt={value2}): {e}"
                ))
            });
        // One debug line per SET, same as before. Info builds do not emit it,
        // so a tick does not gain a log record.
        tracing::debug!(
            prop_id,
            value1,
            value2,
            set_ms = elapsed_ms(started),
            ok = result.is_ok(),
            "UVC pantilt KsProperty id={prop_id} pan={value1} tilt={value2}"
        );
        result
    }

    /// Next raw position for one axis, and whether it differs from the base.
    unsafe fn planned_axis(
        ctrl: &IAMCameraControl,
        device_name: &str,
        device_index: u32,
        r: PropRange,
        prop: i32,
        axis: f64,
        speed: f64,
    ) -> TransportResult<(i32, bool)> {
        let last = last_commanded::get(device_name, device_index, prop);
        let cur = if let Some(value) = settled_readback(last) {
            value
        } else {
            get_value(ctrl, prop)?
        };
        Ok(match relative_target(&r, cur, last, axis, speed) {
            Some(next) => (next, true),
            None => (cur, false),
        })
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
        ks: Option<IKsControl>,
        caps: DeviceCaps,
        friendly: String,
        pan_speed: SpeedRange,
        tilt_speed: SpeedRange,
        relative_ok: Cell<bool>,
        absolute_ok: Cell<bool>,
        /// A combined SET failed. Moves stay on separate Pan/Tilt until reopen.
        force_separate: Cell<bool>,
        logged_mode: Cell<Option<PanTiltMode>>,
        /// A non-zero combined relative SET succeeded and has not been cancelled.
        relative_speed_active: Cell<bool>,
        motion_baseline: Cell<Option<(i32, i32)>>,
        motion_started: Cell<Option<Instant>>,
        motion_read_fails: Cell<u32>,
        motion_checked: Cell<bool>,
        /// True after a moving tick of the current press, until an idle stop.
        /// The worker clears it even when that stop does not reach the device.
        motion_press_open: Cell<bool>,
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
        let (ks, relative_ok, absolute_ok, pan_speed, tilt_speed) = probe_pantilt(&filter);
        let dev = OpenDevice {
            ctrl,
            _filter: filter,
            ks,
            caps,
            friendly,
            pan_speed,
            tilt_speed,
            relative_ok: Cell::new(relative_ok),
            absolute_ok: Cell::new(absolute_ok),
            force_separate: Cell::new(false),
            logged_mode: Cell::new(None),
            relative_speed_active: Cell::new(false),
            motion_baseline: Cell::new(None),
            motion_started: Cell::new(None),
            motion_read_fails: Cell::new(0),
            motion_checked: Cell::new(false),
            motion_press_open: Cell::new(false),
        };
        announce_mode(
            &dev.logged_mode,
            select_move_mode(relative_ok, absolute_ok, false),
        );
        Ok(dev)
    }

    unsafe fn read_pan_tilt_raw(dev: &OpenDevice) -> Option<(i32, i32)> {
        if dev.caps.pan.is_none() || dev.caps.tilt.is_none() {
            return None;
        }
        let pan = get_value(&dev.ctrl, CameraControl_Pan.0).ok()?;
        let tilt = get_value(&dev.ctrl, CameraControl_Tilt.0).ok()?;
        Some((pan, tilt))
    }

    fn motion_limits(dev: &OpenDevice) -> Option<((i32, i32), (i32, i32))> {
        let pan = dev.caps.pan?;
        let tilt = dev.caps.tilt?;
        Some(((pan.min, pan.max), (tilt.min, tilt.max)))
    }

    fn note_motion_read_fail(dev: &OpenDevice) {
        let fails = dev.motion_read_fails.get().saturating_add(1);
        dev.motion_read_fails.set(fails);
        if fails >= 3 {
            dev.motion_checked.set(true);
        }
    }

    /// Position before the first moving combined tick. A few failed reads give
    /// up the check and leave the combined mode in place.
    unsafe fn prepare_motion_baseline(dev: &OpenDevice) {
        if dev.motion_checked.get() || dev.motion_baseline.get().is_some() {
            return;
        }
        match read_pan_tilt_raw(dev) {
            Some(base) => {
                dev.motion_baseline.set(Some(base));
                dev.motion_started.set(Some(Instant::now()));
            }
            None => note_motion_read_fail(dev),
        }
    }

    fn clear_motion_watch(dev: &OpenDevice) {
        dev.motion_baseline.set(None);
        dev.motion_started.set(None);
        dev.motion_read_fails.set(0);
    }

    /// A moving tick of a new press restarts an unresolved check. Later ticks
    /// of that same press keep the baseline and the clock.
    unsafe fn note_motion_sample(dev: &OpenDevice, moving: bool) {
        match motion_watch_step(
            dev.motion_checked.get(),
            dev.motion_press_open.get(),
            moving,
        ) {
            MotionWatchStep::Hold => {}
            MotionWatchStep::Continue => prepare_motion_baseline(dev),
            MotionWatchStep::Reset => {
                clear_motion_watch(dev);
                prepare_motion_baseline(dev);
            }
        }
        if moving {
            dev.motion_press_open.set(true);
        }
    }

    /// After the measurement window, an unchanged readback drops the mode that
    /// was checked. A relative failure sends `(0, 0)` and leaves absolute on.
    unsafe fn finish_motion_check(
        dev: &OpenDevice,
        pan_cmd: i32,
        tilt_cmd: i32,
        checking_relative: bool,
    ) {
        if dev.motion_checked.get() {
            return;
        }
        let (Some(baseline), Some(started), Some((pan_lim, tilt_lim))) = (
            dev.motion_baseline.get(),
            dev.motion_started.get(),
            motion_limits(dev),
        ) else {
            if dev.motion_baseline.get().is_some() && motion_limits(dev).is_none() {
                dev.motion_checked.set(true);
            }
            return;
        };
        let pan = MotionAxis {
            baseline: baseline.0,
            command: pan_cmd,
            min: pan_lim.0,
            max: pan_lim.1,
        };
        let tilt = MotionAxis {
            baseline: baseline.1,
            command: tilt_cmd,
            min: tilt_lim.0,
            max: tilt_lim.1,
        };
        if motion_gate(started.elapsed(), pan, tilt) != MotionGate::Ready {
            return;
        }
        let Some(now) = read_pan_tilt_raw(dev) else {
            note_motion_read_fail(dev);
            return;
        };
        if motion_moved(pan, tilt, now) {
            dev.motion_checked.set(true);
            return;
        }
        let effect = no_move_effect(checking_relative);
        if effect.cancel_speed || dev.relative_speed_active.get() {
            best_effort_combined_stop(dev);
        }
        if effect.clear_relative {
            dev.relative_ok.set(false);
        }
        if effect.clear_absolute {
            dev.absolute_ok.set(false);
        }
        let next = select_move_mode(
            dev.relative_ok.get(),
            dev.absolute_ok.get(),
            dev.force_separate.get(),
        );
        announce_mode(&dev.logged_mode, next);
        if next == PanTiltMode::Separate {
            dev.motion_checked.set(true);
        } else {
            clear_motion_watch(dev);
        }
    }

    unsafe fn best_effort_combined_stop(dev: &OpenDevice) {
        let Some(ks) = dev.ks.as_ref() else {
            // No combined speed can be running without IKsControl. Leaving the
            // flag set would retry this stop and never clear the worker latch.
            if dev.relative_speed_active.replace(false) {
                log_no_ks_stop_once();
            }
            return;
        };
        let id = prop_id(KSPROPERTY_CAMERACONTROL_PANTILT_RELATIVE.0);
        if ks_set_pair(ks, id, 0, 0).is_ok() {
            dev.relative_speed_active.set(false);
        }
    }

    fn log_no_ks_stop_once() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::info!("uvc combined stop cleared, no IKsControl"));
    }

    fn cancel_latched_speed(dev: &OpenDevice, is_stop: bool, set_failed: bool) {
        if relative_stop_action(dev.relative_speed_active.get(), is_stop, set_failed)
            == RelativeStop::Cancel
        {
            unsafe { best_effort_combined_stop(dev) };
        }
    }

    unsafe fn adjust_separate(
        dev: &OpenDevice,
        device_name: &str,
        device_index: u32,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()> {
        let stopping = pan.abs() < 0.01 && tilt.abs() < 0.01;
        cancel_latched_speed(dev, stopping, false);
        if pan.abs() >= 0.01 {
            if let Some(r) = dev.caps.pan {
                step_axis(
                    &dev.ctrl,
                    device_name,
                    device_index,
                    r,
                    CameraControl_Pan.0,
                    pan,
                    speed,
                )?;
            } else {
                tracing::warn!("UVC pan not supported on this device");
            }
        }
        if tilt.abs() >= 0.01 {
            if let Some(r) = dev.caps.tilt {
                step_axis(
                    &dev.ctrl,
                    device_name,
                    device_index,
                    r,
                    CameraControl_Tilt.0,
                    tilt,
                    speed,
                )?;
            } else {
                tracing::warn!("UVC tilt not supported on this device");
            }
        }
        Ok(())
    }

    fn fall_back_to_separate(dev: &OpenDevice) {
        dev.force_separate.set(true);
        announce_mode(&dev.logged_mode, PanTiltMode::Separate);
    }

    unsafe fn adjust_combined_relative(
        dev: &OpenDevice,
        device_name: &str,
        device_index: u32,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()> {
        let stopping = pan.abs() < 0.01 && tilt.abs() < 0.01;
        // A stop with nothing latched must not write KS (0, 0) on every debounce.
        if stopping && !dev.relative_speed_active.get() {
            return Ok(());
        }
        let Some(ks) = dev.ks.as_ref() else {
            cancel_latched_speed(dev, stopping, true);
            fall_back_to_separate(dev);
            return adjust_separate(dev, device_name, device_index, pan, tilt, speed);
        };
        let (pan_v, tilt_v) =
            combined_relative_axes(pan, tilt, speed, dev.pan_speed, dev.tilt_speed);
        let moving = pan_v != 0 || tilt_v != 0;
        note_motion_sample(dev, moving);
        let id = prop_id(KSPROPERTY_CAMERACONTROL_PANTILT_RELATIVE.0);
        if let Err(e) = ks_set_pair(ks, id, pan_v, tilt_v) {
            tracing::debug!(error = %e, "uvc combined relative set failed");
            cancel_latched_speed(dev, stopping, true);
            fall_back_to_separate(dev);
            return adjust_separate(dev, device_name, device_index, pan, tilt, speed);
        }
        dev.relative_speed_active.set(moving);
        if moving {
            finish_motion_check(dev, pan_v, tilt_v, true);
        }
        // Speeds are not positions. The next separate tick has to read the device.
        last_commanded::forget(device_name, device_index, CameraControl_Pan.0);
        last_commanded::forget(device_name, device_index, CameraControl_Tilt.0);
        Ok(())
    }

    unsafe fn adjust_combined_absolute(
        dev: &OpenDevice,
        device_name: &str,
        device_index: u32,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()> {
        let (Some(ks), Some(pan_r), Some(tilt_r)) = (dev.ks.as_ref(), dev.caps.pan, dev.caps.tilt)
        else {
            dev.absolute_ok.set(false);
            fall_back_to_separate(dev);
            return adjust_separate(dev, device_name, device_index, pan, tilt, speed);
        };
        let (pan_v, pan_changed) = planned_axis(
            &dev.ctrl,
            device_name,
            device_index,
            pan_r,
            CameraControl_Pan.0,
            pan,
            speed,
        )?;
        let (tilt_v, tilt_changed) = planned_axis(
            &dev.ctrl,
            device_name,
            device_index,
            tilt_r,
            CameraControl_Tilt.0,
            tilt,
            speed,
        )?;
        // A released stick holds the current pair. Nothing to send.
        if !pan_changed && !tilt_changed {
            return Ok(());
        }
        note_motion_sample(dev, true);
        let id = prop_id(KSPROPERTY_CAMERACONTROL_PANTILT.0);
        if let Err(e) = ks_set_pair(ks, id, pan_v, tilt_v) {
            tracing::debug!(error = %e, "uvc combined absolute set failed");
            dev.absolute_ok.set(false);
            fall_back_to_separate(dev);
            return adjust_separate(dev, device_name, device_index, pan, tilt, speed);
        }
        last_commanded::set(device_name, device_index, CameraControl_Pan.0, pan_v);
        last_commanded::set(device_name, device_index, CameraControl_Tilt.0, tilt_v);
        let pan_cmd = if pan.abs() < 0.01 {
            0
        } else {
            relative_delta(&pan_r, pan, speed)
        };
        let tilt_cmd = if tilt.abs() < 0.01 {
            0
        } else {
            relative_delta(&tilt_r, tilt, speed)
        };
        finish_motion_check(dev, pan_cmd, tilt_cmd, false);
        Ok(())
    }

    unsafe fn adjust_pan_tilt(
        dev: &OpenDevice,
        device_name: &str,
        device_index: u32,
        pan: f64,
        tilt: f64,
        speed: f64,
    ) -> TransportResult<()> {
        let stopping = pan.abs() < 0.01 && tilt.abs() < 0.01;
        if stopping {
            // The next moving tick is a new press, so an unresolved check
            // starts its window over.
            dev.motion_press_open.set(false);
            cancel_latched_speed(dev, true, false);
            if !dev.relative_speed_active.get() {
                return Ok(());
            }
        }
        let mode = select_move_mode(
            dev.relative_ok.get(),
            dev.absolute_ok.get(),
            dev.force_separate.get(),
        );
        announce_mode(&dev.logged_mode, mode);
        match mode {
            PanTiltMode::CombinedRelative => {
                adjust_combined_relative(dev, device_name, device_index, pan, tilt, speed)
            }
            PanTiltMode::CombinedAbsolute => {
                adjust_combined_absolute(dev, device_name, device_index, pan, tilt, speed)
            }
            PanTiltMode::Separate => {
                adjust_separate(dev, device_name, device_index, pan, tilt, speed)
            }
        }
    }

    unsafe fn set_pan_tilt_absolute(
        dev: &OpenDevice,
        device_name: &str,
        device_index: u32,
        pan: f64,
        tilt: f64,
    ) -> TransportResult<()> {
        // A latched relative speed keeps the gimbal running under the preset.
        cancel_latched_speed(dev, true, false);
        if dev.absolute_ok.get() {
            if let (Some(ks), Some(pr), Some(tr)) = (dev.ks.as_ref(), dev.caps.pan, dev.caps.tilt) {
                let pan_v = pr.denorm(pan);
                let tilt_v = tr.denorm(tilt);
                let id = prop_id(KSPROPERTY_CAMERACONTROL_PANTILT.0);
                match ks_set_pair(ks, id, pan_v, tilt_v) {
                    Ok(()) => {
                        last_commanded::set(device_name, device_index, CameraControl_Pan.0, pan_v);
                        last_commanded::set(
                            device_name,
                            device_index,
                            CameraControl_Tilt.0,
                            tilt_v,
                        );
                        return Ok(());
                    }
                    Err(e) => {
                        tracing::debug!(error = %e, "uvc combined absolute preset failed");
                        dev.absolute_ok.set(false);
                        if !dev.relative_ok.get() || dev.force_separate.get() {
                            announce_mode(&dev.logged_mode, PanTiltMode::Separate);
                        }
                    }
                }
            }
        }
        if let Some(r) = dev.caps.pan {
            set_absolute(
                &dev.ctrl,
                device_name,
                device_index,
                CameraControl_Pan.0,
                r.denorm(pan),
            )?;
        }
        if let Some(r) = dev.caps.tilt {
            set_absolute(
                &dev.ctrl,
                device_name,
                device_index,
                CameraControl_Tilt.0,
                r.denorm(tilt),
            )?;
        }
        if dev.caps.pan.is_none() && dev.caps.tilt.is_none() {
            return Err(AppError::Internal(
                "UVC pan/tilt absolute not supported".into(),
            ));
        }
        Ok(())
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
                    adjust_pan_tilt(dev, device_name, device_index, *pan, *tilt, *speed)?;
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
                    set_pan_tilt_absolute(dev, device_name, device_index, *pan, *tilt)?;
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

    /// Every idle stop ends the press, including the ones that return before
    /// the device is opened. The flag lives on the open session; a closed
    /// session starts the next press clear.
    fn end_press_on_idle(session: &CachedSession<OpenDevice>, op: &DeviceOp) {
        if !is_idle_stop(op) {
            return;
        }
        if let Some(dev) = session.inner.as_ref() {
            dev.motion_press_open
                .set(press_open_after_command(dev.motion_press_open.get(), true));
        }
    }

    fn run_once(
        session: &RefCell<CachedSession<OpenDevice>>,
        speed_latched: &Cell<bool>,
        device_name: &str,
        device_index: u32,
        op: &DeviceOp,
    ) -> TransportResult<DeviceOut> {
        let mut session = session.borrow_mut();
        let started = Instant::now();
        let cached = session.is_open();
        // Combined absolute never latches, so this stop is often skipped.
        // The press flag still has to drop or the next move keeps the old window.
        end_press_on_idle(&session, op);
        // Nothing latched: do not open, and do not write KS on the debounce.
        // Latched, including after the session was dropped: reopen and stop.
        if is_idle_stop(op) && idle_stop_plan(cached, speed_latched.get()) == IdleStopPlan::Noop {
            return Ok(DeviceOut::Unit);
        }
        // `open` runs only when the session is empty, including the one reopen
        // after a cached handle fails. The call then sees that fresh device.
        let opened = Cell::new(false);
        let mut open = || {
            opened.set(true);
            open_session(device_name, device_index)
        };
        let mut call = |dev: &OpenDevice| {
            let fresh = opened.replace(false);
            if restore_latch_on_fresh(speed_latched.get(), fresh)
                || (is_idle_stop(op) && speed_latched.get())
            {
                // A fresh session does not remember the speed that was in flight
                // when the previous handle was dropped. Restoring it lets a
                // preset recall cancel that speed before the absolute move.
                dev.relative_speed_active.set(true);
            }
            let result = exec_op(dev, device_name, device_index, op);
            if result.is_ok() {
                speed_latched.set(worker_latch_after_success(
                    speed_latched.get(),
                    dev.relative_speed_active.get(),
                    latch_commit_for(op),
                ));
            }
            result
        };
        let result = call_cached_reopen_once(&mut session, &mut open, &mut call);
        // Idle debounce reaches the worker with (0, 0). An open failure there
        // must not advance the link-dead streak.
        let result = if result.is_err() && is_idle_stop(op) {
            Ok(DeviceOut::Unit)
        } else {
            result
        };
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
        speed_latched: &Cell<bool>,
        req: &WorkerReq,
    ) -> TransportResult<DeviceOut> {
        let name = req.device_name.as_str();
        let index = req.device_index;
        let op = &req.op;
        if is_idle_stop(op) {
            {
                let guard = session.borrow();
                end_press_on_idle(&guard, op);
            }
            let session_open = session.borrow().is_open();
            if idle_stop_plan(session_open, speed_latched.get()) == IdleStopPlan::Noop {
                return Ok(DeviceOut::Unit);
            }
        }
        // Same gate as before: fast path, then yield video and retry once on busy.
        crate::video::uvc_device_gate::with_control_access(
            name,
            index,
            || run_once(session, speed_latched, name, index, op),
            || run_once(session, speed_latched, name, index, op),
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
                    let reply = if is_idle_stop(&req.op) {
                        Ok(DeviceOut::Unit)
                    } else {
                        Err(AppError::Internal(message.clone()))
                    };
                    let _ = req.reply.send(reply);
                }
                return;
            }
        };
        let session = RefCell::new(CachedSession::<OpenDevice>::new());
        // Survives a dropped session so a release can still cancel the speed.
        let speed_latched = Cell::new(false);
        while let Ok(req) = rx.recv() {
            let result = serve(&session, &speed_latched, &req);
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
        // Same rule as the Windows worker: an idle stop is not a dead link.
        if is_idle_stop(op) {
            let _ = (device_name, device_index);
            return Ok(DeviceOut::Unit);
        }
        // Same drop-on-error session policy as Windows, with nothing to open.
        // A failed first open is not retried, so this returns the stub error once.
        let mut session = CachedSession::<()>::new();
        let mut open = || -> Result<(), AppError> {
            Err(AppError::Internal(
                "UVC PTZ control is only supported on Windows in this build".into(),
            ))
        };
        let mut call = |_: &()| -> TransportResult<DeviceOut> {
            // Open fails first, so this does not run. It keeps every command
            // field live on this build. The Windows STA thread is the one that
            // executes them. Combined-mode helpers are `cfg(any(windows, test))`.
            let _built = match op {
                DeviceOp::Probe => DeviceOut::Text(format!("{device_name}#{device_index}")),
                DeviceOp::AdjustPanTilt { pan, tilt, speed } => {
                    let _ = (pan, tilt, speed);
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
            let _ = _built;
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

    fn push_u32(buf: &mut Vec<u8>, value: u32) {
        buf.extend_from_slice(&value.to_le_bytes());
    }

    fn push_i32(buf: &mut Vec<u8>, value: i32) {
        buf.extend_from_slice(&value.to_le_bytes());
    }

    /// Stepped pan then a plain tilt range, with `DescriptionSize` set to the
    /// whole blob so the parser must not treat that size as the member offset.
    #[test]
    fn basic_support_parses_pan_and_tilt_ranges() {
        let mut buf = Vec::new();
        push_u32(&mut buf, KS_SUPPORT_SET | 1);
        push_u32(&mut buf, 0);
        buf.extend_from_slice(&[0u8; 24]);
        push_u32(&mut buf, 2);
        push_u32(&mut buf, 0);
        assert_eq!(buf.len(), 40);
        push_u32(&mut buf, KS_MEMBER_STEPPED);
        push_u32(&mut buf, 16);
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 0);
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 0);
        push_i32(&mut buf, -10);
        push_i32(&mut buf, 10);
        push_u32(&mut buf, KS_MEMBER_RANGES);
        push_u32(&mut buf, 8);
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 0);
        push_i32(&mut buf, 1);
        push_i32(&mut buf, 8);
        let total = u32::try_from(buf.len()).unwrap();
        buf[4..8].copy_from_slice(&total.to_le_bytes());

        assert!(basic_support_can_set(&buf));
        assert_eq!(
            speed_ranges_from_basic_support(&buf),
            Some((
                SpeedRange { min: -10, max: 10 },
                SpeedRange { min: 1, max: 8 },
            ))
        );
    }

    #[test]
    fn basic_support_one_list_covers_both_axes_and_get_only_is_not_set() {
        let mut buf = Vec::new();
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 40);
        buf.extend_from_slice(&[0u8; 24]);
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 0);
        push_u32(&mut buf, KS_MEMBER_RANGES);
        push_u32(&mut buf, 8);
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 0);
        push_i32(&mut buf, -5);
        push_i32(&mut buf, 5);

        assert!(!basic_support_can_set(&buf));
        assert_eq!(
            speed_ranges_from_basic_support(&buf),
            Some((SpeedRange { min: -5, max: 5 }, SpeedRange { min: -5, max: 5 }))
        );
        assert!(!basic_support_can_set(&[0, 0, 0, 0]));
        assert_eq!(speed_ranges_from_basic_support(&[0u8; 8]), None);
    }

    #[test]
    fn combined_relative_stop_is_zero_zero() {
        let signed = SpeedRange { min: -20, max: 20 };
        let unsigned = SpeedRange { min: 1, max: 10 };
        assert_eq!(
            combined_relative_axes(0.0, 0.0, 1.0, signed, unsigned),
            (0, 0)
        );
        assert_eq!(
            combined_relative_axes(0.009, -0.009, 1.0, signed, signed),
            (0, 0)
        );
        assert_eq!(
            combined_relative_axes(1.0, -1.0, 0.0, unsigned, unsigned),
            (0, 0)
        );
    }

    #[test]
    fn combined_relative_maps_speed_into_device_range() {
        let signed = SpeedRange { min: -10, max: 10 };
        assert_eq!(
            combined_relative_axes(1.0, -1.0, 1.0, signed, signed),
            (10, -10)
        );
        assert_eq!(
            combined_relative_axes(1.0, -0.5, 0.5, signed, signed),
            (5, -3)
        );
        let unsigned = SpeedRange { min: 1, max: 10 };
        let (pan, tilt) = combined_relative_axes(1.0, -1.0, 1.0, unsigned, unsigned);
        assert_eq!((pan, tilt), (10, -10));
        let (pan, tilt) = combined_relative_axes(1.0, -1.0, 0.5, unsigned, unsigned);
        assert_eq!(pan, -tilt);
        assert!((1..=10).contains(&pan), "{pan}");
    }

    #[test]
    fn move_mode_prefers_relative_then_absolute_then_separate() {
        assert_eq!(
            select_move_mode(true, true, false),
            PanTiltMode::CombinedRelative
        );
        assert_eq!(
            select_move_mode(false, true, false),
            PanTiltMode::CombinedAbsolute
        );
        assert_eq!(select_move_mode(false, false, false), PanTiltMode::Separate);
        // A failed combined SET stays on today's separate Pan/Tilt path.
        assert_eq!(select_move_mode(true, true, true), PanTiltMode::Separate);
        assert_eq!(PanTiltMode::CombinedRelative.as_log(), "combined_relative");
        assert_eq!(PanTiltMode::CombinedAbsolute.as_log(), "combined_absolute");
        assert_eq!(PanTiltMode::Separate.as_log(), "separate");
    }

    #[test]
    fn unsigned_range_keeps_a_tiny_stick_off_zero() {
        let range = SpeedRange { min: 0, max: 10 };
        assert_eq!(map_axis_speed(-0.02, 1.0, range), -1);
        assert_eq!(map_axis_speed(0.02, 1.0, range), 1);
        assert_eq!(map_axis_speed(0.0, 1.0, range), 0);
        assert_eq!(map_axis_speed(-1.0, 1.0, range), -10);
        assert_eq!(map_axis_speed(1.0, 1.0, range), 10);
        let ranged = SpeedRange { min: 2, max: 8 };
        assert_eq!(map_axis_speed(-0.02, 1.0, ranged), -2);
        assert_eq!(map_axis_speed(-1.0, 1.0, ranged), -8);
    }

    #[test]
    fn latched_relative_speed_cancels_on_fallback_and_on_stop() {
        assert_eq!(
            relative_stop_action(true, false, true),
            RelativeStop::Cancel,
            "a failed move must cancel a latched speed"
        );
        assert_eq!(
            relative_stop_action(true, true, false),
            RelativeStop::Cancel,
            "a later stop must cancel a speed the separate path would ignore"
        );
        assert_eq!(
            relative_stop_action(true, true, true),
            RelativeStop::None,
            "the failed call was already (0, 0)"
        );
        assert_eq!(relative_stop_action(false, true, true), RelativeStop::None);
        assert_eq!(relative_stop_action(false, false, true), RelativeStop::None);
        assert_eq!(relative_stop_action(true, false, false), RelativeStop::None);
    }

    #[test]
    fn no_move_verdict_stops_relative_and_keeps_absolute() {
        let relative = no_move_effect(true);
        assert!(relative.cancel_speed);
        assert!(relative.clear_relative);
        assert!(!relative.clear_absolute);
        let absolute = no_move_effect(false);
        assert!(!absolute.cancel_speed);
        assert!(!absolute.clear_relative);
        assert!(absolute.clear_absolute);
    }

    fn sample(baseline: i32, command: i32, min: i32, max: i32) -> MotionAxis {
        MotionAxis {
            baseline,
            command,
            min,
            max,
        }
    }

    #[test]
    fn motion_check_defers_min_speed_and_skips_a_limit() {
        let window = motion_window();
        let early = Duration::from_millis(400);
        let pan = sample(0, 5, -100, 100);
        let tilt = sample(0, 0, -50, 50);
        assert_eq!(motion_gate(early, pan, tilt), MotionGate::Defer);
        assert_eq!(motion_gate(window, pan, tilt), MotionGate::Ready);
        // Slowest nonzero speed is not evidence, even after the window.
        assert_eq!(
            motion_gate(window, sample(0, 1, -100, 100), sample(0, -1, -50, 50)),
            MotionGate::Defer
        );
        // Already on the commanded stop.
        assert_eq!(
            motion_gate(window, sample(100, 5, -100, 100), sample(-50, -4, -50, 50)),
            MotionGate::Skip
        );
        // One axis is free, so the free axis can still be judged.
        assert_eq!(
            motion_gate(window, sample(100, 5, -100, 100), sample(0, -4, -50, 50)),
            MotionGate::Ready
        );
        // Sub-step: one count is motion. No change is not.
        assert!(motion_moved(pan, tilt, (1, 0)));
        assert!(!motion_moved(pan, tilt, (0, 0)));
        // The axis parked on its stop does not count; the free axis does.
        let blocked = sample(100, 5, -100, 100);
        let free = sample(0, -4, -50, 50);
        assert!(!motion_moved(blocked, free, (100, 0)));
        assert!(motion_moved(blocked, free, (100, -1)));
    }

    #[test]
    fn idle_stop_does_not_open_or_write_when_nothing_is_latched() {
        assert_eq!(idle_stop_plan(false, false), IdleStopPlan::Noop);
        assert_eq!(idle_stop_plan(true, false), IdleStopPlan::Noop);
    }

    #[test]
    fn stop_after_session_drops_while_latched_sends_stop() {
        // The session is gone. The worker flag is still set, so the stop
        // reopens the device and sends (0, 0).
        assert_eq!(idle_stop_plan(false, true), IdleStopPlan::SendStop);
        assert_eq!(idle_stop_plan(true, true), IdleStopPlan::SendStop);
    }

    #[test]
    fn idle_stop_clears_the_press_even_when_the_device_is_skipped() {
        assert!(!press_open_after_command(true, true));
        assert!(press_open_after_command(true, false));
        assert!(!press_open_after_command(false, true));
    }

    #[test]
    fn fresh_session_restores_latch_and_other_calls_do_not_wipe_it() {
        assert!(restore_latch_on_fresh(true, true));
        assert!(!restore_latch_on_fresh(true, false));
        assert!(!restore_latch_on_fresh(false, true));
        let pose = latch_commit_for(&DeviceOp::GetPose);
        assert_eq!(pose, LatchCommit::KeepWorker);
        assert!(worker_latch_after_success(true, false, pose));
        assert_eq!(latch_commit_for(&DeviceOp::Probe), LatchCommit::KeepWorker);
        assert_eq!(
            latch_commit_for(&DeviceOp::AdjustZoom {
                zoom: 0.2,
                speed: 1.0
            }),
            LatchCommit::KeepWorker
        );
        let preset = latch_commit_for(&DeviceOp::SetPanTilt {
            pan: 0.0,
            tilt: 0.0,
        });
        assert_eq!(preset, LatchCommit::FollowSession);
        assert!(!worker_latch_after_success(true, false, preset));
        let stop = latch_commit_for(&DeviceOp::AdjustPanTilt {
            pan: 0.0,
            tilt: 0.0,
            speed: 0.0,
        });
        assert!(!worker_latch_after_success(true, false, stop));
        let moving = latch_commit_for(&DeviceOp::AdjustPanTilt {
            pan: 1.0,
            tilt: 0.0,
            speed: 1.0,
        });
        assert!(worker_latch_after_success(false, true, moving));
    }

    #[test]
    fn new_press_resets_an_unresolved_motion_check() {
        assert_eq!(
            motion_watch_step(false, false, true),
            MotionWatchStep::Reset
        );
        assert_eq!(
            motion_watch_step(false, true, true),
            MotionWatchStep::Continue
        );
        assert_eq!(motion_watch_step(false, true, false), MotionWatchStep::Hold);
        assert_eq!(motion_watch_step(true, false, true), MotionWatchStep::Hold);
    }

    #[test]
    fn ks_probe_line_keeps_the_hresult_and_the_range() {
        let mut buf = Vec::new();
        push_u32(&mut buf, KS_SUPPORT_SET | 1);
        push_u32(&mut buf, 0);
        buf.extend_from_slice(&[0u8; 24]);
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 0);
        push_u32(&mut buf, KS_MEMBER_STEPPED);
        push_u32(&mut buf, 16);
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 0);
        push_u32(&mut buf, 1);
        push_u32(&mut buf, 0);
        push_i32(&mut buf, -10);
        push_i32(&mut buf, 10);

        let (access, ranges) = ks_probe_details(&buf);
        let values = [0, 0];
        assert_eq!(
            format_ks_probe_line(&KsProbeLine {
                id: 17,
                hr: 0,
                bytes: 72,
                access,
                ranges: &ranges,
                get_hr: Some(0),
                values: &values,
            }),
            "uvc ks probe id=17 hr=0x00000000 bytes=72 access=0x00000003 range=-10..10 1 default=0,0"
        );
        assert_eq!(
            format_ks_probe_line(&KsProbeLine {
                id: 17,
                hr: 0x80004001_u32 as i32,
                bytes: 0,
                access: None,
                ranges: &[],
                get_hr: None,
                values: &[],
            }),
            "uvc ks probe id=17 hr=0x80004001 bytes=0 access=- range=- default=-"
        );
        let plain = [KsProbeRange {
            min: 1,
            max: 8,
            step: None,
        }];
        assert_eq!(
            format_ks_probe_line(&KsProbeLine {
                id: 10,
                hr: 0,
                bytes: 40,
                access: Some(1),
                ranges: &plain,
                get_hr: Some(0x80070057_u32 as i32),
                values: &[],
            }),
            "uvc ks probe id=10 hr=0x00000000 bytes=40 access=0x00000001 range=1..8 default=- get=0x80070057"
        );
    }

    #[test]
    fn oversized_basicsupport_is_asked_again() {
        assert_eq!(larger_probe_buffer(512, 512, 4096), None);
        assert_eq!(larger_probe_buffer(800, 512, 4096), Some(800));
        assert_eq!(larger_probe_buffer(u32::MAX, 512, 4096), Some(4096));
        assert_eq!(larger_probe_buffer(0, 512, 4096), None);
    }

    #[tokio::test]
    async fn idle_stop_is_not_an_open_error() {
        let t = UvcControlTransport::new("none", 0);
        t.send_pan_tilt_relative(0.0, 0.0, 0.0).await.unwrap();
    }
}
