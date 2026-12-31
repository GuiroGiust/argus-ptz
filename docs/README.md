# Argus PTZ Documentation

Argus PTZ controls and shows multiple PTZ cameras, using a game controller, keyboard, or mouse. Windows comes first; other platforms are planned later. Features that work only on Windows are marked Windows-only.

**These docs are being rewritten.** Every new path below is plain text marked *coming in the rewrite* until that file exists. Until then, follow the "Read until then" links. Each rewrite step turns the relevant future paths into links. Once a new feature doc exists, start there.

## I want to build or change a feature

1. Read [AGENTS.md](../AGENTS.md) for how to work in this repo.
2. Find the feature in the [feature table](#features). Read what the user does and sees, the acceptance checks, and the limits.
3. Read the shared rules and quality limits in the core spec.
4. Only then open the architecture docs, to see how the feature is built today and why those technologies were chosen.
5. Check your change against the feature's acceptance checks, and update the feature doc if user-visible behavior changes.

If docs are unclear or disagree, ask Guiro. Do not guess.

## Doc map

| Doc | Purpose | Read until then |
|---|---|---|
| `SPECIFICATION.md` — *coming in the rewrite* | Core spec: purpose, platforms, shared rules, out of scope, and UX and sustainability limits (memory, latency, maintainability, no lock-in). No technology choices. | [SPECIFICATION-TAURI.md](../SPECIFICATION-TAURI.md) |
| `docs/features/` — *coming in the rewrite* | One doc per feature, listed below. | See the feature table |
| [docs/architecture/](./architecture/) | Technology choices as swappable decisions, each with its reason. Planned layout: `architecture/README.md` (decision index), `architecture/decisions/`, `architecture/data-model.md`, `architecture/ipc-catalog.md` — *coming in the rewrite*. | The [existing architecture notes](./architecture/), and data and interface sections of [SPECIFICATION-TAURI.md](../SPECIFICATION-TAURI.md) |
| [docs/verification/](./verification/) | Dated hardware and manual check records. `verification/README.md` — *coming in the rewrite* — will explain how to verify features. | [verification/](./verification/) |
| `docs/roadmap.md` — *coming in the rewrite* | Status of each feature and open limits. | [ROADMAP.md](../ROADMAP.md) |
| `docs/process/agents.md` — *coming in the rewrite* | Agent rules, commands, and task conventions. Root AGENTS.md will point to it. | [AGENTS.md](../AGENTS.md), [OPENCODE.md](../OPENCODE.md) |
| `docs/archive/epics/` — *coming in the rewrite* | Past epics, kept as history once their content has moved. | [epics/](./epics/) (current epics, still in use during the rewrite) |

## Features

Each feature doc says what the user does and sees, the acceptance checks, and the UX and sustainability limits it must meet.

| I want to build or change… | Feature doc | Read until then |
|---|---|---|
| Adding, discovering, configuring, connecting, importing or exporting cameras; choosing how a camera is controlled | `features/cameras.md` — *coming in the rewrite* | [EPIC-003](./epics/EPIC-003-Discovery-Protocols.md), [spec §4.3 protocols](../SPECIFICATION-TAURI.md#43-implemented-protocols), [spec §7.4 dialogs](../SPECIFICATION-TAURI.md#74-dialogs) |
| Camera layouts, live video, pop-out window, framing overlays | `features/layouts-and-video.md` — *coming in the rewrite* | [EPIC-004](./epics/EPIC-004-Video-NDI.md), [spec §5 video](../SPECIFICATION-TAURI.md#5-video-streaming-strategy), [spec §7.1 layout](../SPECIFICATION-TAURI.md#71-window--layout) |
| Moving a camera or zooming with the on-screen controls | `features/ptz-control.md` — *coming in the rewrite* | [spec §6.3](../SPECIFICATION-TAURI.md#63-cameraptzcontroller), [EPIC-001](./epics/EPIC-001-Foundation.md) |
| Saving, recalling or calibrating presets | `features/presets.md` — *coming in the rewrite* | [EPIC-005](./epics/EPIC-005-Advanced-Features.md) (US-005-1) |
| Patrol between presets | `features/patrol.md` — *coming in the rewrite* | [EPIC-005](./epics/EPIC-005-Advanced-Features.md) (US-005-2) |
| Game controllers, controller setup, sensitivity curves, button mappings, profiles | `features/controller.md` — *coming in the rewrite* | [EPIC-002](./epics/EPIC-002-Controller-Integration.md), [spec §6](../SPECIFICATION-TAURI.md#6-controller--input-system) |
| Keyboard shortcuts | `features/hotkeys.md` — *coming in the rewrite* | [EPIC-008](./epics/EPIC-008-Keyboard-Hotkeys.md), [spec §6.6](../SPECIFICATION-TAURI.md#66-keyboard-hotkeys-epic-008) |
| Switching OBS scenes when a camera is selected | `features/obs.md` — *coming in the rewrite* | [EPIC-005](./epics/EPIC-005-Advanced-Features.md) (US-005-4) |
| USB camera image settings: exposure, white balance, image adjustments | `features/image-controls.md` — *coming in the rewrite* | [EPIC-007](./epics/EPIC-007-UVC-Image-Controls.md) |
| Viewing latency and memory use | `features/monitoring.md` — *coming in the rewrite* | [EPIC-005](./epics/EPIC-005-Advanced-Features.md) (US-005-3) |
| App window, themes, notifications, error recovery | `features/appearance.md` — *coming in the rewrite* | [spec §7](../SPECIFICATION-TAURI.md#7-user-interface-requirements), [spec §8.4 reliability](../SPECIFICATION-TAURI.md#84-reliability) |
| AI tracking and auto-framing (planned, not built) | `features/ai-tracking.md` — *coming in the rewrite* | [EPIC-006](./epics/EPIC-006-AI-Tracking.md) |

USB camera control, USB camera image settings, and NDI video and control currently work only on Windows.

## Work tracking (owned by the coding pipeline)

- [bugs/](./bugs/): bug reports.
- [active-tasks/](./active-tasks/): work in progress.
- [last-session-notes.md](./last-session-notes.md): handoff notes.

### Active Tasks (`active-tasks/`)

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
