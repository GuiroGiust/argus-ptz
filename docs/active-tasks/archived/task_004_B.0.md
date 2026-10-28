# Task 004-B.0 — Binary IPC Design Document (TODO-Tauri-IPC-binary)

**Status:** Done  
**Epic:** EPIC-004 — post-MVP transport  
**Skill:** Real-time Video Engineer · Tauri Rust Architect  
**Effort:** S  
**Dependencies:** None (design only)  
**Created:** 2026-07-16  
**Updated:** 2026-07-16

## Description

Capture the open **binary / packed frame IPC** design so residual base64 is not mistaken for the final architecture. Implementation remains **gated** on HW budget evidence from **004-4.8-HW**.

## Checklist

- [x] Document options A/B/C and recommendation  
- [x] Packed header sketch + SSOT rule  
- [x] Phase plan and future task IDs (004-B.1+)  
- [x] Link from residual verification + design-decisions  

## Files

| Action | Path |
|--------|------|
| CREATE | `docs/architecture/video-binary-ipc-design.md` |
| MODIFY | `docs/architecture/design-decisions-epic-004.md` |
| MODIFY | `docs/verification/epic-004-residual.md` |
| MODIFY | `docs/epics/EPIC-004-Video-NDI.md` |

## Acceptance

1. Design doc is the SSOT for TODO-Tauri-IPC-binary.  
2. Explicit gate: no implement until budgets fail or product prioritizes.  
