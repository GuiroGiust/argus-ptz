# Tracking models (US-006-1)

Descriptors in this folder point at ONNX files under `models/`. Weights are **not** committed.

| Descriptor | Model | License | File |
|---|---|---|---|
| `default.json` | YOLOX-Tiny 416 | Apache-2.0 | `models/yolox_tiny.onnx` |
| `fallback.json` | NanoDet-Plus-m 416 | Apache-2.0 | `models/nanodet-plus-m_416.onnx` |

Ultralytics / AGPL weights are not used.

## Fetch

From the repo root:

```bash
bash src-tauri/resources/tracking/fetch-models.sh
```

The script downloads the official release assets and checks SHA-256:

- YOLOX-Tiny: `427cc366d34e27ff7a03e2899b5e3671425c262ea2291f88bb942bc1cc70b0f7`
- NanoDet-Plus-m 416: `59d2f166088889c902f523bf08079391993491324f0d84847e3c4016a8f7cc3d`

## ONNX Runtime

`OrtDetector` loads the ONNX Runtime shared library at runtime (`ort` `load-dynamic`). Set `ORT_DYLIB_PATH` to `onnxruntime.dll` / `libonnxruntime.so`, or place the library next to the app. DirectML needs a DirectML build of ONNX Runtime plus `DirectML.dll` on Windows. CUDA needs the CUDA EP libraries.

If the runtime library is missing or fails to load, tracking uses `sidecar_detector.py` (JSON-RPC on stdin/stdout) when Python and `onnxruntime` are available.

If the model file is missing, tracking stays off and enable returns a clear error.
