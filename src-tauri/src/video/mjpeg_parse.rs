//! MJPEG-over-HTTP stream parsing for the e2e mock video source (feature e2e-mock-video).
//!
//! ffmpeg's `-f mpjpeg -listen 1` answers with `Transfer-Encoding: chunked`,
//! `Content-Type: application/octet-stream` (no boundary) and `--ffmpeg`
//! parts carrying `Content-length`, so the boundary can be learned from the
//! body and both chunked and plain bodies are handled.

use std::io::{self, BufRead, Read};

/// Upper bound for one header line or one part body.
const MAX_PART: usize = 16 * 1024 * 1024;
const MAX_LINE: usize = 8 * 1024;

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

/// Read one line including `\n`; errors if it grows past `max`.
fn read_line_bytes<R: BufRead>(r: &mut R, max: usize) -> io::Result<Vec<u8>> {
    let mut line = Vec::new();
    r.by_ref()
        .take(max as u64 + 1)
        .read_until(b'\n', &mut line)?;
    if line.len() > max {
        return Err(invalid("line too long"));
    }
    Ok(line)
}

fn trim_eol(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

/// Read a header line as text without the line ending; `None` on EOF.
fn read_header_line<R: BufRead>(r: &mut R) -> io::Result<Option<String>> {
    let line = read_line_bytes(r, MAX_LINE)?;
    if line.is_empty() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(trim_eol(&line)).into_owned()))
}

/// Parsed HTTP response head.
pub struct ResponseHead {
    pub status: u16,
    pub chunked: bool,
    pub boundary: Option<String>,
}

/// Read status line + headers up to the blank line.
pub fn read_response_head<R: BufRead>(r: &mut R) -> io::Result<ResponseHead> {
    let status_line = read_header_line(r)?.ok_or_else(|| invalid("empty response"))?;
    let mut words = status_line.split_whitespace();
    let status = match (words.next(), words.next()) {
        (Some(v), Some(code)) if v.starts_with("HTTP/") => {
            code.parse().map_err(|_| invalid("bad status code"))?
        }
        _ => return Err(invalid("bad status line")),
    };
    let mut head = ResponseHead {
        status,
        chunked: false,
        boundary: None,
    };
    loop {
        let line = read_header_line(r)?.ok_or_else(|| invalid("EOF in headers"))?;
        if line.is_empty() {
            return Ok(head);
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
        if name == "transfer-encoding" {
            head.chunked = value.to_ascii_lowercase().contains("chunked");
        } else if name == "content-type" {
            head.boundary = value
                .split(';')
                .filter_map(|p| p.trim().split_once('='))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case("boundary"))
                .map(|(_, v)| v.trim().trim_matches('"'))
                .map(|v| v.strip_prefix("--").unwrap_or(v).to_string())
                .filter(|v| !v.is_empty());
        }
    }
}

/// Decodes HTTP chunked transfer encoding; `read` returns 0 after the last chunk.
pub struct ChunkedReader<R: BufRead> {
    inner: R,
    remaining: usize,
    done: bool,
}

impl<R: BufRead> ChunkedReader<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            remaining: 0,
            done: false,
        }
    }
}

impl<R: BufRead> Read for ChunkedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            let line = read_header_line(&mut self.inner)?
                .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
            let size = line.split(';').next().unwrap_or("").trim();
            self.remaining =
                usize::from_str_radix(size, 16).map_err(|_| invalid("bad chunk size"))?;
            if self.remaining == 0 {
                self.done = true;
                return Ok(0);
            }
        }
        let want = buf.len().min(self.remaining);
        let n = self.inner.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.remaining -= n;
        if self.remaining == 0 {
            // CRLF after the chunk data.
            read_line_bytes(&mut self.inner, 2)?;
        }
        Ok(n)
    }
}

/// Yields one part body (the JPEG bytes) per call.
pub struct MultipartReader<R: BufRead> {
    inner: R,
    /// Boundary without the leading `--`; learned from the first `--` line if unknown.
    boundary: Option<String>,
    /// A boundary line was already consumed by the previous (length-less) part.
    pending: bool,
    finished: bool,
}

impl<R: BufRead> MultipartReader<R> {
    pub fn new(inner: R, boundary: Option<String>) -> Self {
        Self {
            inner,
            boundary,
            pending: false,
            finished: false,
        }
    }

    /// `Some(true)` = closing boundary, `Some(false)` = part boundary, `None` = other line.
    fn boundary_kind(&self, line: &[u8]) -> Option<bool> {
        let b = self.boundary.as_deref()?.as_bytes();
        let rest = trim_eol(line).strip_prefix(b"--")?.strip_prefix(b)?;
        match rest {
            b"" => Some(false),
            b"--" => Some(true),
            _ => None,
        }
    }

