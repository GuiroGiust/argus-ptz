# EPIC-004 - Video Capture & NDI Foundation

**Status:** ✅ Complete (MVP US-004-1…3 + residual US-004-4…5 + PiP layout)  
**Priority:** High  
**Estimated Effort:** 3 weeks (MVP) + residual hardening  
**Dependencies:** EPIC-001, EPIC-002, EPIC-003 (discovery/UVC enum)  
**Last Updated:** 2026-11-10  
**Skills:** Real-time Video Engineer · NDI Integration Specialist · Tauri Rust Architect · React + Zustand UI Engineer · Testing & QA Specialist  
**As-built decisions:** [design-decisions-epic-004.md](../architecture/design-decisions-epic-004.md)

## Description

Live UVC video in the camera grid via **nokhwa** (dedicated `std::thread`), **ring buffer size 1**, Tauri IPC **Channel** (afpk binary hot path; no legacy DTO), and canvas **`CameraFeed`** (`requestAnimationFrame`, no per-frame React state). Per-cell resolution via ResizeObserver + camera re-open; idle thumbnail pacing (≤2 FPS); NDI video receive MVP is live; only RTMP is Coming Soon.

## MVP delivered (US-004-1 … US-004-3)

| Area | As-built |
|------|----------|
| `video/` | `traits`, `frame` (+ ring), `manager`, `uvc_source`, `scale` (decode-scale on small cells: `mjpeg_source.rs:18`, `uvc_source.rs:18`), stubs |
| Commands | `start_video`, `stop_video`, `list_webcam_devices`, `get_webcam_resolutions`, `set_camera_desired_resolution`, `set_camera_capture_mode` |
| UI | `CameraFeed`, `CameraGrid`, `useCameraCellSize`, `useOperatorIdle`; NDI enabled, RTMP disabled (Coming Soon) in form |
| Lifecycle | **Self-managed** per feed (not store-orchestrated) — see design decision §2 |
| Scale | **Camera re-open** to Closest MJPEG; `scale_rgba` tested only |
| Transport | **JSON Channel** (integer array for bytes) — **not** final binary path |

### Acceptance — MVP stories

**US-004-1**
- [x] `VideoSource` + `VideoManager` sessions  
- [x] UVC capture on dedicated thread, ring size 1  
- [x] Frames over Channel (afpk binary hot path; dto leftover → **US-004-4 / 4.6**)  
- [x] Canvas rAF `CameraFeed`  
- [x] Grid in AppShell  
- [ ] First frame &lt;1s verified on hardware (**004-4.8-HW**)  

**US-004-2**
- [x] ResizeObserver → `set_camera_desired_resolution` (fix W×H → **004-4.2**)  
- [x] Resolution path via re-open (software fallback → **004-4.5**)  
- [x] Idle → Thumbnail pacing; active stays Live  
- [ ] 4-cam &lt;250 MB verified (**004-4.8-HW**; afpk binary is the hot path, dto leftover — [video-binary-ipc-design.md](../architecture/video-binary-ipc-design.md))  

**US-004-3**
- [x] NDI video receive MVP is live; only RTMP is Coming Soon + architecture note  

---

## Residual story: US-004-5 Config “Test Video” Preview

**As a** camera operator  
**I want** a low-resolution preview from **Test Video** on the Camera Configuration screen  
**So that** I can verify the UVC device before saving or leaving Settings.

**Epic placement:** **EPIC-004** (uses `start_video` / Channel / canvas). **Not EPIC-005.**

**Acceptance Criteria:**
- [x] Test Video starts a short-lived low-res stream (≤320×180 @ ≤10 FPS) from current form UVC settings (draft device index/name OK).
- [x] Inline preview canvas updates live; Stop / unmount / second click stops capture.
- [x] Errors surface in the Test Video result area (device busy, bad index, non-UVC).
- [x] Does not leave an orphan session when leaving Settings (`stop_video_preview` on unmount).

**Tasks:**

| ID | Name | Effort | Artifacts |
|----|------|--------|-----------|
| **5.1** | Config Test Video low-res preview | M | `task_004_5.1.md` |

**Dependencies:** Working UVC pipeline (MVP); benefits from B-022 / 004-4.x transport fixes if preview still black.

---

## Residual story: US-004-4 Hardening, Bugs & Transport

**As a** camera operator / system  
**I want** correct protocol wiring, clean session lifecycle, honest status, efficient frames, and verified budgets  
**So that** multi-camera preview is reliable and meets spec targets.

