# Task 004-L3a — WebView2 SharedBuffer AFPk (revive #5)

**Status:** Implemented  
**Epic:** EPIC-004  
**Created:** 2026-10-28  
**Revived:** 2026-12-31  

## Scope

Windows live frames post one packed AFPk buffer through WebView2 SharedBuffer. QI failure, non-Windows, and `ARGUS_SHARED_BUFFER=0|off|false|no|channel` keep `Channel<Vec<u8>>` raw AFPk.

Re-apply PR #5 onto current main: session pump fan-out, leases, pop-out owner windows, and the settings preview stay as on main. SharedBuffer posts to the subscriber's owner webview (`main` or `popout`).

## Out of scope

Capture / NDI rewrite, WebCodecs, FRAME-PATH-PERF, memory-budget doc rewrite, claiming zero-copy past ImageBitmap.

## Done when

- Host: `with_webview` → `ICoreWebView2Environment12::CreateSharedBuffer` → copy AFPk → `ICoreWebView2_17::PostSharedBufferToScript(READ_ONLY, {cam,seq})` → host `Close()`.
- Page: `sharedbufferreceived` → `getBuffer()` → `parseBinaryFrame` / ImageBitmap, one decode in flight, `releaseBuffer` after that decode settles.
- Touched Rust tests and frontend unit tests pass. Windows COM is typechecked when the MSVC target is available. Private-byte remeasure is an operator step (release build, idle → 1 cam → 2 cam).
