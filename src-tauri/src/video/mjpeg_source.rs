//! e2e-only MJPEG-over-HTTP video source (feature `e2e-mock-video`).
//!
//! Reads `video.url` (e.g. `http://127.0.0.1:8090/cam.mjpg` from
//! `scripts/e2e/fake-camera.sh`) on a dedicated std thread and pushes frames
//! into the same ring buffer / forwarder path as the UVC source.

use std::io::{self, BufRead, BufReader, Cursor, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::models::{AppError, VideoSourceConfig};

use super::frame::{FramePacket, PixelFormat, RingBuffer1};
use super::mjpeg_parse::{read_response_head, ChunkedReader, MultipartReader};
use super::scale::{decode_scale_jpeg, jpeg_quality};
use super::traits::{CaptureMode, VideoSource};

const IO_TIMEOUT: Duration = Duration::from_secs(2);
const RECONNECT_DELAY: Duration = Duration::from_millis(500);

/// True when `start_video` should use this source instead of UVC.
pub fn is_mock_url(url: &str) -> bool {
    url.trim().to_ascii_lowercase().starts_with("http://")
}

/// Split `http://host[:port][/path]` into (host, port, path).
fn parse_http_url(url: &str) -> Option<(String, u16, String)> {
    let url = url.trim();
    let rest = url
        .get(..7)?
        .eq_ignore_ascii_case("http://")
        .then(|| &url[7..])?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (authority, 80),
    };
    if host.is_empty() {
        return None;
    }
    Some((host.to_string(), port, path.to_string()))
}

type PartReader = MultipartReader<Box<dyn BufRead + Send>>;

