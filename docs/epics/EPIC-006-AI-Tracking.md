# EPIC-006 - AI Tracking & Auto-Framing

**Status:** Planned  
**Priority:** Low  
**Estimated Effort:** 3 weeks  
**Dependencies:** EPIC-001, EPIC-002, EPIC-004  
**Last Updated:** 2026-06-06

## Description
This epic integrates machine learning capabilities to detect and track subjects within camera feeds. It implements the `TrackingService` trait using ONNX Runtime (`ort` crate) or Python sidecar scripts. It creates a closed-loop PID controller to adjust pan/tilt/zoom speeds, keeping subjects framed based on target sizing ratios and dead-bands, and builds a real-time SVG bounding box overlay on the React frontend.

## User Stories

### US-006-1: AI Detection & Tracking Service
**As a** camera operator  
**I want** the system to detect and track human subjects in the camera video feed  
**So that** camera pan, tilt, and zoom can follow subjects automatically without manual control.

**Acceptance Criteria:**
- [ ] `TrackingService` compiles and runs model inferences at >20 FPS.
- [ ] Detects human bounding boxes using YOLOv8-nano or equivalent networks.
- [ ] Option to utilize local GPU acceleration (DirectML/CUDA) via `ort`.
- [ ] Fallback support for Python JSON-RPC stdin/stdout sidecars.

**Tasks:**

**Task 1.1 - Implement TrackingService Trait & ONNX Inference**
- Description: Configure model weights, set up the `ort` crate workspace, and run inference loops on incoming frame streams.
- Files to create/modify: `src-tauri/src/services/tracking_service.rs` (new file)
- Dependencies: EPIC-001, EPIC-004
- Acceptance: Inference logs verify object bounding box detections on incoming frames.
- Estimated effort: M

**Task 1.2 - Establish Python Sidecar Alternative**
- Description: Provide launch scripting to start a python helper script to run detections when ONNX DLL bindings are missing.
- Files to create/modify: `src-tauri/src/services/tracking_sidecar.rs` (new file)
- Dependencies: Task 1.1
- Acceptance: Executable starts and parses stdout frames.
- Estimated effort: M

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
