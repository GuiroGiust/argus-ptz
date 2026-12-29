//! VISCA command byte builders.
//!
//! Produces raw VISCA byte sequences (starting with `0x81`, ending with `0xFF`)
//! suitable for both UDP (with payload framing) and Serial transports.
//!
//! ## Speed Ranges (VISCA Spec)
//! - Pan speed: `0x01` – `0x18` (1–24)
//! - Tilt speed: `0x01` – `0x14` (1–20)
//! - Zoom speed: `0x00` – `0x07` (0–7)
//!
//! ## Direction Nibbles (Pan/Tilt Drive)
//! Low nibble of direction byte:
//! - Pan: `1` = left, `2` = right, `3` = stop
//! - Tilt: `1` = up, `2` = down, `3` = stop

/// Scale a [0, 1] speed factor to a VISCA pan speed byte [1, 24].
fn scale_pan_speed(speed: f64) -> u8 {
    let speed = speed.clamp(0.0, 1.0);
    if speed < 0.01 {
        1
    } else {
        let scaled = (speed * 23.0 + 1.0).round() as u8;
        scaled.clamp(1, 24)
    }
}

/// Scale a [0, 1] speed factor to a VISCA tilt speed byte [1, 20].
fn scale_tilt_speed(speed: f64) -> u8 {
    let speed = speed.clamp(0.0, 1.0);
    if speed < 0.01 {
        1
    } else {
        let scaled = (speed * 19.0 + 1.0).round() as u8;
        scaled.clamp(1, 20)
    }
}

/// Scale a [0, 1] speed factor to a VISCA zoom speed byte [0, 7].
fn scale_zoom_speed(speed: f64) -> u8 {
    let speed = speed.clamp(0.0, 1.0);
    (speed * 7.0).round() as u8
}

/// Derive pan direction nibble from normalised value.
/// pan > 0 → right, pan < 0 → left, near-zero → stop.
fn pan_direction(pan: f64) -> u8 {
    if pan > 0.01 {
        2
    } else if pan < -0.01 {
        1
    } else {
        3
    }
}

/// Derive tilt direction nibble from normalised value.
/// tilt > 0 → up, tilt < 0 → down, near-zero → stop.
fn tilt_direction(tilt: f64) -> u8 {
    if tilt > 0.01 {
        1
    } else if tilt < -0.01 {
        2
    } else {
        3
    }
}

/// Build a Pan/Tilt Drive command.
///
/// `pan`/`tilt`: normalised [-1, 1] (direction + magnitude).
/// `pan_speed`/`tilt_speed`: base speed factors [0, 1].
///
/// Returns `81 01 06 01 VV WW PD TD FF`
pub fn build_pan_tilt_drive(pan: f64, tilt: f64, pan_speed: f64, tilt_speed: f64) -> Vec<u8> {
    let v = scale_pan_speed(pan_speed);
    let w = scale_tilt_speed(tilt_speed);
    let pd = pan_direction(pan);
    let td = tilt_direction(tilt);
    vec![0x81, 0x01, 0x06, 0x01, v, w, pd, td, 0xFF]
}

/// Build a Pan/Tilt stop command.
///
/// Returns `81 01 06 01 00 00 03 03 FF`
pub fn build_pan_tilt_stop() -> Vec<u8> {
    vec![0x81, 0x01, 0x06, 0x01, 0x00, 0x00, 0x03, 0x03, 0xFF]
}

/// Build an absolute Pan/Tilt position command.
///
/// Pan and tilt are in VISCA position units (camera-dependent scaling).
/// Each axis is encoded as four nibbles, highest first (two's complement if negative).
///
/// Returns `81 01 06 02 VV WW 0p 0p 0p 0p 0t 0t 0t 0t FF`
pub fn build_pan_tilt_absolute(pan_position: u32, tilt_position: u32, speed: f64) -> Vec<u8> {
    let v = scale_pan_speed(speed);
    let w = scale_tilt_speed(speed);
    let mut cmd = vec![0x81, 0x01, 0x06, 0x02, v, w];
    for position in [pan_position, tilt_position] {
        cmd.extend([12, 8, 4, 0].map(|shift| ((position >> shift) & 0x0F) as u8));
    }
    cmd.push(0xFF);
    cmd
}