/// Connect, send the GET and return a reader that yields one JPEG per part.
fn open_stream(url: &str) -> io::Result<PartReader> {
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidInput, format!("{m}: {url}"));
    let (host, port, path) = parse_http_url(url).ok_or_else(|| bad("bad MJPEG url"))?;
    let addr = (host.as_str(), port)
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| bad("cannot resolve"))?;
    let mut stream = TcpStream::connect_timeout(&addr, IO_TIMEOUT)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nAccept: */*\r\nConnection: close\r\n\r\n"
    )?;
    let mut reader = BufReader::new(stream);
    let head = read_response_head(&mut reader)?;
    if head.status != 200 {
        return Err(io::Error::other(format!("HTTP {} from {url}", head.status)));
    }
    let body: Box<dyn BufRead + Send> = if head.chunked {
        Box::new(BufReader::new(ChunkedReader::new(reader)))
    } else {
        Box::new(reader)
    };
    Ok(MultipartReader::new(body, head.boundary))
}

/// Same packet rule as the UVC capture thread: pass JPEG through unless a
/// small cell needs a decode-scale, which is re-encoded as JPEG at `quality`.
fn make_packet(
    camera_id: &str,
    jpeg: Vec<u8>,
    dw: u32,
    dh: u32,
    quality: u8,
) -> Option<FramePacket> {
    let (fw, fh) = image::ImageReader::with_format(Cursor::new(&jpeg), image::ImageFormat::Jpeg)
        .into_dimensions()
        .ok()?;
    let timestamp_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    if let Some((tw, th, small)) = decode_scale_jpeg(&jpeg, fw, fh, dw, dh, quality) {
        return Some(FramePacket {
            camera_id: camera_id.to_string(),
            width: tw,
            height: th,
            format: PixelFormat::Jpeg,
            timestamp_ms,
            data: small,
        });
    }
    Some(FramePacket {
        camera_id: camera_id.to_string(),
        width: fw,
        height: fh,
        format: PixelFormat::Jpeg,
        timestamp_ms,
        data: jpeg,
    })
}

pub struct MjpegHttpSource {
    camera_id: String,
    url: String,
    ring: Arc<RingBuffer1<FramePacket>>,
    desired_w: Arc<AtomicU32>,
    desired_h: Arc<AtomicU32>,
    user_w: u32,
    user_h: u32,
    thumbnail: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl MjpegHttpSource {
    pub fn new(camera_id: String, url: String, ring: Arc<RingBuffer1<FramePacket>>) -> Self {
        Self {
            camera_id,
            url,
            ring,
            desired_w: Arc::new(AtomicU32::new(0)),
            desired_h: Arc::new(AtomicU32::new(0)),
            user_w: 0,
            user_h: 0,
            thumbnail: Arc::new(AtomicBool::new(false)),
            running: Arc::new(AtomicBool::new(false)),
            join: None,
        }
    }
}

impl VideoSource for MjpegHttpSource {
    fn start(&mut self) -> Result<(), AppError> {
        if self.running.load(Ordering::SeqCst) {
            return Ok(());
        }
        // First connect here so a dead URL fails start_video like a missing UVC device.
        let first = open_stream(&self.url)
            .map_err(|e| AppError::VideoError(format!("MJPEG source {}: {e}", self.url)))?;
        self.running.store(true, Ordering::SeqCst);
        let (cam_id, url, ring) = (self.camera_id.clone(), self.url.clone(), self.ring.clone());
        let (dw, dh) = (self.desired_w.clone(), self.desired_h.clone());
        let (thumbnail, running) = (self.thumbnail.clone(), self.running.clone());
        let join = thread::Builder::new()
            .name(format!("mjpeg-{cam_id}"))
            .spawn(move || {
                let mut parts = Some(first);
                while running.load(Ordering::Relaxed) {
                    let Some(reader) = parts.as_mut() else {
                        thread::sleep(RECONNECT_DELAY);
                        parts = open_stream(&url)
                            .map_err(|e| tracing::debug!("[mjpeg-{cam_id}] reconnect: {e}"))
                            .ok();
                        continue;
                    };
                    match reader.next_part() {
                        Ok(Some(jpeg)) => {
                            let (w, h) = (dw.load(Ordering::Relaxed), dh.load(Ordering::Relaxed));
                            let quality = jpeg_quality(thumbnail.load(Ordering::Relaxed));
                            if let Some(packet) = make_packet(&cam_id, jpeg, w, h, quality) {
                                ring.push(packet);
                            }
                            if thumbnail.load(Ordering::Relaxed) {
                                super::uvc_source::sleep_interruptible(
                                    Duration::from_millis(500),
                                    &running,
                                    || false,
                                );
                            }
                        }
                        Ok(None) => parts = None,
                        Err(e) => {
                            tracing::debug!("[mjpeg-{cam_id}] stream error: {e}");
                            parts = None;
                        }
                    }
                }
            })
            .map_err(|e| AppError::VideoError(e.to_string()))?;
        self.join = Some(join);
        Ok(())
    }

    fn stop(&mut self) -> Result<(), AppError> {
        self.running.store(false, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let deadline = Instant::now() + IO_TIMEOUT + Duration::from_secs(1);
            while !join.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
        }
        Ok(())
    }

    fn configure(&mut self, _config: VideoSourceConfig) -> Result<(), AppError> {
        Ok(())
    }

    fn set_desired_resolution(&mut self, width: u32, height: u32) -> Result<(), AppError> {
        (self.user_w, self.user_h) = (width, height);
        if !self.thumbnail.load(Ordering::Relaxed) {
            self.desired_w.store(width, Ordering::Relaxed);
            self.desired_h.store(height, Ordering::Relaxed);
        }
        Ok(())
    }

    fn set_mode(&mut self, mode: CaptureMode) -> Result<(), AppError> {
        let thumb = matches!(mode, CaptureMode::Thumbnail);
        let (w, h) = if thumb {
            (320, 180)
        } else {
            (self.user_w, self.user_h)
        };
        self.thumbnail.store(thumb, Ordering::Relaxed);
        self.desired_w.store(w, Ordering::Relaxed);
        self.desired_h.store(h, Ordering::Relaxed);
        Ok(())
    }
}

impl Drop for MjpegHttpSource {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_rule_and_parse() {
        assert!(is_mock_url(" HTTP://127.0.0.1:8090/cam.mjpg"));
        assert!(!is_mock_url("ndi-source"));
        assert!(!is_mock_url(""));
        assert_eq!(
            parse_http_url("http://127.0.0.1:8090/cam.mjpg"),
            Some(("127.0.0.1".into(), 8090, "/cam.mjpg".into()))
        );
        assert_eq!(
            parse_http_url("http://cam"),
            Some(("cam".into(), 80, "/".into()))
        );
        assert_eq!(parse_http_url("rtsp://cam/x"), None);
        assert_eq!(parse_http_url("http://:80/x"), None);
    }

    #[test]
    fn dead_url_fails_start() {
        // Port 9 (discard) on loopback is not listening on the box.
        let ring = Arc::new(RingBuffer1::new());
        let mut src = MjpegHttpSource::new("c".into(), "http://127.0.0.1:9/x".into(), ring);
        assert!(src.start().is_err());
        assert!(src.stop().is_ok());
    }

    #[test]
    fn make_packet_small_cell_is_scaled_jpeg_hero_passes_through() {
        let rgba: Vec<u8> = (0..1280u32 * 720)
            .flat_map(|i| [(i % 1280) as u8, (i / 1280 % 256) as u8, 128, 255])
            .collect();
        let cam = super::super::scale::encode_jpeg(&rgba, 1280, 720, 90).unwrap();

        let small = make_packet("c", cam.clone(), 320, 180, 70).unwrap();
        assert!(matches!(small.format, PixelFormat::Jpeg));
        assert_eq!((small.width, small.height), (320, 180));
        assert_ne!(small.data, cam);

        let hero = make_packet("c", cam.clone(), 960, 540, 90).unwrap();
        assert!(matches!(hero.format, PixelFormat::Jpeg));
        assert_eq!((hero.width, hero.height), (1280, 720));
        assert_eq!(hero.data, cam, "passthrough must stay byte-for-byte");
    }
}