**Acceptance Criteria:**
- [x] Video protocol strings normalized; form-saved UVC cameras start feeds  
- [x] Desired resolution uses cell width **and** height (clamped per spec)  
- [x] Stopping video cancels the Channel forwarder promptly (no orphan tasks)  
- [x] Camera status reflects Streaming/Error; `video-error` emitted on fatal capture failure  
- [x] When device Closest res still exceeds desired by threshold, software scale (or equivalent) reduces payload  
- [x] Live frames use afpk binary on the hot path (`to_binary_wire` → `parseBinaryFrame`, no DTO conversion)  
- [x] `get_webcam_resolutions` returns device-backed formats when available  
- [x] Manual verification **scaffold** recorded (`docs/verification/epic-004-residual.md`)
- [ ] **Hardware** measurements recorded (**004-4.8-HW**) — first frame, 1/4-cam memory, idle thumbnail
- [x] Binary IPC design documented (TODO-Tauri-IPC-binary → [video-binary-ipc-design.md](../architecture/video-binary-ipc-design.md)); afpk binary is the hot path (no legacy DTO)

### Residual tasks (execution order)

```
4.1 (protocol) ─┬─► 4.2 (cell size)  ─┐
4.3 (forwarder) ┤                     ├─► 4.5 (scale fallback) ─► 4.6 (transport) ─► 4.8 (verify)
4.4 (status)    ┘                     │
4.7 (resolutions) ────────────────────┘  (can parallel after 4.1)
```

| ID | Name | Effort | Deps | Skill | Artifacts |
|----|------|--------|------|-------|-----------|
| **4.1** | Protocol string SSOT (`UVC`/`Uvc`/…) | S | MVP | React + Rust | `task_004_4.1.md` |
| **4.2** | Cell size width×height clamp | S | MVP | React UI | `task_004_4.2.md` |
| **4.3** | Channel forwarder cancellation | M | MVP | Tauri Rust Architect | `task_004_4.3.md` |
| **4.4** | Streaming/Error status + `video-error` | M | MVP | Tauri + React | `task_004_4.4.md` |
| **4.5** | Software scale fallback when Closest fails | M | 4.2 | Real-time Video | `task_004_4.5.md` |
| **4.6** | Efficient frame transport (binary preferred) | L | 4.3, 4.5* | Real-time Video | `task_004_4.6.md` |
| **4.7** | Real `get_webcam_resolutions` | S | MVP | Real-time Video | `task_004_4.7.md` |
| **4.8** | Manual verification doc scaffold | S | 4.1–4.6† | Testing / QA | `task_004_4.8.md` ✅ scaffold |
| **4.8-HW** | Operator HW budgets + residual checklist | S | 4.1–4.7 | Testing / QA | `task_004_4.8_hw.md` **open** |
| **B.0** | Binary IPC design (TODO-Tauri-IPC-binary) | S | — | Real-time Video | `task_004_B.0.md` ✅ design |
| **B.1+** | Binary IPC implement (gated) | M–L | 4.8-HW fail | Real-time Video | see design doc |

\*4.6 can start after 4.3; integrating scale output formats is easier after 4.5.  
†4.8 scaffold may run partial checks earlier; full multi-cam budget = **4.8-HW**.

### Historical MVP tasks (complete)

| Task | Status |
|------|--------|
| 1.1–1.5, 2.1–2.3, 3.1 | Complete — see `docs/active-tasks/task_004_1.*` … `task_004_3.1*` |

**Note:** Some MVP task checklists still say “binary frames” or “store lifecycle”. **As-built truth** is design-decisions + this residual story; do not re-open 1.x/2.x for doc nits—fix in 4.x.

---

## Verification Plan

### Automated
- Existing: ring buffer, `scale_rgba`, stubs  
- Add with residual tasks: forwarder stop, protocol normalize unit/helpers, transport parse round-trip  

### Manual (004-4.8)
1. Form-created UVC camera shows live feed (4.1)  
2. Resize window → desired W/H logs match cell (4.2); frames shrink or re-open (4.5)  
3. Rapid nav away/back → no leaked tasks / runaway CPU (4.3)  
4. Status pill green when Streaming; error path red (4.4)  
5. Task Manager 1-cam and 4-cam after 4.6  
6. Idle 30s → low FPS; activity restores  

### Performance budgets (spec §8) — target after 4.6
| Metric | Target |
|--------|--------|
| Memory + 1 UVC ~640×480 | &lt;130 MB preferred |
| Memory + 4 UVC grid | &lt;250 MB total |
| First frame | &lt;1 s |
| Frame backlog | 0 (ring size 1) |

## Out of scope (later epics)
- Real NDI receive/send / PTZ-over-NDI  
- Real RTMP / ffmpeg  
- WebCodecs + shared memory (possible evolution of 4.6 / binary design phase P3)  
- AI overlays (EPIC-006)  

## Open residual (post-MVP, tracked)

| Item | Doc | Status |
|------|-----|--------|
| HW memory / first-frame / idle | `task_004_4.8_hw.md`, `verification/epic-004-residual.md` | **Open** |
| Binary IPC | `architecture/video-binary-ipc-design.md` | Design done; implement gated |
