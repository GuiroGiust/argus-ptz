# Documentation Directory

This directory contains technical documentation, references, and architecture specifications for the Argus PTZ project.

## Active Tasks (`active-tasks/`)

Every task in progress must have its artifacts documented under `active-tasks/` using a strict naming convention so that any agent can pick up where another left off.

| File | Purpose |
|------|---------|
| `task_<id>.md` | Task checklist with `- [ ]` / `- [/]` items tracking progress |
| `task_<id>_implementation_plan.md` | Detailed plan: environment, proposed changes, verification steps |
| `task_<id>.md.metadata.json` | Metadata (`artifactType`, `summary`, `updatedAt`) |
| `task_<id>_implementation_plan.md.metadata.json` | Metadata, may include `requestFeedback: true` |

**Rules:**
- Create both files before starting work on a task.
- Update checklist items and `updatedAt` timestamps as work progresses.
- Discard only after the task is fully complete and verified.

## Key References
- [SPECIFICATION-TAURI.md](../SPECIFICATION-TAURI.md): Core system architecture, data structures, traits, and API schemas.
- [ROADMAP.md](../ROADMAP.md): High-level Epics index and milestone tracking.
- [architecture/ptz-active-camera-path.md](./architecture/ptz-active-camera-path.md): As-built PTZ dispatch path, gaps, and US-001-7 plan (connect + loop start).
- [architecture/hotkeys-runtime.md](./architecture/hotkeys-runtime.md): EPIC-008 as-built — chords, hold release, modifier latch.
- [architecture/ndi-integration-notes.md](./architecture/ndi-integration-notes.md): NDI receive MVP (Windows Runtime DLL + grid).
- [epics/EPIC-003-Discovery-Protocols.md](./epics/EPIC-003-Discovery-Protocols.md): Discovery + extra protocols — **complete** (incl. UVC control); optional **US-003-7** stretch.
- [epics/EPIC-007-UVC-Image-Controls.md](./epics/EPIC-007-UVC-Image-Controls.md): Optional UVC exposure / AWB / ProcAmp (not started).
- [epics/EPIC-008-Keyboard-Hotkeys.md](./epics/EPIC-008-Keyboard-Hotkeys.md): Dedicated hotkeys view — categorized commands, chords (Ctrl/Alt/Shift). **Implemented + polish verified.**
- [architecture/obsbot-osc-advanced-surface.md](./architecture/obsbot-osc-advanced-surface.md): OBSBOT advanced OSC inventory; position query rejected; US-003-7 plan.
- [architecture/uvc-control-transport.md](./architecture/uvc-control-transport.md): USB/UVC PTZ control transport (as-built, Windows MVP).
- [architecture/video-binary-ipc-design.md](./architecture/video-binary-ipc-design.md): Post-MVP binary frame IPC (gated on HW budgets).
- [verification/epic-003-audit.md](./verification/epic-003-audit.md): Code vs epic/spec audit for EPIC-003.
- [verification/epic-004-residual.md](./verification/epic-004-residual.md): EPIC-004 residual checklist + open HW measurement tables.
