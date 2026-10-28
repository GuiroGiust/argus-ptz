# Bug B-005 — nokhwa webcam enumeration fails: `input-msmf` feature not enabled

**Status:** Fixed
**Priority:** Medium
**Component:** `src-tauri/src/services/discovery_service.rs`, `src-tauri/Cargo.toml`
**Opened:** 2026-06-13
**Closed:** 2026-06-13

---

## Description

The webcam enumeration via `nokhwa::query(ApiBackend::Auto)` fails silently during discovery scans. The scan runs but never finds any webcam devices. The log reveals two errors:

1. `"No suitable Backends available. Perhaps you meant to enable one of the backends such as 'input-msmf'?"`
2. `"This operation is not supported by backend Auto."`

## Expected Behavior

Webcam enumeration should discover connected UVC cameras and emit `device-discovered` events with `CameraProtocol::Uvc`.

## Actual Behavior

`nokhwa::query()` returns an error: `NokhwaError::BackendNotSupported` because the `input-msmf` cargo feature was not enabled when adding `nokhwa` as a dependency. The discovery service logs a warning and skips webcam enumeration entirely.

## Steps to Reproduce

1. Launch the application
2. Navigate to Settings → click "Scan"
3. Webcams are not listed in the results
4. Check application logs for the nokhwa backend error

## Environment

- OS: Windows 11
- Build: debug/dev
- Controller/Camera: Any USB webcam

## Analysis

The `nokhwa` crate requires explicit cargo feature flags to enable platform-specific backends:
- Windows: `input-msmf` (Media Foundation)
- Linux: `input-v4l`
- macOS: `input-avfoundation`

`ApiBackend::Auto` defers to the platform-appropriate backend at runtime, but if the corresponding feature isn't compiled in, the backend is unavailable and `query()` returns an error.

## Fix

Added `features = ["input-msmf"]` to the `nokhwa` dependency in `Cargo.toml`. This enables the MediaFoundation backend on Windows, which is what `ApiBackend::Auto` selects at runtime. `cargo build` passes with 0 errors.
