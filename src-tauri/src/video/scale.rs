use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};

/// JPEG quality for thumbnail-strip frames (SPEC §8.3).
pub const JPEG_QUALITY_THUMBNAIL: u8 = 70;
/// JPEG quality for an active (grid / hero) camera (SPEC §8.3).
pub const JPEG_QUALITY_ACTIVE: u8 = 90;

/// §8.3 quality for a decode-scaled frame: 70 in the thumbnail strip, else 90.
pub fn jpeg_quality(thumbnail_active: bool) -> u8 {
    if thumbnail_active {
        JPEG_QUALITY_THUMBNAIL
    } else {
        JPEG_QUALITY_ACTIVE
    }
}

/// Whether the camera's captured frame dimensions are large enough relative to desired
/// to warrant a software downscale. Returns `true` when either dimension exceeds
/// 125 % of the desired value.
pub fn needs_software_scale(fw: u32, fh: u32, dw: u32, dh: u32) -> bool {
    if dw == 0 || dh == 0 {
        return false;
    }
    let w_ok = fw <= dw.saturating_mul(5) / 4;
    let h_ok = fh <= dh.saturating_mul(5) / 4;
    !(w_ok && h_ok)
}

/// Largest request that still pays for a capture-thread JPEG decode.
/// Grid tiles and the default-window hero sit at or below this.
/// Maximize steps (960×540, 1280×720) sit above it.
const SMALL_CELL_MAX_W: u32 = 640;
const SMALL_CELL_MAX_H: u32 = 480;

/// Capture-thread JPEG decode + RGBA scale (B-034).
///
/// Small cells still scale when [`needs_software_scale`] is true (capture is
/// more than 125% of the request). Larger requests stay MJPEG even then:
/// a maximized hero (960×540 / 1280×720 against a 1080p capture) is still
/// over that 125% line, and decoding it only grows the RGBA buffer on the
/// shared capture thread and the tokio forwarder. The browser scales the JPEG.
pub fn should_decode_scale(fw: u32, fh: u32, dw: u32, dh: u32) -> bool {
    dw <= SMALL_CELL_MAX_W && dh <= SMALL_CELL_MAX_H && needs_software_scale(fw, fh, dw, dh)
}

/// Compute the largest even-dim (w, h) ≤ desired that fits inside `(fw, fh)`
/// while preserving aspect. Never upscales.
pub fn fit_inside(fw: u32, fh: u32, dw: u32, dh: u32) -> (u32, u32) {
    let scale = (dw as f64 / fw as f64).min(dh as f64 / fh as f64).min(1.0);
    let tw = ((fw as f64) * scale) as u32 & !1;
    let th = ((fh as f64) * scale) as u32 & !1;
    (tw.max(2), th.max(2))
}

