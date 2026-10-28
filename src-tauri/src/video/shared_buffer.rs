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

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use tauri::AppHandle;

#[cfg(windows)]
const MAIN_WINDOW: &str = "main";

static UNAVAILABLE: AtomicBool = AtomicBool::new(false);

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

/// Post `wire` on the main webview. `None` means the script owns the frame.
/// `Some(wire)` means the caller must `Channel::send` it.
pub fn post_or_return(
    app: &AppHandle,
    wire: Vec<u8>,
    camera_id: String,
    seq: u64,
) -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        try_post(app, wire, camera_id, seq)
    }
    #[cfg(not(windows))]
    {
        let _ = (app, camera_id, seq);
        Some(wire)
    }
}

#[cfg(windows)]
fn try_post(app: &AppHandle, wire: Vec<u8>, camera_id: String, seq: u64) -> Option<Vec<u8>> {
    use std::sync::{Arc, Mutex};
    use tauri::Manager;

    if wire.is_empty() {
        return Some(wire);
    }

    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return Some(wire);
    };

    // Share the buffer with the `'static` UI closure without copying the JPEG.
    // If `with_webview` never runs the closure, `wire` stays here for Channel.
    let slot = Arc::new(Mutex::new(Some(wire)));
    let slot_ui = Arc::clone(&slot);

    let dispatched = window.with_webview(move |webview| {
        let Some(bytes) = slot_ui.lock().ok().and_then(|mut g| g.take()) else {
            return;
        };
        let result = post_on_ui(&webview, &bytes, &camera_id, seq);
        if result != PostResult::Sent {
            if let Ok(mut g) = slot_ui.lock() {
                *g = Some(bytes);
            }
        }
    });

    if dispatched.is_err() {
        return slot.lock().ok().and_then(|mut g| g.take());
    }

    slot.lock().ok().and_then(|mut g| g.take())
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

    let buffer = match unsafe { env12.CreateSharedBuffer(wire.len() as u64) } {
        Ok(buffer) => buffer,
        Err(e) => {
            mark_unavailable(&format!(
                "CreateSharedBuffer({} bytes) failed: {e}",
                wire.len()
            ));
            return PostResult::Unavailable;
        }
    };

    // SAFETY: `with_webview` runs this on the WebView2 UI thread. The controller,
    // environment, and buffer COM pointers stay alive until we return. `CreateSharedBuffer`
    // sized the mapping to `wire.len()` bytes; `Buffer()` is valid until `Close()`.
    // Copy then post then host-Close before the closure returns. The script keeps the
    // mapping until `releaseBuffer`.
    let posted = unsafe {
        let mut ptr: *mut u8 = std::ptr::null_mut();
        if let Err(e) = buffer.Buffer(&mut ptr) {
            let _ = buffer.Close();
            mark_unavailable(&format!("SharedBuffer::Buffer failed: {e}"));
            return PostResult::Unavailable;
        }
        if ptr.is_null() {
            let _ = buffer.Close();
            mark_unavailable("SharedBuffer::Buffer returned null");
            return PostResult::Unavailable;
        }
        std::ptr::copy_nonoverlapping(wire.as_ptr(), ptr, wire.len());
        let json = HSTRING::from(additional_json(camera_id, seq));
        let posted = wv17.PostSharedBufferToScript(
            &buffer,
            COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY,
            &json,
        );
        let closed = buffer.Close();
        posted.and(closed)
    };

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
