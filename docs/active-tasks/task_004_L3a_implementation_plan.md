# 004-L3a implementation plan

## Host

1. Forwarder still takes one frame from the size-1 ring.
2. If `should_attempt_now()` (Windows, `ARGUS_SHARED_BUFFER` not off, QI not latched), `spawn_blocking` + `WebviewWindow::with_webview` so COM runs on the UI thread and the tokio worker is not blocked inside the wait.
3. `environment().cast::<ICoreWebView2Environment12>().CreateSharedBuffer(len)`.
4. `controller().CoreWebView2().cast::<ICoreWebView2_17>().PostSharedBufferToScript(READ_ONLY, {"cam","seq"})`.
5. Copy AFPk into `Buffer()`, then host `Close()`. One-shot; no reused slot.
6. QI / create / post failure latches off and the same `Vec<u8>` is `Channel::send`’d. Missing window does not latch.

## Frontend

1. One `chrome.webview` `sharedbufferreceived` listener. Route on `additionalData.cam`.
2. Handler returns a promise that settles when `createImageBitmap` settles (L0a still drops frames while a decode is in flight).
3. `releaseBuffer` in a `finally` after that promise, or immediately when the frame is dropped or unroutable.
4. JPEG bytes are copied into a `Blob` before the handler returns control to the releaser. The frame ref does not keep a view of the shared mapping.

## Fallback

`start_video` / preview still take `Channel<Vec<u8>>`. The channel is used only when the shared-buffer post does not consume the frame.
