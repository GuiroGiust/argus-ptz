# Video Frame Binary IPC — Design (TODO-Tauri-IPC-binary)

**Status:** **Option B implemented** (packed AFPk). **L3a (revived 2026-12-31):** Windows posts that same AFPk blob through WebView2 SharedBuffer; `Channel<Vec<u8>>` stays the fallback. Not WebCodecs.  
**Epic:** EPIC-004 residual / post-MVP  
**Created:** 2026-07-16  
**Last Updated:** 2026-12-31  
**Skills:** Real-time Video Engineer · Tauri Rust Architect  
**Related:** `design-decisions-epic-004.md` §1 · `SPECIFICATION-TAURI.md` §5.1 · residual `004-4.6` (base64 interim shipped)

## Problem

Spec §5.1 prefers **raw binary** frames on Tauri `Channel` (or shared memory + WebCodecs). As-built residual ships:

```text
Channel<FramePacketDto>  →  JSON metadata + data_b64 (standard base64 of JPEG/RGBA)
```

| Format | Approx payload overhead | Status |
|--------|-------------------------|--------|
| JSON `number[]` pixels | ~3–4× | Removed (004-4.6) |
| Base64 in JSON DTO | ~1.33× + JSON string churn | **Current** |
| Packed binary / raw Channel bytes | ~1× | **This design** |
| Shared memory + WebCodecs | ~1× + HW decode | Spec progressive upgrade |

Base64 is good enough for many single-cam setups. Multi-cam memory/CPU (spec &lt;250 MB / 4 feeds) may still force a binary path — **only prove with task 004-4.8 HW measurements**.

---

## Goals

1. Zero base64 encode/decode on the hot path.  
2. Keep **ring buffer size 1** and self-managed `CameraFeed` lifecycle.  
3. Support **JPEG** (primary) and **RGBA** (software scale fallback).  
4. One SSOT header layout shared by Rust and TypeScript.  
5. Feature-flag or dual-path so rollback to base64 is possible during bring-up.

## Non-goals

- Redesigning NDI/RTMP stubs.  
- Full WebCodecs pipeline in the first binary cut (may be phase 2).  
- Changing UVC capture thread model (dedicated `std::thread` stays).

---

## Options evaluated

### Option A — Structured `Channel` with `Vec<u8>` payload field (preferred spike)

Tauri 2 IPC can serialize structs; investigate whether a field `data: Vec<u8>` on a Channel message is sent as **binary** rather than a JSON array (the MVP failure mode).

```rust
// Illustrative — confirm against current tauri version
#[derive(Clone, Serialize)]
struct FramePacketWire {
    camera_id: String,
    width: u32,
    height: u32,
    format: u8, // enum
    timestamp_ms: u64,
    data: Vec<u8>, // must not expand to number[]
}
```

| Pros | Cons |
|------|------|
| Minimal frontend change if Channel delivers `Uint8Array` | Must verify serde/IPC does not reintroduce number arrays |
| Same Channel lifecycle as today | Still copies through IPC |

**Spike criterion:** Inspect received JS type for `data`. If `Uint8Array` / ArrayBuffer → adopt. If `number[]` → reject Option A.

### Option B — Single packed `Channel<Vec<u8>>` frame blob

One buffer per frame:

```text
[magic 4][version 1][format 1][flags 2][width u16][height u16][stride u32][ts u64][payload…]
```

| Field | Size | Notes |
|-------|------|-------|
| magic | 4 | `b"AFPk"` (Argus Frame Packet) |
| version | 1 | `1` |
| format | 1 | 1=JPEG, 2=RGBA8, … |
| flags | 2 | reserved / thumbnail bit |
| width, height | 2+2 | pixels |
| stride | 4 | 0 for JPEG; row bytes for RGBA |
| timestamp_ms | 8 | capture or send time |
| payload | N | raw JPEG or RGBA |

Frontend: `DataView` parse header → `payload = buf.subarray(HEADER_SIZE)`.

| Pros | Cons |
|------|------|
| Explicit, language-agnostic | Manual versioning |
| No per-field JSON | Harder to debug in DevTools |
| One Channel type: `Channel<Vec<u8>>` | Must keep HEADER_SIZE SSOT in TS + Rust |

### Option C — Shared memory / named mapping + event notify

Rust writes latest frame into a per-camera ring (size 1) shared mapping; frontend notified via lightweight event (`frame-ready` with id + generation). Decode with createImageBitmap or WebCodecs.

| Pros | Cons |
|------|------|
| Lowest copy cost at scale | OS-specific complexity; Tauri security capabilities |
| Aligns with spec “progressive upgrade” | Larger implementation; later phase |

**Recommendation:** Spike **A**, implement **B** if A fails, defer **C** until 4-cam budgets still fail after B.

---

## Proposed phased plan (implementation later)

| Phase | Work | Exit |
|-------|------|------|
| **P0** | Spike Option A on current Tauri 2 | Document result in this file |
| **P1** | If needed: Option B pack/unpack + dual path behind flag `video_ipc=base64|binary` | 2-cam smoke |
| **P2** | Default binary; remove base64 hot path (keep as debug fallback optional) | Memory re-measure (004-4.8 protocol) |
| **P3** | Optional WebCodecs/shared memory | Only if P2 fails budgets |

### Suggested task IDs (create when implementing)

| ID | Name | Effort |
|----|------|--------|
| **004-B.1** | Spike Channel binary / Vec&lt;u8&gt; shape | S |
| **004-B.2** | Packed frame + TS unpack + CameraFeed | M–L |
| **004-B.3** | Flag, metrics log, budget re-run | S |

Do **not** schedule 004-B.* until **004-4.8** shows a budget problem or product requires lower CPU.

---

## Frontend integration notes

Current path:

- `start_video` → `Channel<FramePacketDto>`  
- `parseFramePacket` (`atob` → `Uint8Array`)  
- `CameraFeed` → `createImageBitmap` / canvas draw  

Binary path should keep **no per-frame React state**; only swap parse entrypoint.

### SSOT rule

Header layout constants live in:

- Rust: `src-tauri/src/video/frame.rs` (or `frame_wire.rs`)  
- TS: `src/lib/frame-packet.ts`  

Add a unit test that encodes a known frame and asserts header bytes match a golden hex string shared in docs.

---

## Memory / performance expectations

| Config | Spec target | Base64 estimate (residual notes) | Binary hope |
|--------|-------------|----------------------------------|-------------|
| 1× UVC ~640×480 | &lt;130 MB preferred | ~140–150 MB | Closer to 130 if JS string pressure was significant |
| 4× grid | &lt;250 MB | ~200–230 MB | Measure; may still be capture/decode bound |

**Important:** If measurements show capture/decode dominates, binary IPC alone will not “fix” 4-cam; prefer resolution/FPS pacing (already in residual).

---

## Decision log

| Date | Decision |
|------|----------|
| 2026-07-12 | MVP JSON int array → base64 interim (004-4.6) |
| 2026-07-16 | Formal design for binary path; **implementation gated** on HW budget evidence (004-4.8) |

---

## Open questions (resolve in spike)

1. Does current Tauri 2 `Channel::send` of `Vec<u8>` field avoid JSON arrays in the webview?  
2. Max message size limits for multi-1080p JPEG bursts?  
3. Capability / CSP implications of shared memory (Option C)?  