/// Build a Zoom Tele command.
///
/// `speed`: factor [0, 1] → VISCA zoom speed [0, 7].
///
/// Returns `81 01 04 07 2p FF`
pub fn build_zoom_tele(speed: f64) -> Vec<u8> {
    let p = scale_zoom_speed(speed);
    vec![0x81, 0x01, 0x04, 0x07, 0x20 | p, 0xFF]
}

/// Build a Zoom Wide command.
///
/// `speed`: factor [0, 1] → VISCA zoom speed [0, 7].
///
/// Returns `81 01 04 07 3p FF`
pub fn build_zoom_wide(speed: f64) -> Vec<u8> {
    let p = scale_zoom_speed(speed);
    vec![0x81, 0x01, 0x04, 0x07, 0x30 | p, 0xFF]
}

/// Build a Zoom Stop command.
///
/// Returns `81 01 04 07 00 FF`
pub fn build_zoom_stop() -> Vec<u8> {
    vec![0x81, 0x01, 0x04, 0x07, 0x00, 0xFF]
}

/// Build a Preset Save command.
///
/// `preset_number`: 0–255 (VISCA range 0–5 typically supported; higher may be ignored).
///
/// Returns `81 01 04 3F 01 pp FF`
#[cfg(test)]
pub fn build_preset_save(preset_number: u8) -> Vec<u8> {
    vec![0x81, 0x01, 0x04, 0x3F, 0x01, preset_number, 0xFF]
}

/// Build a Preset Recall command.
///
/// `preset_number`: 0–255.
///
/// Returns `81 01 04 3F 02 pp FF`
#[cfg(test)]
pub fn build_preset_recall(preset_number: u8) -> Vec<u8> {
    vec![0x81, 0x01, 0x04, 0x3F, 0x02, preset_number, 0xFF]
}

/// Build a Preset Clear command.
///
/// `preset_number`: 0–255.
///
/// Returns `81 01 04 3F 03 pp FF`
#[cfg(test)]
pub fn build_preset_clear(preset_number: u8) -> Vec<u8> {
    vec![0x81, 0x01, 0x04, 0x3F, 0x03, preset_number, 0xFF]
}

/// Pan/Tilt position inquiry.
///
/// Returns `81 09 06 12 FF`
pub fn build_pan_tilt_position_inq() -> Vec<u8> {
    vec![0x81, 0x09, 0x06, 0x12, 0xFF]
}

/// Zoom position inquiry.
///
/// Returns `81 09 04 47 FF`
pub fn build_zoom_position_inq() -> Vec<u8> {
    vec![0x81, 0x09, 0x04, 0x47, 0xFF]
}

/// Decode VISCA 4-nibble big-endian u16 (`0p 0q 0r 0s`).
pub fn decode_visca_u16_nibbles(b: &[u8]) -> Option<u16> {
    if b.len() < 4 {
        return None;
    }
    Some(
        ((b[0] & 0x0F) as u16) << 12
            | ((b[1] & 0x0F) as u16) << 8
            | ((b[2] & 0x0F) as u16) << 4
            | ((b[3] & 0x0F) as u16),
    )
}

pub const VISCA_PAN_LIMIT: i16 = 0x0990;
pub const VISCA_TILT_LIMIT: i16 = 0x0510;

/// Convert normalized pan/tilt to signed VISCA positions (home at 0), stored as 16-bit bits.
pub fn visca_norm_to_raw(pan: f64, tilt: f64) -> (u32, u32) {
    let pan = (pan.clamp(-1.0, 1.0) * f64::from(VISCA_PAN_LIMIT)).round() as i16;
    let tilt = (-tilt.clamp(-1.0, 1.0) * f64::from(VISCA_TILT_LIMIT)).round() as i16;
    (pan as u16 as u32, tilt as u16 as u32)
}

