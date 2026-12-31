//! L3a — Windows WebView2 SharedBuffer for one AFPk frame, else Channel bytes.
//!
//! wry has no SharedBuffer helper. On the UI thread: `environment()` QI
//! `ICoreWebView2Environment12::CreateSharedBuffer`, write the packed frame,
//! `controller().CoreWebView2()` QI `ICoreWebView2_17::PostSharedBufferToScript`
//! (`READ_ONLY`, `{"cam","seq"}`), then host `Close()`.
//!
//! One-shot post-then-Close (no reused slot). The script must `releaseBuffer`.
//! QI / runtime failure latches off for the process and the caller sends the
//! same bytes on `Channel<Vec<u8>>`. Non-Windows and `ARGUS_SHARED_BUFFER` off
//! never touch COM.
//!
//! `WebviewWindow::with_webview` runs inline on the UI thread and otherwise
//! queues the closure. The caller waits for that closure so a queued post is
//! not mistaken for a miss and double-sent on the Channel.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
#[cfg(windows)]
use std::sync::{mpsc, Arc, Mutex};
#[cfg(windows)]
use std::time::Duration;

use tauri::AppHandle;

static UNAVAILABLE: AtomicBool = AtomicBool::new(false);

/// How long the pump waits for the UI-thread SharedBuffer post.
#[cfg(windows)]
const UI_POST_WAIT: Duration = Duration::from_millis(100);

/// `ARGUS_SHARED_BUFFER` unset or empty enables the attempt. Off tokens force Channel.
pub fn shared_buffer_enabled_setting(value: Option<&str>) -> bool {
    let Some(value) = value else {
        return true;
    };
    let v = value.trim();
    if v.is_empty() {
        return true;
    }
    !matches!(
        v.to_ascii_lowercase().as_str(),
        "0" | "off" | "false" | "no" | "channel"
    )
}

fn setting_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        shared_buffer_enabled_setting(std::env::var("ARGUS_SHARED_BUFFER").ok().as_deref())
    })
}

pub(crate) fn should_attempt_shared_buffer(setting_on: bool, unavailable: bool) -> bool {
    setting_on && !unavailable && cfg!(windows)
}

pub(crate) fn should_attempt_now() -> bool {
    should_attempt_shared_buffer(setting_enabled(), UNAVAILABLE.load(Ordering::Relaxed))
}

/// Additional data passed to `PostSharedBufferToScript` (`cam` + `seq`).
#[cfg(any(windows, test))]
pub fn additional_json(camera_id: &str, seq: u64) -> String {
    serde_json::json!({ "cam": camera_id, "seq": seq }).to_string()
}

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum PostResult {
    Sent,
    /// This frame should ride the Channel. Do not latch the feature off.
    Fallback,
    /// Runtime / QI cannot do SharedBuffer. Latch off.
    Unavailable,
}

#[cfg(windows)]
fn mark_unavailable(reason: &str) {
    if !UNAVAILABLE.swap(true, Ordering::Relaxed) {
        tracing::warn!("WebView2 shared buffer off ({reason}); Channel AFPk fallback");
    }
}

#[cfg(windows)]
fn mark_posted() {
    static ONCE: AtomicBool = AtomicBool::new(false);
    if !ONCE.swap(true, Ordering::Relaxed) {
        tracing::info!("video frames via WebView2 shared buffer (AFPk)");
    }
}

/// Post `wire` on the owner webview. `None` means the script owns the frame.
/// `Some(wire)` means the caller must `Channel::send` it.
pub fn post_or_return(
    app: &AppHandle,
    wire: Vec<u8>,
    window_label: &str,
    camera_id: &str,
    seq: u64,
) -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        try_post(app, wire, window_label, camera_id, seq)
    }
    #[cfg(not(windows))]
    {
        let _ = (app, window_label, camera_id, seq);
        Some(wire)
    }
}

#[cfg(windows)]
fn try_post(
    app: &AppHandle,
    wire: Vec<u8>,
    window_label: &str,
    camera_id: &str,
    seq: u64,
) -> Option<Vec<u8>> {
    use tauri::Manager;

    if wire.is_empty() {
        return Some(wire);
    }

    let Some(window) = app.get_webview_window(window_label) else {
        return Some(wire);
    };

    // Share the buffer with the `'static` UI closure without copying the JPEG.
    // The closure takes the bytes; a failed post puts them back for Channel.
    let slot = Arc::new(Mutex::new(Some(wire)));
    let slot_ui = Arc::clone(&slot);
    let camera_id = camera_id.to_string();
    let (tx, rx) = mpsc::sync_channel(1);

    let dispatched = window.with_webview(move |webview| {
        let Some(bytes) = slot_ui.lock().ok().and_then(|mut g| g.take()) else {
            let _ = tx.send(PostResult::Fallback);
            return;
        };
        let result = post_on_ui(&webview, &bytes, &camera_id, seq);
        if result != PostResult::Sent {
            if let Ok(mut g) = slot_ui.lock() {
                *g = Some(bytes);
            }
        }
        let _ = tx.send(result);
    });

    if dispatched.is_err() {
        return slot.lock().ok().and_then(|mut g| g.take());
    }

    match rx.recv_timeout(UI_POST_WAIT) {
        Ok(PostResult::Sent) => None,
        Ok(_) => slot.lock().ok().and_then(|mut g| g.take()),
        Err(_) => {
            // Timed out. If the closure has not taken the bytes, Channel them
            // so a late closure sees an empty slot and does not double-send.
            if let Some(bytes) = slot.lock().ok().and_then(|mut g| g.take()) {
                return Some(bytes);
            }
            match rx.recv_timeout(UI_POST_WAIT) {
                Ok(PostResult::Sent) => None,
                Ok(_) => slot.lock().ok().and_then(|mut g| g.take()),
                Err(_) => None,
            }
        }
    }
}