    /// Next part body; `Ok(None)` on clean EOF or the closing boundary.
    pub fn next_part(&mut self) -> io::Result<Option<Vec<u8>>> {
        if self.finished {
            return Ok(None);
        }
        if !self.pending {
            loop {
                let line = read_line_bytes(&mut self.inner, MAX_LINE)?;
                if line.is_empty() {
                    return Ok(None);
                }
                if self.boundary.is_none() {
                    if let Some(b) = trim_eol(&line).strip_prefix(b"--") {
                        let b = String::from_utf8_lossy(b);
                        self.boundary = Some(b.strip_suffix("--").unwrap_or(&b).to_string());
                    }
                }
                match self.boundary_kind(&line) {
                    Some(true) => return Ok(None),
                    Some(false) => break,
                    None => continue,
                }
            }
        }
        self.pending = false;

        let mut content_length = None;
        loop {
            let line = read_header_line(&mut self.inner)?
                .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.trim().eq_ignore_ascii_case("content-length") {
                    content_length = value.trim().parse::<usize>().ok();
                }
            }
        }

        if let Some(len) = content_length {
            if len > MAX_PART {
                return Err(invalid("part too large"));
            }
            let mut body = vec![0; len];
            self.inner.read_exact(&mut body)?;
            return Ok(Some(body));
        }

        // No Content-Length: body runs until the next boundary line.
        let mut body = Vec::new();
        loop {
            let line = read_line_bytes(&mut self.inner, MAX_PART)?;
            if line.is_empty() {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            if let Some(closing) = self.boundary_kind(&line) {
                // The CRLF before the boundary belongs to the delimiter.
                if body.ends_with(b"\r\n") {
                    body.truncate(body.len() - 2);
                } else if body.ends_with(b"\n") {
                    body.truncate(body.len() - 1);
                }
                self.pending = !closing;
                self.finished = closing;
                return Ok(Some(body));
            }
            body.extend_from_slice(&line);
            if body.len() > MAX_PART {
                return Err(invalid("part too large"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;

    const JPEG_A: &[u8] = &[0xFF, 0xD8, 1, 2, b'\r', b'\n', 3, 0xFF, 0xD9];
    const JPEG_B: &[u8] = &[0xFF, 0xD8, b'\n', b'-', b'-', 9, 0xFF, 0xD9];

    fn part(boundary: &str, body: &[u8], with_len: bool) -> Vec<u8> {
        let mut out = format!("--{boundary}\r\nContent-Type: image/jpeg\r\n").into_bytes();
        if with_len {
            out.extend_from_slice(format!("Content-Length: {}\r\n", body.len()).as_bytes());
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(body);
        out.extend_from_slice(b"\r\n");
        out
    }

    fn chunk(data: &[u8]) -> Vec<u8> {
        let mut out = format!("{:x}\r\n", data.len()).into_bytes();
        out.extend_from_slice(data);
        out.extend_from_slice(b"\r\n");
        out
    }

    #[test]
    fn head_parses_status_chunked_boundary() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=\"frame\"\r\nTransfer-Encoding: chunked\r\n\r\n";
        let head = read_response_head(&mut &raw[..]).unwrap();
        assert_eq!(head.status, 200);
        assert!(head.chunked);
        assert_eq!(head.boundary.as_deref(), Some("frame"));
    }

    #[test]
    fn multipart_two_frames_with_length() {
        let mut raw = part("frame", JPEG_A, true);
        raw.extend(part("frame", JPEG_B, true));
        raw.extend_from_slice(b"--frame--\r\n");
        let mut mp = MultipartReader::new(&raw[..], Some("frame".into()));
        assert_eq!(mp.next_part().unwrap().as_deref(), Some(JPEG_A));
        assert_eq!(mp.next_part().unwrap().as_deref(), Some(JPEG_B));
        assert_eq!(mp.next_part().unwrap(), None);
    }

    #[test]
    fn multipart_two_frames_without_length() {
        let mut raw = part("frame", JPEG_A, false);
        raw.extend(part("frame", JPEG_B, false));
        raw.extend_from_slice(b"--frame--\r\n");
        let mut mp = MultipartReader::new(&raw[..], None);
        assert_eq!(mp.next_part().unwrap().as_deref(), Some(JPEG_A));
        assert_eq!(mp.next_part().unwrap().as_deref(), Some(JPEG_B));
        assert_eq!(mp.next_part().unwrap(), None);
    }

    #[test]
    fn chunked_ffmpeg_style_stream() {
        let mut body = part("ffmpeg", JPEG_A, true);
        body.extend(part("ffmpeg", JPEG_B, true));
        let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        // Chunks of 7 bytes cut through headers and JPEG bodies.
        for c in body.chunks(7) {
            raw.extend(chunk(c));
        }
        raw.extend_from_slice(b"0\r\n\r\n");

        let mut reader = BufReader::new(&raw[..]);
        let head = read_response_head(&mut reader).unwrap();
        assert!(head.chunked);
        assert_eq!(head.boundary, None);
        let mut mp =
            MultipartReader::new(BufReader::new(ChunkedReader::new(reader)), head.boundary);
        assert_eq!(mp.next_part().unwrap().as_deref(), Some(JPEG_A));
        assert_eq!(mp.next_part().unwrap().as_deref(), Some(JPEG_B));
        assert_eq!(mp.next_part().unwrap(), None);
    }

    #[test]
    fn truncated_part_is_error() {
        let raw = b"--frame\r\nContent-Length: 100\r\n\r\n\xFF\xD8\x01";
        let mut mp = MultipartReader::new(&raw[..], Some("frame".into()));
        assert!(mp.next_part().is_err());
    }
}
