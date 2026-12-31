# EPIC-006 - AI Tracking & Auto-Framing

**Status:** In Progress (US-006-1 implemented; US-006-2/3 open)  
**Priority:** Low  
**Estimated Effort:** 3 weeks  
**Dependencies:** EPIC-001, EPIC-002, EPIC-004  
**Last Updated:** 2026-06-06

## Description
This epic integrates machine learning capabilities to detect and track subjects within camera feeds. It implements the `TrackingService` trait using ONNX Runtime (`ort` crate) or Python sidecar scripts. It creates a closed-loop PID controller to adjust pan/tilt/zoom speeds, keeping subjects framed based on target sizing ratios and dead-bands, and builds a real-time SVG bounding box overlay on the React frontend.

## User Stories

### US-006-1: AI Detection & Tracking Service (model-agnostic)
**As a** camera operator  
**I want** the system to detect and track human subjects in the camera video feed, with the detection model replaceable later  
**So that** camera pan, tilt, and zoom can follow subjects automatically, and a better or differently licensed model can be adopted without rewriting tracking code.

**Acceptance Criteria:**
- [x] A `Detector` trait in Rust returns person/object boxes for a frame. The trait and `Detection` type name no model, runtime, or vendor.
- [ ] `TrackingService` runs detection at >20 FPS on the target laptop (needs-laptop), and inference stays < 30 ms / frame (ROADMAP Phase 6).
- [x] The active model is chosen by a descriptor file. Swapping to another ONNX model of a supported decoder family needs only a descriptor/config change, no code change or rebuild.
- [x] Output decoders are pluggable by descriptor `decoder` kind: `yolo_anchor_free` (raw YOLOX-style head with objectness), `nanodet_gfl` (NanoDet-Plus distribution head; needed for the fallback model), `yolo_e2e` (NMS-free `(N, K, 6)` output), `detr_set` (labels/boxes/scores set output).
- [x] Execution provider is configurable: `cpu`, `directml`, `cuda`. If the chosen GPU provider fails to register or run, the detector falls back to CPU and logs the reason once.
- [x] GPU provider output is checked against CPU output on first load for the active model (same boxes within tolerance); on mismatch, fall back to CPU. (D-FINE-N on DirectML is reported wrong: https://github.com/Peterande/D-FINE/issues/327.)
- [x] The Python JSON-RPC stdin/stdout sidecar is a `Detector` implementation behind the same trait, used when the ONNX runtime library is missing or fails to load.
- [x] Shipped default descriptor points at **YOLOX-Tiny (416)**; fallback descriptor points at **NanoDet-Plus-m (416)**. Both Apache-2.0. Ultralytics weights (AGPL-3.0) are not shipped unless Guiro decides on licensing.
- [x] Detections are returned as normalized boxes (0.0-1.0 of frame width/height) so `tracking_geometry.rs` (`BoundingBox`, `union_box`) and the PID loop do not depend on model input size.
- [x] Memory: the runtime and model load only when tracking is enabled and unload when it is disabled. SPEC §8.1 (< 250 MB with 4 cameras) is unchanged and must be re-measured with tracking on (needs-laptop, argus-perf).

**Model descriptor (example shape, JSON or TOML):**
```json
{
  "id": "default",
  "backend": "onnx",
  "model_path": "models/detector-default.onnx",
  "input": { "width": 416, "height": 416, "layout": "nchw", "color": "bgr", "resize": "letterbox", "pad_value": 114, "scale": 1.0, "mean": [0, 0, 0], "std": [1, 1, 1] },
  "decoder": { "kind": "yolo_anchor_free", "decoded_in_model": false, "strides": [8, 16, 32], "nms_iou": 0.45 },
  "classes": { "person_ids": [0], "keep_ids": [0] },
  "thresholds": { "confidence": 0.5 },
  "execution_provider": ["directml", "cpu"]
}
```
- `backend`: `onnx` or `sidecar`.
- class ids differ by export (e.g. D-FINE COCO person = 0, RF-DETR person = 1), so `person_ids` lives in the descriptor.
- a descriptor that fails validation (missing file, unknown decoder, bad input size, person id outside class map) is rejected with a clear error; tracking stays off rather than guessing.

**Tasks:**

**Task 1.1 - Define the Detector Trait & Detection Types**
- Description: Add `trait Detector: Send { fn detect(&mut self, frame: &Frame) -> Result<Vec<Detection>, DetectorError>; }` with `Detection { bbox: NormalizedBox, class_id: u32, confidence: f32 }`, plus a `MockDetector` for tests. Reuse or convert to `tracking_geometry::BoundingBox`.
- Files to create/modify: `src-tauri/src/services/detector/mod.rs` (new), `src-tauri/src/services/mod.rs`
- Dependencies: EPIC-001, EPIC-004
- Acceptance: `MockDetector` drives the tracking path in tests with no model loaded.
- Estimated effort: S

**Task 1.2 - Model Descriptor Parse & Validation**
- Description: Load and validate the descriptor (fields above), resolve `model_path` relative to the app resources dir, and expose the shipped default and fallback descriptors.
- Files to create/modify: `src-tauri/src/services/detector/descriptor.rs` (new), `src-tauri/resources/tracking/*.json` (new)
- Dependencies: Task 1.1
- Acceptance: valid descriptors parse; invalid ones fail with a named error.
- Estimated effort: S

**Task 1.3 - Pluggable Output Decoders & Preprocessing**
- Description: Letterbox/resize, color and normalization from the descriptor; decoders `yolo_anchor_free`, `nanodet_gfl`, `yolo_e2e`, `detr_set`; confidence filter, class filter, NMS where the decoder needs it; map boxes back to normalized frame coordinates.
- Files to create/modify: `src-tauri/src/services/detector/preprocess.rs` (new), `src-tauri/src/services/detector/decoders/*.rs` (new)
- Dependencies: Task 1.2
- Acceptance: fixed output tensors decode to expected boxes in unit tests.
- Estimated effort: M

**Task 1.4 - ONNX Detector (`ort`) with Execution-Provider Fallback**
- Description: `OrtDetector` builds a session from the descriptor, tries providers in the descriptor order, falls back to CPU, runs the CPU-vs-GPU sanity check, and calls the chosen decoder. Use `load-dynamic` so a missing `onnxruntime.dll` does not stop app start.
- Files to create/modify: `src-tauri/src/services/detector/ort_detector.rs` (new), `src-tauri/Cargo.toml`
- Dependencies: Task 1.3
- Acceptance: inference logs verify object bounding box detections on incoming frames; provider fallback is logged.
- Estimated effort: M

**Task 1.5 - Python Sidecar Detector**
- Description: `SidecarDetector` implements `Detector`, starts the python helper when OrtDetector load fails (runtime missing or session build failure on all providers), and exchanges frames/results as JSON-RPC over stdin/stdout. Sidecar output is converted to the same normalized `Detection` list.
- Files to create/modify: `src-tauri/src/services/detector/sidecar_detector.rs` (new)
- Dependencies: Task 1.1
- Acceptance: helper starts, frames are parsed, and results match the `Detection` shape used by the ONNX path.
- Estimated effort: M

**Task 1.6 - TrackingService Wiring & Model Selection**
- Description: `TrackingService` owns a `Box<dyn Detector>` picked by config (`backend` + descriptor id), feeds latest frames only (drop stale frames), filters to person detections, and passes boxes to US-006-2.
- Files to create/modify: `src-tauri/src/services/tracking_service.rs` (new file)
- Dependencies: Tasks 1.4, 1.5
- Acceptance: changing the descriptor id switches models with no code change.
- Estimated effort: S

**Done-when tests (Linux, no hardware, no model download):**
- [x] `mock_detector_feeds_tracking`: `MockDetector` returns fixed boxes; `TrackingService` emits them unchanged.
- [x] `decode_yolo_anchor_free_fixed_tensor`, `decode_nanodet_gfl_fixed_tensor`, `decode_yolo_e2e_fixed_tensor`, `decode_detr_set_fixed_tensor`: fixed tensors decode to expected normalized boxes, classes, scores.
- [x] `letterbox_maps_boxes_back_to_frame`: padded resize round-trips box coordinates.
- [x] `descriptor_parse_valid` and `descriptor_reject_invalid` (unknown decoder, zero input size, person id out of range, missing model path).
- [x] `swap_model_by_config`: two descriptors with different decoder kinds and input sizes, same `MockDetector`/fake session, produce the same normalized box for the same scene; no code change between them.
- [x] `provider_fallback_to_cpu`: a provider list whose first entry is unavailable selects CPU (provider registry stubbed).
- [x] `sidecar_detector_parses_response`: canned JSON-RPC lines decode to `Detection`s.
- [x] gates: `cargo test --lib` on Linux, `npx tsc --noEmit`, `npx vitest run`.

**Needs-laptop checks (not box-verifiable):**
- [ ] >20 FPS and < 30 ms / frame for default and fallback descriptors on CPU and DirectML.
- [ ] working-set delta with tracking on, 1 and 4 cameras, stays within SPEC §8.1 (budget unchanged).

**Memory note:** `onnxruntime.dll` is 14.2 MB (CPU build) / 17.3 MB (DirectML build) on disk, plus `DirectML.dll` 18.5 MB; default YOLOX-Tiny ONNX is 20.2 MB, fallback NanoDet-Plus-m ONNX 3.8 MB, D-FINE-N ONNX 15.3 MB (sources in the eval). Runtime working-set cost is not published; measure it. Load one session shared across cameras, keep one pending frame, and unload on tracking off.

---

### US-006-2: PID Auto-Framing Control Loop
**As a** system  
**I want** to calculate speed corrections using a PID algorithm  
**So that** the camera moves smoothly to keep the tracked subject centered.

**Acceptance Criteria:**
- [ ] PID controller tracks error variables (distance of subject from center).
- [ ] Implements dead-band zone (20% central region ignores small corrections).
- [ ] Multi-person mode computes a union bounding box.
- [ ] Proportional speed dampening prevents aggressive camera jitter.

**Tasks:**

**Task 2.1 - Build Rust PID Controller Math**
- Description: Implement the proportional-integral-derivative math loops with customizable gains ($K_p$, $K_i$, $K_d$).
- Files to create/modify: `src-tauri/src/services/pid_controller.rs` (new file)
- Dependencies: EPIC-002
- Acceptance: Mathematical simulations verify target speed outputs dampening as errors reduce.
- Estimated effort: S

---

### US-006-3: Tracking Overlay UI
**As a** camera operator  
**I want** to see detection boxes overlaid on the video and adjust tracking settings  
**So that** I can monitor model confidence and target framing ratios.

**Acceptance Criteria:**
- [ ] React SVG overlay displays bounding box boxes on top of canvas feeds.
- [ ] Controls customize detection confidence thresholds (0.0 - 1.0).
- [ ] Toggle buttons activate/deactivate tracking modes.

**Tasks:**

**Task 3.1 - Build TrackingOverlay SVG Component**
- Description: Overlay SVG boxes matching detection boundaries over the `CameraFeed` canvas.
- Files to create/modify: `src/components/camera/camera-overlay.tsx`
- Dependencies: EPIC-004
- Acceptance: Bounding boxes render accurately over target subjects in real time.
- Estimated effort: S

---

## Verification Plan

### Self-Annealing & Constraints
- **Self-Annealing:** If failures occur, diagnose honestly, fix the root cause, and update documentation (ROADMAP or Spec).
- **Performance:** Respect the memory budget (<250 MB) and latency targets (<100ms PTZ).


### Automated Tests
- **PID Stability:** Simulation checks verifying control gains stabilize within 2 seconds.
- **Inference Speed:** Benchmark tests checking model inference runs under 30ms.

### Manual Verification
1. **Target Tracking:** Toggle auto-tracking, walk in front of camera, and confirm gimbal rotates to center your body.
2. **Overlay Boxes:** Verify that boxes render only when confidence scores exceed threshold values.