/// Host view of one `CreateSharedBuffer` mapping. `Close` runs on drop so every
/// return path unmaps the host side; COM `Release` follows when the interface drops.
#[cfg(windows)]
struct HostSharedBuffer {
    inner: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2SharedBuffer,
    closed: bool,
}

#[cfg(windows)]
impl HostSharedBuffer {
    fn close_now(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        // SAFETY: called on the WebView2 UI thread while `inner` is still alive.
        // `Close` unmaps the host view; the script mapping lives until `releaseBuffer`.
        if let Err(e) = unsafe { self.inner.Close() } {
            tracing::debug!("SharedBuffer Close failed: {e}");
        }
    }
}

#[cfg(windows)]
impl Drop for HostSharedBuffer {
    fn drop(&mut self) {
        self.close_now();
    }
}

/// Create, fill, post, and host-`Close` one shared buffer. UI thread only.
#[cfg(windows)]
fn post_on_ui(
    webview: &tauri::webview::PlatformWebview,
    wire: &[u8],
    camera_id: &str,
    seq: u64,
) -> PostResult {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Environment12, ICoreWebView2_17, COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY,
    };
    use windows::core::{Interface, HSTRING};

    let env12 = match webview.environment().cast::<ICoreWebView2Environment12>() {
        Ok(env) => env,
        Err(e) => {
            mark_unavailable(&format!("ICoreWebView2Environment12 QI failed: {e}"));
            return PostResult::Unavailable;
        }
    };

    // PlatformWebview has no `webview()` accessor. The core interface is on the controller.
    // SAFETY: `with_webview` runs this on the WebView2 UI thread. The controller
    // COM pointer stays alive for the duration of this call.
    let core = match unsafe { webview.controller().CoreWebView2() } {
        Ok(core) => core,
        Err(e) => {
            tracing::debug!("CoreWebView2() failed: {e}");
            return PostResult::Fallback;
        }
    };
    let wv17 = match core.cast::<ICoreWebView2_17>() {
        Ok(wv) => wv,
        Err(e) => {
            mark_unavailable(&format!("ICoreWebView2_17 QI failed: {e}"));
            return PostResult::Unavailable;
        }
    };

    // SAFETY: UI thread; `env12` is a live Environment12 interface. `CreateSharedBuffer`
    // returns a new mapping of `wire.len()` bytes or an error.
    let created = match unsafe { env12.CreateSharedBuffer(wire.len() as u64) } {
        Ok(buffer) => buffer,
        Err(e) => {
            mark_unavailable(&format!(
                "CreateSharedBuffer({} bytes) failed: {e}",
                wire.len()
            ));
            return PostResult::Unavailable;
        }
    };
    let mut buffer = HostSharedBuffer {
        inner: created,
        closed: false,
    };

    // SAFETY: `with_webview` runs this on the WebView2 UI thread. The controller,
    // environment, and buffer COM pointers stay alive until we return. `CreateSharedBuffer`
    // sized the mapping to `wire.len()` bytes; `Buffer()` is valid until `Close()`.
    // Copy then post then host-Close before the closure returns. The script keeps the
    // mapping until `releaseBuffer`.
    let posted = unsafe {
        let mut ptr: *mut u8 = std::ptr::null_mut();
        if let Err(e) = buffer.inner.Buffer(&mut ptr) {
            mark_unavailable(&format!("SharedBuffer::Buffer failed: {e}"));
            return PostResult::Unavailable;
        }
        if ptr.is_null() {
            mark_unavailable("SharedBuffer::Buffer returned null");
            return PostResult::Unavailable;
        }
        std::ptr::copy_nonoverlapping(wire.as_ptr(), ptr, wire.len());
        let json = HSTRING::from(additional_json(camera_id, seq));
        wv17.PostSharedBufferToScript(
            &buffer.inner,
            COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY,
            &json,
        )
    };
    buffer.close_now();

    match posted {
        Ok(()) => {
            mark_posted();
            PostResult::Sent
        }
        Err(e) => {
            mark_unavailable(&format!("PostSharedBufferToScript failed: {e}"));
            PostResult::Unavailable
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_defaults_on_and_honors_off_tokens() {
        assert!(shared_buffer_enabled_setting(None));
        assert!(shared_buffer_enabled_setting(Some("")));
        assert!(shared_buffer_enabled_setting(Some("  ")));
        assert!(shared_buffer_enabled_setting(Some("1")));
        assert!(shared_buffer_enabled_setting(Some("on")));
        for off in ["0", "off", "false", "no", "channel", "OFF", " Channel "] {
            assert!(!shared_buffer_enabled_setting(Some(off)), "{off}");
        }
    }

    #[test]
    fn attempt_requires_windows_setting_and_runtime() {
        assert!(!should_attempt_shared_buffer(false, false));
        assert!(!should_attempt_shared_buffer(true, true));
        assert_eq!(should_attempt_shared_buffer(true, false), cfg!(windows));
    }

    #[test]
    fn additional_json_is_cam_and_seq() {
        let raw = additional_json("cam-1", 7);
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["cam"], "cam-1");
        assert_eq!(v["seq"], 7);

        let quoted = additional_json("a\"b", 1);
        let v: serde_json::Value = serde_json::from_str(&quoted).unwrap();
        assert_eq!(v["cam"], "a\"b");
        assert_eq!(v["seq"], 1);
    }
}