/// Map raw VISCA pan position to normalized [-1, 1].
pub fn visca_raw_pan_to_norm(raw: u16) -> f64 {
    (f64::from(raw as i16) / f64::from(VISCA_PAN_LIMIT)).clamp(-1.0, 1.0)
}

/// Map raw VISCA tilt position to normalized [-1, 1] (inverts the encoded tilt).
pub fn visca_raw_tilt_to_norm(raw: u16) -> f64 {
    (-f64::from(raw as i16) / f64::from(VISCA_TILT_LIMIT)).clamp(-1.0, 1.0)
}

/// Map raw VISCA zoom (0…0x4000 typical optical) to [0, 1].
pub fn visca_raw_zoom_to_norm(raw: u16) -> f64 {
    (raw as f64 / 0x4000 as f64).clamp(0.0, 1.0)
}

/// Parse pan/tilt inquiry completion: `9x 50 0w… 0z… FF` (11 bytes min).
pub fn parse_pan_tilt_position_reply(raw: &[u8]) -> Option<(f64, f64)> {
    let body = strip_visca_reply_prefix(raw)?;
    // Expect 50 + 8 nibble bytes + FF → at least 10 after address byte stripped
    // body starts at category: 0x50, pan4, tilt4, 0xFF
    if body.len() < 10 || body[0] != 0x50 {
        return None;
    }
    let pan = decode_visca_u16_nibbles(&body[1..5])?;
    let tilt = decode_visca_u16_nibbles(&body[5..9])?;
    Some((visca_raw_pan_to_norm(pan), visca_raw_tilt_to_norm(tilt)))
}

/// Parse zoom inquiry completion: `9x 50 0p 0q 0r 0s FF`.
pub fn parse_zoom_position_reply(raw: &[u8]) -> Option<f64> {
    let body = strip_visca_reply_prefix(raw)?;
    if body.len() < 6 || body[0] != 0x50 {
        return None;
    }
    let z = decode_visca_u16_nibbles(&body[1..5])?;
    Some(visca_raw_zoom_to_norm(z))
}