/// Nearest-neighbor downscale of RGBA8 pixel data.
/// `src` length must equal `sw * sh * 4`.
/// Returns `Some(Vec<u8>)` of length `dw * dh * 4` on a valid downscale, or `None`
/// when scaling is not possible / not a downscale (caller should pass through).
pub fn scale_rgba(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Option<Vec<u8>> {
    let expected = (sw as usize)
        .checked_mul(sh as usize)
        .and_then(|n| n.checked_mul(4))?;
    if src.len() != expected {
        return None;
    }
    if sw < 2 || sh < 2 {
        return None;
    }
    if dw == 0 || dh == 0 {
        return None;
    }
    if dw > sw || dh > sh {
        return None;
    }
    if dw == sw && dh == sh {
        return None;
    }

    let dst_len = (dw as usize)
        .checked_mul(dh as usize)
        .and_then(|n| n.checked_mul(4))?;
    let mut dst = vec![0u8; dst_len];
    let src_row = (sw * 4) as usize;
    let dst_row = (dw * 4) as usize;

    for dy in 0..dh {
        let sy = ((dy * sh) / dh) as usize;
        let src_base = sy * src_row;
        let dst_base = (dy as usize) * dst_row;

        for dx in 0..dw {
            let sx = ((dx * sw) / dw) as usize;
            let si = src_base + sx * 4;
            let di = dst_base + (dx as usize) * 4;
            dst[di] = src[si];
            dst[di + 1] = src[si + 1];
            dst[di + 2] = src[si + 2];
            dst[di + 3] = src[si + 3];
        }
    }

    Some(dst)
}

/// Encode RGBA8 pixels as a baseline JPEG. JPEG has no alpha, so alpha is
/// dropped (same RGB8 encoder path as the NDI source).
/// `rgba` length must equal `w * h * 4` and both dims must be non-zero.
pub fn encode_jpeg(rgba: &[u8], w: u32, h: u32, quality: u8) -> Result<Vec<u8>, String> {
    let expected = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| format!("encode_jpeg: {w}x{h} overflows"))?;
    if w == 0 || h == 0 || rgba.len() != expected {
        return Err(format!(
            "encode_jpeg: {} bytes for {w}x{h} RGBA (want {expected})",
            rgba.len()
        ));
    }
    let mut rgb = Vec::with_capacity(expected / 4 * 3);
    for px in rgba.chunks_exact(4) {
        rgb.extend_from_slice(&px[..3]);
    }
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .write_image(&rgb, w, h, ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// Small-cell decode-scale (B-034) re-encoded as JPEG (SPEC §8.1/§8.3).
///
/// Returns `Some((w, h, jpeg))` when [`should_decode_scale`] is true and the
/// decode, scale and encode all succeed. Returns `None` otherwise; the caller
/// then passes the camera JPEG through unchanged.
pub fn decode_scale_jpeg(
    jpeg: &[u8],
    fw: u32,
    fh: u32,
    dw: u32,
    dh: u32,
    quality: u8,
) -> Option<(u32, u32, Vec<u8>)> {
    if !should_decode_scale(fw, fh, dw, dh) {
        return None;
    }
    let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).ok()?;
    let rgba = img.to_rgba8();
    let (iw, ih) = rgba.dimensions();
    let (tw, th) = fit_inside(iw, ih, dw, dh);
    let scaled = scale_rgba(rgba.as_raw(), iw, ih, tw, th)?;
    let out = encode_jpeg(&scaled, tw, th, quality).ok()?;
    Some((tw, th, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── needs_software_scale ──

    #[test]
    fn scale_threshold_triggers_when_much_larger() {
        assert!(needs_software_scale(1920, 1080, 320, 180));
        assert!(!needs_software_scale(640, 360, 640, 360));
        // Within 125%: 680 ≤ 640*1.25=800, 380 ≤ 360*1.25=450
        assert!(!needs_software_scale(680, 380, 640, 360));
        // Exactly at 125% still OK (≤)
        assert!(!needs_software_scale(800, 450, 640, 360));
        // Just over 125% on width
        assert!(needs_software_scale(801, 450, 640, 360));
    }

    #[test]
    fn scale_threshold_zero_desired_noop() {
        assert!(!needs_software_scale(640, 480, 0, 0));
        assert!(!should_decode_scale(640, 480, 0, 0));
    }

    #[test]
    fn small_cell_downscale_still_decodes() {
        // Thumbnail and grid / default-window hero.
        assert!(should_decode_scale(1920, 1080, 320, 180));
        assert!(should_decode_scale(1920, 1080, 640, 360));
        assert!(should_decode_scale(1920, 1080, 640, 480));
        assert!(should_decode_scale(1280, 720, 640, 360));
        // Just over 125% on a small cell — same decision as needs_software_scale.
        assert!(needs_software_scale(801, 450, 640, 360));
        assert!(should_decode_scale(801, 450, 640, 360));
        // Within 125% — passthrough, unchanged.
        assert!(!needs_software_scale(800, 450, 640, 360));
        assert!(!should_decode_scale(800, 450, 640, 360));
    }

    #[test]
    fn maximize_hero_stays_mjpeg() {
        // 1080p capture. These requests are still "capture > 125% of request"
        // (960*1.25=1200, 1280*1.25=1600), which is why the old gate kept
        // decoding. The cell grew; the capture did not. Passthrough.
        assert!(needs_software_scale(1920, 1080, 960, 540));
        assert!(!should_decode_scale(1920, 1080, 960, 540));
        assert!(needs_software_scale(1920, 1080, 1280, 720));
        assert!(!should_decode_scale(1920, 1080, 1280, 720));
        // 720p capture, 1080p-maximize step. Old gate is on (1280 > 1200).
        assert!(needs_software_scale(1280, 720, 960, 540));
        assert!(!should_decode_scale(1280, 720, 960, 540));
        // Request already within 125% of capture — passthrough as today.
        assert!(!needs_software_scale(1920, 1080, 1920, 1080));
        assert!(!should_decode_scale(1920, 1080, 1920, 1080));
    }

    // ── fit_inside ──

    #[test]
    fn fit_inside_never_exceeds_desired() {
        let (tw, th) = fit_inside(1920, 1080, 320, 180);
        assert!(tw <= 320);
        assert!(th <= 180);
        assert_eq!(tw % 2, 0);
        assert_eq!(th % 2, 0);
    }

    #[test]
    fn fit_inside_returns_same_when_smaller() {
        let (tw, th) = fit_inside(320, 180, 640, 360);
        assert_eq!(tw, 320);
        assert_eq!(th, 180);
    }

    #[test]
    fn fit_inside_even_pixels() {
        let (tw, th) = fit_inside(639, 360, 640, 360);
        assert_eq!(tw % 2, 0);
        assert_eq!(th % 2, 0);
    }

    #[test]
    fn fit_inside_minimum_two() {
        let (tw, th) = fit_inside(2, 2, 1, 1);
        assert_eq!(tw, 2);
        assert_eq!(th, 2);
    }

    fn make_rgba(w: u32, h: u32) -> Vec<u8> {
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                buf[i] = (x % 256) as u8;
                buf[i + 1] = (y % 256) as u8;
                buf[i + 2] = 128;
                buf[i + 3] = 255;
            }
        }
        buf
    }

    #[test]
    fn scale_same_size_returns_none() {
        let src = make_rgba(4, 4);
        let result = std::panic::catch_unwind(|| scale_rgba(&src, 4, 4, 4, 4));
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn scale_down_2x() {
        let src = make_rgba(8, 8);
        let dst = scale_rgba(&src, 8, 8, 4, 4).expect("downscale");
        assert_eq!(dst.len(), 4 * 4 * 4);
        // Corner pixel should match
        let idx_src = 0;
        let idx_dst = 0;
        assert_eq!(dst[idx_dst], src[idx_src]);
        assert_eq!(dst[idx_dst + 1], src[idx_src + 1]);
    }

    #[test]
    fn scale_down_non_power_of_two() {
        let src = make_rgba(10, 10);
        let dst = scale_rgba(&src, 10, 10, 6, 6).expect("downscale");
        assert_eq!(dst.len(), 6 * 6 * 4);
    }

    #[test]
    fn scale_down_width_only() {
        let src = make_rgba(8, 4);
        let dst = scale_rgba(&src, 8, 4, 4, 4).expect("downscale");
        assert_eq!(dst.len(), 4 * 4 * 4);
    }

    #[test]
    fn output_length_correct() {
        let src = make_rgba(640, 480);
        let dst = scale_rgba(&src, 640, 480, 320, 180).expect("downscale");
        assert_eq!(dst.len(), 320 * 180 * 4);
    }

    #[test]
    fn zero_dim_returns_none() {
        let src = make_rgba(4, 4);
        let result = std::panic::catch_unwind(|| scale_rgba(&src, 4, 4, 0, 0));
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn upscale_returns_none() {
        let src = make_rgba(4, 4);
        let result = std::panic::catch_unwind(|| scale_rgba(&src, 4, 4, 8, 8));
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn src_width_less_than_two_returns_none() {
        let src = make_rgba(1, 10);
        let result = std::panic::catch_unwind(|| scale_rgba(&src, 1, 10, 1, 4));
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn src_height_less_than_two_returns_none() {
        let src = make_rgba(10, 1);
        let result = std::panic::catch_unwind(|| scale_rgba(&src, 10, 1, 4, 1));
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn zero_by_zero_returns_none() {
        let src: Vec<u8> = vec![];
        let result = std::panic::catch_unwind(|| scale_rgba(&src, 0, 0, 2, 2));
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn one_by_one_returns_none() {
        let src = make_rgba(1, 1);
        let result = std::panic::catch_unwind(|| scale_rgba(&src, 1, 1, 2, 2));
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn target_larger_or_equal_returns_none() {
        let src = make_rgba(4, 4);
        let same = std::panic::catch_unwind(|| scale_rgba(&src, 4, 4, 4, 4));
        assert!(matches!(same, Ok(None)));
        let larger = std::panic::catch_unwind(|| scale_rgba(&src, 4, 4, 8, 8));
        assert!(matches!(larger, Ok(None)));
        let one_axis_larger = std::panic::catch_unwind(|| scale_rgba(&make_rgba(8, 4), 8, 4, 4, 8));
        assert!(matches!(one_axis_larger, Ok(None)));
    }

    #[test]
    fn src_length_mismatch_returns_none() {
        let src = make_rgba(4, 4);
        let short = &src[..src.len() - 1];
        let result = std::panic::catch_unwind(|| scale_rgba(short, 4, 4, 2, 2));
        assert!(matches!(result, Ok(None)));
    }

    fn decoded_dims(jpeg: &[u8]) -> (u32, u32) {
        let img = image::load_from_memory(jpeg).expect("valid jpeg");
        (img.width(), img.height())
    }

    #[test]
    fn encode_jpeg_thumbnail_q70_small_and_decodes() {
        let rgba = make_rgba(320, 180);
        let jpeg = encode_jpeg(&rgba, 320, 180, JPEG_QUALITY_THUMBNAIL).unwrap();
        assert!(
            jpeg.len() < 30 * 1024,
            "q70 320x180 is {} bytes",
            jpeg.len()
        );
        assert_eq!(decoded_dims(&jpeg), (320, 180));
    }

    #[test]
    fn encode_jpeg_active_q90_decodes() {
        let rgba = make_rgba(320, 180);
        let jpeg = encode_jpeg(&rgba, 320, 180, JPEG_QUALITY_ACTIVE).unwrap();
        assert_eq!(decoded_dims(&jpeg), (320, 180));
    }

    #[test]
    fn encode_jpeg_rejects_bad_length() {
        let rgba = make_rgba(320, 180);
        assert!(encode_jpeg(&rgba[..rgba.len() - 1], 320, 180, 70).is_err());
        assert!(encode_jpeg(&rgba, 321, 180, 70).is_err());
        assert!(encode_jpeg(&[], 0, 0, 70).is_err());
    }

    #[test]
    fn quality_follows_thumbnail_flag() {
        assert_eq!(jpeg_quality(true), 70);
        assert_eq!(jpeg_quality(false), 90);
    }

    #[test]
    fn decode_scale_small_cell_emits_scaled_jpeg() {
        let src = encode_jpeg(&make_rgba(1280, 720), 1280, 720, 90).unwrap();
        let (w, h, out) = decode_scale_jpeg(&src, 1280, 720, 320, 180, 70).unwrap();
        assert_eq!((w, h), (320, 180));
        assert_eq!(decoded_dims(&out), (320, 180));
        assert!(out.len() < 30 * 1024);
    }

    #[test]
    fn decode_scale_skips_hero_and_bad_jpeg() {
        let src = encode_jpeg(&make_rgba(1280, 720), 1280, 720, 90).unwrap();
        // Maximize hero: no decode-scale, caller passes the camera JPEG through.
        assert!(decode_scale_jpeg(&src, 1280, 720, 960, 540, 90).is_none());
        // Undecodable bytes: caller passes them through as before.
        assert!(decode_scale_jpeg(b"not a jpeg", 1280, 720, 320, 180, 70).is_none());
    }
}
