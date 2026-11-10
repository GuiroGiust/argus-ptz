# Task 004-L3a — WebView2 SharedBuffer AFPk

**Status:** Implemented  
**Epic:** EPIC-004  
**Created:** 2026-10-28  

## Scope

Windows live frames post one packed AFPk buffer through WebView2 SharedBuffer. QI failure, non-Windows, and `ARGUS_SHARED_BUFFER=0|off|false|no|channel` keep `Channel<Vec<u8>>` raw AFPk.

## Out of scope

Capture / NDI rewrite, WebCodecs, memory-budget doc rewrite, claiming zero-copy past ImageBitmap.

## Done when

- Host: `with_webview` → `ICoreWebView2Environment12::CreateSharedBuffer` → copy AFPk → `ICoreWebView2_17::PostSharedBufferToScript(READ_ONLY, {cam,seq})` → host `Close()`.
- Page: `sharedbufferreceived` → `getBuffer()` → `parseBinaryFrame` / ImageBitmap, one decode in flight, `releaseBuffer` after that decode settles.
- Touched Rust tests and frontend unit tests pass on this agent. Windows COM is typechecked when the MSVC target is available. Private-byte remasure is an operator step (release build, idle → 1 cam → 2 cam).