/// Drop leading address byte (`9x`) if present; accept bare `50 …` payloads.
fn strip_visca_reply_prefix(raw: &[u8]) -> Option<&[u8]> {
    if raw.is_empty() {
        return None;
    }
    // Full reply: 90 50 …
    if raw[0] & 0xF0 == 0x90 {
        return Some(&raw[1..]);
    }
    // Already body
    if raw[0] == 0x50 {
        return Some(raw);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── Speed Scaling ──

    #[test]
    fn test_scale_pan_speed_zero() {
        assert_eq!(scale_pan_speed(0.0), 1);
    }

    #[test]
    fn test_scale_pan_speed_max() {
        assert_eq!(scale_pan_speed(1.0), 24);
    }

    #[test]
    fn test_scale_pan_speed_half() {
        let s = scale_pan_speed(0.5);
        assert!((1..=24).contains(&s));
    }

    #[test]
    fn test_scale_tilt_speed_zero() {
        assert_eq!(scale_tilt_speed(0.0), 1);
    }

    #[test]
    fn test_scale_tilt_speed_max() {
        assert_eq!(scale_tilt_speed(1.0), 20);
    }

    #[test]
    fn test_scale_zoom_speed_zero() {
        assert_eq!(scale_zoom_speed(0.0), 0);
    }

    #[test]
    fn test_scale_zoom_speed_max() {
        assert_eq!(scale_zoom_speed(1.0), 7);
    }

    #[test]
    fn test_scale_zoom_speed_half() {
        assert_eq!(scale_zoom_speed(0.5), 4);
    }

    // ── Direction ──

    #[test]
    fn test_pan_direction_left() {
        assert_eq!(pan_direction(-1.0), 1);
    }

    #[test]
    fn test_pan_direction_right() {
        assert_eq!(pan_direction(1.0), 2);
    }

    #[test]
    fn test_pan_direction_stop() {
        assert_eq!(pan_direction(0.0), 3);
    }

    #[test]
    fn test_tilt_direction_up() {
        assert_eq!(tilt_direction(1.0), 1);
    }

    #[test]
    fn test_tilt_direction_down() {
        assert_eq!(tilt_direction(-1.0), 2);
    }

    #[test]
    fn test_tilt_direction_stop() {
        assert_eq!(tilt_direction(0.0), 3);
    }

    // ── Pan/Tilt Drive ──

    #[test]
    fn test_pan_tilt_drive_right_up() {
        let cmd = build_pan_tilt_drive(1.0, 1.0, 0.5, 0.5);
        // 81 01 06 01 VV WW 02 01 FF
        assert_eq!(cmd[0], 0x81);
        assert_eq!(cmd[1], 0x01);
        assert_eq!(cmd[2], 0x06);
        assert_eq!(cmd[3], 0x01);
        assert_eq!(cmd[6], 0x02); // pan right
        assert_eq!(cmd[7], 0x01); // tilt up
        assert_eq!(cmd[8], 0xFF); // terminator
        assert_eq!(cmd.len(), 9);
    }

    #[test]
    fn test_pan_tilt_drive_left_down() {
        let cmd = build_pan_tilt_drive(-1.0, -1.0, 1.0, 1.0);
        assert_eq!(cmd[6], 0x01); // pan left
        assert_eq!(cmd[7], 0x02); // tilt down
    }

    #[test]
    fn test_pan_tilt_drive_zero_input_sends_stop_direction() {
        let cmd = build_pan_tilt_drive(0.0, 0.0, 0.5, 0.5);
        assert_eq!(cmd[6], 0x03); // pan stop
        assert_eq!(cmd[7], 0x03); // tilt stop
    }

    #[test]
    fn test_pan_tilt_drive_speeds_are_within_bounds() {
        let cmd = build_pan_tilt_drive(1.0, 1.0, 1.0, 1.0);
        assert!(cmd[4] >= 1 && cmd[4] <= 24); // pan speed
        assert!(cmd[5] >= 1 && cmd[5] <= 20); // tilt speed
    }

    #[test]
    fn test_pan_tilt_stop() {
        let cmd = build_pan_tilt_stop();
        assert_eq!(
            cmd,
            vec![0x81, 0x01, 0x06, 0x01, 0x00, 0x00, 0x03, 0x03, 0xFF]
        );
    }

    // ── Pan/Tilt Absolute ──

    #[test]
    fn test_pan_tilt_absolute() {
        let cmd = build_pan_tilt_absolute(0x1234, 0x5678, 0.5);
        // 81 01 06 02 VV WW 01 02 03 04 05 06 07 08 FF
        assert_eq!(cmd[0], 0x81);
        assert_eq!(cmd[3], 0x02); // absolute type
        assert_eq!(cmd[6..14], [0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08]);
        assert_eq!(cmd[14], 0xFF);
    }

    #[test]
    fn test_inquiry_builders() {
        assert_eq!(
            build_pan_tilt_position_inq(),
            vec![0x81, 0x09, 0x06, 0x12, 0xFF]
        );
        assert_eq!(
            build_zoom_position_inq(),
            vec![0x81, 0x09, 0x04, 0x47, 0xFF]
        );
    }

    #[test]
    fn test_parse_pan_tilt_position_reply() {
        // pan = 0x8000, tilt = 0x8000
        let raw = vec![
            0x90, 0x50, 0x08, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0xFF,
        ];
        let (pan, tilt) = parse_pan_tilt_position_reply(&raw).expect("parse");
        assert!((pan - visca_raw_pan_to_norm(0x8000)).abs() < 1e-9);
        assert!((tilt - visca_raw_tilt_to_norm(0x8000)).abs() < 1e-9);
    }

    #[test]
    fn test_parse_zoom_position_reply() {
        // zoom = 0x2000 → 0.5 of 0x4000
        let raw = vec![0x90, 0x50, 0x02, 0x00, 0x00, 0x00, 0xFF];
        let z = parse_zoom_position_reply(&raw).expect("parse");
        assert!((z - 0.5).abs() < 1e-9);
    }

    #[test]
    fn test_decode_nibbles() {
        assert_eq!(
            decode_visca_u16_nibbles(&[0x01, 0x02, 0x03, 0x04]),
            Some(0x1234)
        );
    }

    #[test]
    fn test_pan_tilt_absolute_zero_position() {
        let cmd = build_pan_tilt_absolute(0, 0, 0.5);
        assert_eq!(cmd.len(), 15);
        assert_eq!(cmd[6..14], [0x00; 8]);
        assert_eq!(cmd[14], 0xFF);
    }

    #[test]
    fn visca_absolute_position_is_encoded_as_four_nibbles_per_axis() {
        let cmd = build_pan_tilt_absolute(0x1234, 0xF567, 0.5);
        assert_eq!(
            cmd,
            [
                0x81, 0x01, 0x06, 0x02, 0x0D, 0x0B, 0x01, 0x02, 0x03, 0x04, 0x0F, 0x05, 0x06,
                0x07, 0xFF
            ]
        );
        let negative = build_pan_tilt_absolute((-1i32) as u32, (-0x0A99i32) as u32, 0.5);
        assert_eq!(
            negative[6..14],
            [0x0F, 0x0F, 0x0F, 0x0F, 0x0F, 0x05, 0x06, 0x07]
        );
    }

    #[test]
    fn visca_absolute_center_round_trips_through_position_reply_parser() {
        let (pan, tilt) = visca_norm_to_raw(0.0, 0.0);
        assert_eq!((pan, tilt), (0x0000, 0x0000));
        let cmd = build_pan_tilt_absolute(pan, tilt, 0.5);
        let mut reply = vec![0x90, 0x50];
        reply.extend_from_slice(&cmd[6..]);
        assert_eq!(parse_pan_tilt_position_reply(&reply), Some((0.0, 0.0)));
    }

    #[test]
    fn visca_absolute_limits_use_signed_position_range() {
        assert_eq!(visca_norm_to_raw(1.0, 1.0), (0x0990, 0xFAF0));
        assert_eq!(visca_norm_to_raw(-1.0, -1.0), (0xF670, 0x0510));
        assert_eq!(visca_norm_to_raw(2.0, -2.0), (0x0990, 0x0510));

        let reply = [
            0x90, 0x50, 0x0F, 0x06, 0x07, 0x00, 0x0F, 0x0A, 0x0F, 0x00, 0xFF,
        ];
        assert_eq!(parse_pan_tilt_position_reply(&reply), Some((-1.0, 1.0)));
        assert_eq!(visca_raw_pan_to_norm(0x7FFF), 1.0);
        assert_eq!(visca_raw_tilt_to_norm(0x7FFF), -1.0);

        let positive = [0x90, 0x50, 0x00, 0x09, 0x09, 0x00, 0x00, 0x05, 0x01, 0x00, 0xFF];
        assert_eq!(
            parse_pan_tilt_position_reply(&positive).unwrap(),
            (1.0, -1.0)
        );
    }

    // ── Zoom ──

    #[test]
    fn test_zoom_tele() {
        let cmd = build_zoom_tele(0.5);
        assert_eq!(cmd[0], 0x81);
        assert_eq!(cmd[4], 0x20 | 4); // 0x24 for speed 4
        assert_eq!(cmd[5], 0xFF);
    }

    #[test]
    fn test_zoom_tele_max_speed() {
        let cmd = build_zoom_tele(1.0);
        assert_eq!(cmd[4], 0x27); // 0x20 | 7
    }

    #[test]
    fn test_zoom_tele_min_speed() {
        let cmd = build_zoom_tele(0.0);
        assert_eq!(cmd[4], 0x20); // 0x20 | 0
    }

    #[test]
    fn test_zoom_wide() {
        let cmd = build_zoom_wide(0.5);
        assert_eq!(cmd[0], 0x81);
        assert_eq!(cmd[4], 0x30 | 4); // 0x34 for speed 4
        assert_eq!(cmd[5], 0xFF);
    }

    #[test]
    fn test_zoom_wide_max_speed() {
        let cmd = build_zoom_wide(1.0);
        assert_eq!(cmd[4], 0x37);
    }

    #[test]
    fn test_zoom_stop() {
        let cmd = build_zoom_stop();
        assert_eq!(cmd, vec![0x81, 0x01, 0x04, 0x07, 0x00, 0xFF]);
    }

    // ── Presets ──

    #[test]
    fn test_preset_save() {
        let cmd = build_preset_save(5);
        assert_eq!(cmd, vec![0x81, 0x01, 0x04, 0x3F, 0x01, 0x05, 0xFF]);
    }

    #[test]
    fn test_preset_save_zero() {
        let cmd = build_preset_save(0);
        assert_eq!(cmd, vec![0x81, 0x01, 0x04, 0x3F, 0x01, 0x00, 0xFF]);
    }

    #[test]
    fn test_preset_recall() {
        let cmd = build_preset_recall(1);
        assert_eq!(cmd, vec![0x81, 0x01, 0x04, 0x3F, 0x02, 0x01, 0xFF]);
    }

    #[test]
    fn test_preset_recall_max() {
        let cmd = build_preset_recall(255);
        assert_eq!(cmd[5], 0xFF);
    }

    #[test]
    fn test_preset_clear() {
        let cmd = build_preset_clear(3);
        assert_eq!(cmd, vec![0x81, 0x01, 0x04, 0x3F, 0x03, 0x03, 0xFF]);
    }

    // ── Edge Cases ──

    #[test]
    fn test_speed_clamping_pan_overflow() {
        assert_eq!(scale_pan_speed(2.0), 24);
    }

    #[test]
    fn test_speed_clamping_pan_negative() {
        assert_eq!(scale_pan_speed(-0.5), 1);
    }

    #[test]
    fn test_speed_clamping_tilt_overflow() {
        assert_eq!(scale_tilt_speed(2.0), 20);
    }

    #[test]
    fn test_small_input_does_not_drive() {
        let cmd = build_pan_tilt_drive(0.005, 0.005, 0.5, 0.5);
        assert_eq!(cmd[6], 0x03); // pan stop
        assert_eq!(cmd[7], 0x03); // tilt stop
    }

    // ── Zoom position normalisation ──

    #[test]
    fn test_visca_raw_zoom_to_norm_range_and_clamp() {
        // Optical range is 0…0x4000. Above that clamps to 1.0.
        assert!((visca_raw_zoom_to_norm(0) - 0.0).abs() < 1e-12);
        assert!((visca_raw_zoom_to_norm(0x2000) - 0.5).abs() < 1e-12);
        assert!((visca_raw_zoom_to_norm(0x4000) - 1.0).abs() < 1e-12);
        assert!((visca_raw_zoom_to_norm(0xFFFF) - 1.0).abs() < 1e-12);
    }

    // ── Stop / clear / inquiry exact bytes ──
    //
    // Command header is `0x80 | camera`. These builders take no address
    // argument and always emit camera 1 (`0x81`). Camera 7 would be `0x87`
    // with the same payload; the builders do not produce that header.

    fn visca_addressed(camera: u8, payload: &[u8]) -> Vec<u8> {
        let mut cmd = Vec::with_capacity(1 + payload.len());
        cmd.push(0x80 | camera);
        cmd.extend_from_slice(payload);
        cmd
    }

    #[test]
    fn test_stop_clear_inq_exact_bytes_camera_1_and_7() {
        let pan_tilt_stop = [0x01, 0x06, 0x01, 0x00, 0x00, 0x03, 0x03, 0xFF];
        let zoom_stop = [0x01, 0x04, 0x07, 0x00, 0xFF];
        // Preset number 7 is only the payload byte; the header is the address.
        let preset_clear_7 = [0x01, 0x04, 0x3F, 0x03, 0x07, 0xFF];
        let pan_tilt_inq = [0x09, 0x06, 0x12, 0xFF];
        let zoom_inq = [0x09, 0x04, 0x47, 0xFF];

        let built = [
            build_pan_tilt_stop(),
            build_zoom_stop(),
            build_preset_clear(7),
            build_pan_tilt_position_inq(),
            build_zoom_position_inq(),
        ];
        let payloads: [&[u8]; 5] = [
            &pan_tilt_stop,
            &zoom_stop,
            &preset_clear_7,
            &pan_tilt_inq,
            &zoom_inq,
        ];

        for (cmd, payload) in built.iter().zip(payloads) {
            assert_eq!(cmd, &visca_addressed(1, payload));
            assert_eq!(visca_addressed(7, payload)[0], 0x87);
            assert_ne!(cmd, &visca_addressed(7, payload));
        }
    }

    #[test]
    fn test_preset_clear_bounds() {
        assert_eq!(
            build_preset_clear(0),
            vec![0x81, 0x01, 0x04, 0x3F, 0x03, 0x00, 0xFF]
        );
        assert_eq!(
            build_preset_clear(255),
            vec![0x81, 0x01, 0x04, 0x3F, 0x03, 0xFF, 0xFF]
        );
    }

    // ── Nibble decode ──

    #[test]
    fn test_decode_nibbles_zero_ffff_and_non_nibble() {
        assert_eq!(
            decode_visca_u16_nibbles(&[0x00, 0x00, 0x00, 0x00]),
            Some(0x0000)
        );
        assert_eq!(
            decode_visca_u16_nibbles(&[0x0F, 0x0F, 0x0F, 0x0F]),
            Some(0xFFFF)
        );
        // A non-nibble byte (high nibble set) contributes only its low nibble.
        // 0xA5 → 5, 0x10 → 0, 0x20 → 0, 0x3F → F.
        assert_eq!(
            decode_visca_u16_nibbles(&[0xA5, 0x10, 0x20, 0x3F]),
            Some(0x500F)
        );
        assert_eq!(decode_visca_u16_nibbles(&[0xFF]), None);
        assert_eq!(decode_visca_u16_nibbles(&[0x00, 0x00, 0x00]), None);
    }

    // ── Inquiry reply rejection ──

    #[test]
    fn test_parse_pan_tilt_position_reply_rejects_short_and_garbage() {
        assert!(parse_pan_tilt_position_reply(&[]).is_none());
        assert!(parse_pan_tilt_position_reply(&[0x90]).is_none());
        assert!(
            parse_pan_tilt_position_reply(&[0x90, 0x50, 0x01, 0x02, 0x03, 0x04, 0xFF]).is_none()
        );
        // Bare completion body, one byte short of pan4+tilt4.
        assert!(parse_pan_tilt_position_reply(&[
            0x50, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
        ])
        .is_none());
        // Command, not a completion.
        assert!(parse_pan_tilt_position_reply(&[0x81, 0x09, 0x06, 0x12, 0xFF]).is_none());
        // ACK (`41`) instead of inquiry completion (`50`).
        assert!(parse_pan_tilt_position_reply(&[
            0x90, 0x41, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF
        ])
        .is_none());
        assert!(parse_pan_tilt_position_reply(&[0x00, 0x11, 0x22, 0x33, 0x44, 0x55]).is_none());
    }

    #[test]
    fn test_parse_zoom_position_reply_rejects_short_and_garbage() {
        assert!(parse_zoom_position_reply(&[]).is_none());
        assert!(parse_zoom_position_reply(&[0x90, 0x50]).is_none());
        // Body is `50` + 3 nibble bytes: one short of 4 nibbles + terminator slot.
        assert!(parse_zoom_position_reply(&[0x90, 0x50, 0x02, 0x00, 0x00]).is_none());
        assert!(parse_zoom_position_reply(&[0x50, 0x02, 0x00, 0x00, 0x00]).is_none());
        assert!(parse_zoom_position_reply(&[0x81, 0x09, 0x04, 0x47, 0xFF]).is_none());
        assert!(parse_zoom_position_reply(&[0x90, 0x41, 0x02, 0x00, 0x00, 0x00, 0xFF]).is_none());
        assert!(parse_zoom_position_reply(&[0xFF, 0x50, 0x00, 0x00, 0x00, 0x00, 0xFF]).is_none());
        assert!(parse_zoom_position_reply(&[0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0xDE]).is_none());
    }
}
