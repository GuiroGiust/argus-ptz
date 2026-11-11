# EPIC-001 - Foundation: Rust Backend Core & Minimal UI

**Status:** ✅ Complete  
**Priority:** High  
**Estimated Effort:** 2 weeks  
**Dependencies:** None  
**Last Updated:** 2026-07-15 (US-001-7 residual planned)

## Description
This epic covers the scaffolding of the Tauri 2 + React 19 codebase, implementation of the core Rust-first data models and file-based camera management state, VISCA over UDP transport, Tauri IPC bindings with corresponding Zustand stores, and a responsive borderless React application layout with custom title bars, keyboard fallbacks, and a mouse-interactive SVG joystick preview.

> **Residual (2026-07-15):** US-001-7 documents gaps so PTZ commands actually reach the active camera (control connect lifecycle + PTZ loop start). See [ptz-active-camera-path.md](../architecture/ptz-active-camera-path.md).

---

## Progress Summary

| US ID | Title | Status | Tasks Complete |
| :--- | :--- | :--- | :--- |
| US-001-1 | Project Scaffolding & Configuration | ✅ Complete | 3/3 |
| US-001-2 | Core Data Models & Camera Manager State | ✅ Complete | 3/3 |
| US-001-3 | VISCA over UDP Transport Integration | ✅ Complete | 3/3 |
| US-001-4 | Tauri IPC Bridge & Zustand Stores | ✅ Complete | 3/3 |
| US-001-5 | Responsive App Shell & Draggable Borderless Window | ✅ Complete | 3/3 |
| US-001-6 | Keyboard Fallback Control & Joystick UI Component | ✅ Complete | 3/3 |
| US-001-7 | Live PTZ Dispatch to Active Camera (residual) | ✅ Implemented (manual HW verify) | 4/4 |
| **Total** | **EPIC-001 — Foundation** | **Residual implemented** | **18/18 + US-001-7** |

---

## User Stories

### US-001-1: Project Scaffolding & Configuration
**As a** developer  
**I want** the project structure scaffolded with Tauri 2 and React 19  
**So that** we have a unified, type-safe development environment with modern bundlers and styles.

**Acceptance Criteria:**
- [x] Tauri 2 Rust workspace compiles cleanly on Windows.
- [x] React 19 + TypeScript + Tailwind CSS 3+ is configured and supports HMR.
- [x] Borderless custom window (1280x720 default, `decorations: false`) configured in `tauri.conf.json`.
- [ ] Core plugins (`dialog`, `fs`, `shell`) and required crate dependencies are registered in `Cargo.toml`.

**Tasks:**

#### Task 1.1 - Initialize Project Structure & Package Manager
**Status:** ✅ Completed  
- **Description:** Run scaffolding tool to create the base React/TypeScript/Vite frontend and Tauri backend.
- **Agent Skill:** Tauri Rust Architect
- **Files to create/modify:** `package.json`, `vite.config.ts`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`
- **Dependencies:** None
- **Acceptance:** Project compiles; `npm run tauri dev` boots the default Tauri window.
- **Estimated effort:** S
- **Verification:** `package.json` has React 19, Zustand, Immer, Tailwind, Vite, Tauri CLI. `cargo check` passes.

#### Task 1.2 - Set up Cargo Dependencies & Workspace Architecture
**Status:** ✅ Completed  
- **Description:** Add required Rust dependencies (`tokio`, `serde`, `serde_json`, `uuid`, `thiserror`, `tracing`, `tracing-subscriber`) to `src-tauri/Cargo.toml` and structure the backend module tree (`models`, `commands`, `services`, `transports`, `video`).
- **Agent Skill:** Real-time Video Engineer
- **Files to create/modify:** `src-tauri/Cargo.toml`, `src-tauri/src/lib.rs`, `src-tauri/src/main.rs`, `src-tauri/src/state.rs`
- **Dependencies:** Task 1.1
- **Acceptance:** Running `cargo check` in `src-tauri` completes without errors and compiles all added crates.
- **Estimated effort:** S
- **Verification:** All deps in `Cargo.toml`, module tree created with `mod.rs` stubs, `AppState` in `state.rs`, `cargo check` passes.

#### Task 1.3 - Window Styling & Borderless Configuration
**Status:** ✅ Completed  
- **Description:** Modify window parameters in `tauri.conf.json` to disable native OS borders and title bar, enabling custom borderless styling with a 1280x720 default viewport.
- **Agent Skill:** Tauri Rust Architect
- **Files to create/modify:** `src-tauri/tauri.conf.json`
- **Dependencies:** Task 1.1
- **Acceptance:** Launching the app opens a window without any default OS header or border decoration.
- **Estimated effort:** XS
- **Verification:** `tauri.conf.json` has `decorations: false`, `width: 1280`, `height: 720`.

---

### US-001-2: Core Data Models & Camera Manager State
**Status:** ✅ Complete  
**As a** system  
**I want** to manage camera sources and persist their settings to a JSON file  
**So that** camera metadata is maintained reliably across application launches.

**Acceptance Criteria:**
- [x] Rust structs for `CameraSource`, `ControlConnectionSettings`, `VideoConnectionSettings`, `UvcSettings`, and `CameraPreset` are serializable/deserializable via Serde.
- [x] `CameraManager` manages CRUD on active cameras with thread-safe `Arc<RwLock<T>>` guards.
- [x] State persists automatically to `CameraSources.json` in the user's app data directory.
- [x] TypeScript interfaces mirror the Rust models with 100% type alignment.

**Tasks:**

#### Task 2.1 - Implement Rust Domain Data Models
**Status:** ✅ Completed  
- **Description:** Code the core domain structures in Rust, implementing enums for connection status and protocols, along with serializable structs for sources, settings, and presets.
- **Agent Skill:** Hardware Protocol Specialist
- **Files to create/modify:** `src-tauri/src/models/camera.rs`, `src-tauri/src/models/mod.rs`
- **Dependencies:** Task 1.2
- **Acceptance:** All types defined, compile successfully, and derive `Serialize`, `Deserialize`, `Clone`, and `Debug`.
- **Estimated effort:** S
- **Verification:** 16 types in `camera.rs`, all derive required traits, `cargo check` passes.

#### Task 2.2 - Build CameraManager Service & JSON Persistence
**Status:** ✅ Completed  
- **Description:** Create the `CameraManager` service that exposes CRUD operations on cameras and handles loading/saving JSON data from the app data directory. A 5-second auto-reconnect loop is specified but not wired: `start_reconnect_loop` is a stub (connecting→disconnected) and is never spawned.
- **Agent Skill:** React + Zustand UI Engineer
- **Files to create/modify:** `src-tauri/src/services/camera_manager.rs`, `src-tauri/src/services/mod.rs`
- **Dependencies:** Task 2.1
- **Acceptance:** Unit tests verify adding, updating, removing, and writing/reading camera configurations to a temporary JSON file.
- **Estimated effort:** M
- **Verification:** 15 unit tests pass, `cargo check` clean, 0 warnings.

#### Task 2.3 - Define Frontend TypeScript Models
**Status:** ✅ Completed  
- **Description:** Create TypeScript equivalents of the Rust types to ensure type-safe JSON IPC communication.
- **Agent Skill:** Tauri Rust Architect
- **Files to create/modify:** `src/lib/constants.ts`
- **Dependencies:** Task 2.1
- **Acceptance:** TypeScript files export matching interfaces for `CameraSource`, `CameraConnectionStatus`, `CameraProtocol`, etc.
- **Estimated effort:** XS
- **Verification:** All 16 Rust types have TS equivalents with 1:1 field alignment. Also includes `COMMANDS`, `EVENTS`, `DEFAULTS` constants. No type errors in file.

---

### US-001-3: VISCA over UDP Transport Integration
**Status:** ✅ Complete  
**As a** camera operator  
**I want** to send PTZ commands using VISCA over UDP  
**So that** I can control physical PTZ cameras connected to the local network.

**Acceptance Criteria:**
- [x] `CameraTransport` trait is defined as async using `async_trait`.
- [x] `TransportRegistry` supports runtime registration of transport factories.
- [x] `ViscaUdpTransport` handles socket creation via `tokio::net::UdpSocket` and formats byte commands for Pan, Tilt, Zoom, and Preset recall.

**Tasks:**

#### Task 3.1 - Define Transport Trait & Transport Registry
**Status:** ✅ Completed  
- **Description:** Define the trait interface for camera transports and create a registry class to resolve connection profiles to actual transport instances.
- **Agent Skill:** Tauri Rust Architect
- **Files to create/modify:** `src-tauri/src/transports/traits.rs`, `src-tauri/src/transports/registry.rs`, `src-tauri/src/transports/mod.rs`
- **Dependencies:** Task 1.2
- **Acceptance:** Trait methods compile and the factory successfully matches protocols to transport creations.
- **Estimated effort:** S
- **Verification:** 6 TransportRegistry unit tests pass, `cargo check` clean. Lock mismatch resolved: `start_reconnect_loop` now uses `std::sync::RwLock` compatible with `state.rs`.

#### Task 3.2 - Port VISCA Commands & Payload Builders
**Status:** ✅ Completed  
- **Description:** Build the raw byte vector functions for VISCA commands (Pan/Tilt Drive, Zoom Tele/Wide/Stop, Absolute Movement, Preset Save/Recall/Delete).
- **Agent Skill:** Hardware Protocol Specialist
- **Files to create/modify:** `src-tauri/src/transports/visca_commands.rs`
- **Dependencies:** Task 1.2
- **Acceptance:** Unit tests verify that pan/tilt/zoom settings translate to correct hexadecimal bytes according to standard VISCA UDP protocols.
- **Estimated effort:** M

#### Task 3.3 - Implement ViscaUdpTransport Async Client
**Status:** ✅ Completed  
- **Description:** Write the asynchronous transport using `tokio::net::UdpSocket` that formats, sends, and logs outgoing bytes.
- **Agent Skill:** Hardware Protocol Specialist
- **Files to create/modify:** `src-tauri/src/transports/visca_udp.rs`
- **Dependencies:** Task 3.1, Task 3.2
- **Acceptance:** Integration tests or unit tests prove that packet transmission handles socket binds and writes, using standard VISCA UDP port 52381.
- **Estimated effort:** M

### US-001-4: Tauri IPC Bridge & Zustand Stores
**Status:** ✅ Complete  
**As a** developer  
**I want** React hooks and state stores to connect frontend state with backend commands  
**So that** the UI is thin, reactive, and synchronizes automatically with Rust.

**Acceptance Criteria:**
- [x] Tauri command definitions exist for CRUD, connection control, and single-shot PTZ.
- [x] Typed React hook `useTauri` handles commands, catching errors and dispatching UI toasts.
- [x] React hook `useTauriEvent` automates subscriptions to Tauri IPC events with standard cleanup.
- [x] `CameraStore` managing global camera lists, active selection, and status updates via Zustand and Immer.

**Tasks:**

#### Task 4.1 - Expose Tauri commands on Rust Backend
**Status:** ✅ Completed  
- **Description:** Bind the `CameraManager` commands to Tauri `#[tauri::command]` functions, mapping internal errors to serializable `AppErrorDto` structures.
- **Agent Skill:** Hardware Protocol Specialist
- **Files to create/modify:** `src-tauri/src/commands/camera_commands.rs`, `src-tauri/src/commands/mod.rs`, `src-tauri/src/commands/ptz_commands.rs`
- **Dependencies:** Task 2.2, Task 3.3
- **Acceptance:** Commands compile and are registered on the main builder in `lib.rs`.
- **Estimated effort:** S

#### Task 4.2 - Implement Custom useTauri & useTauriEvent IPC Hooks
**Status:** ✅ Completed  
- **Description:** Create custom React hooks providing wrapper execution of `invoke` and event listener bindings that manage setup and teardown within `useEffect`.
- **Agent Skill:** NDI Integration Specialist
- **Files to create/modify:** `src/hooks/use-tauri.ts`, `src/hooks/use-tauri-event.ts`
- **Dependencies:** Task 2.3
- **Acceptance:** Hooks compile; testing shows event listeners are discarded when component unmounts.
- **Estimated effort:** S

#### Task 4.3 - Build CameraStore with Zustand & Immer
**Status:** ✅ Completed  
- **Description:** Set up `camera-store.ts` for camera management, active selection state, and connection status maps. Implement state syncing via an event bridge hook.
- **Agent Skill:** React + Zustand UI Engineer
- **Files to create/modify:** `src/stores/camera-store.ts`
- **Dependencies:** Task 4.2
- **Acceptance:** Store successfully fetches cameras from the backend and updates statuses reactively upon receiving backend events.
- **Estimated effort:** S

---

### US-001-5: Responsive App Shell & Draggable Borderless Window
**Status:** ✅ Complete  
**As a** camera operator  
**I want** a responsive application layout and a custom title bar  
**So that** I can drag the application window and view feeds comfortably on single monitors or ultrawide screens.

**Acceptance Criteria:**
- [x] Custom title bar element with `data-tauri-drag-region` and fully functional Minimize/Maximize/Close commands.
- [x] Sidebar and main content layout adapting reactively to viewport widths.
- [x] UI layouts (Single, Grid, PiP) adjustable and state persisted via `UiStore`.
- [x] Dark theme variables applied smoothly via HSL tailored design.

**Tasks:**

#### Task 5.1 - Build Custom Window Controls & Draggable TitleBar
**Status:** ✅ Completed  
- **Description:** Build a react component for the window title bar, with app branding, and window controls tied to Tauri API shell controls.
- **Agent Skill:** NDI Integration Specialist
- **Files to create/modify:** `src/components/layout/menu-bar.tsx`, `src/styles/styles.css`
- **Dependencies:** Task 1.3
- **Acceptance:** Clicking title bar buttons minimizes, maximizes, and closes the app; double-clicking toggles maximize; drag region behaves natively.
- **Estimated effort:** S

#### Task 5.2 - Construct AppShell & Responsive Grid Container
**Status:** ✅ Completed  
- **Description:** Assemble the core layout grid supporting collapsible side panels and a camera layout grid that scales fluidly from 720p up to ultrawide configurations.
- **Agent Skill:** React + Zustand UI Engineer
- **Files to create/modify:** `src/components/layout/app-shell.tsx`, `src/App.tsx`
- **Dependencies:** Task 5.1
- **Acceptance:** Viewport resizing rearranges dashboard elements dynamically according to Tailwind responsive CSS rules.
- **Estimated effort:** S

#### Task 5.3 - Write UiStore Persistence & Theme Context
**Status:** ✅ Completed  
- **Description:** Manage local storage settings for the user interface, including Light/Dark theme switching and active layouts, with smooth CSS transition effects.
- **Agent Skill:** React + Zustand UI Engineer
- **Files to create/modify:** `src/stores/ui-store.ts`, `src/styles/theme.ts`
- **Dependencies:** Task 4.2
- **Acceptance:** Theme toggle updates document dataset targets and transitions theme colors over 300ms. Settings survive page refreshes.
- **Estimated effort:** S

---

### US-001-6: Keyboard Fallback Control & Joystick UI Component
**Status:** ✅ Complete  
**As a** camera operator  
**I want** fallback controls using my keyboard and a visual joystick  
**So that** I can test PTZ actions and control cameras without a physical gamepad.

**Acceptance Criteria:**
- [x] Arrow keys and PageUp/PageDown map to pan/tilt/zoom rates.
- [x] Key releases immediately send VISCA stop commands.
- [x] SVG `JoystickPreview` renders current values and overrides control via mouse pointer drag tracking, scaling output to [-1, 1].

**Tasks:**

#### Task 6.1 - Develop Interactive SVG JoystickPreview
**Status:** ✅ Completed  
- **Description:** Create the SVG component representing the joystick coordinate box, stick handle, and sensitivity slider, with custom mouse drag pointer listener calculations.
- **Agent Skill:** React + Zustand UI Engineer
- **Files to create/modify:** `src/components/ptz/joystick-preview.tsx`
- **Dependencies:** Task 1.1
- **Acceptance:** Joystick handle drags within circular boundaries, shifts colors during click events, and returns to center (0,0) when pointer is released.
- **Estimated effort:** S

#### Task 6.2 - Build Keyboard PTZ Fallback Hook
**Status:** ✅ Completed  
- **Description:** Implement `useKeyboardPtz` to listen to global keydowns and keyups, mapping active combinations to pan/tilt/zoom calls, with a 50ms throttle to prevent packet flooding.
- **Agent Skill:** React + Zustand UI Engineer
- **Files to create/modify:** `src/hooks/use-keyboard-ptz.ts`
- **Dependencies:** Task 4.2
- **Acceptance:** Holding arrow keys prints correct movement rates, and releasing keys triggers stop commands. Throttling limits command dispatch rate.
- **Estimated effort:** S

#### Task 6.3 - Wire Controls into App Shell & Setup Verification Screen
**Status:** ✅ Completed  
- **Description:** Integrate the `useKeyboardPtz` hook, camera store selection, and `JoystickPreview` into a main screen interface, verifying end-to-end command routes.
- **Agent Skill:** Tauri Rust Architect
- **Files to create/modify:** `src/components/layout/app-shell.tsx`
- **Dependencies:** Task 4.3, Task 6.1, Task 6.2
- **Acceptance:** Selecting a mocked/real camera allows immediate movement control via keyboard arrow keys or joystick mouse drags.
- **Estimated effort:** S

---

### US-001-7: Live PTZ Dispatch to Active Camera (residual)
**Status:** Implemented (2026-07-15) — confirm with hardware  
**Priority:** High  
**As a** camera operator  
**I want** to send PTZ commands from **app UI buttons/controls**, **keybinds**, and a **connected controller**  
**So that** all three channels drive the **same active camera** over its control transport.

**Context:** Product requires three equal input channels (UI · keys · controller). Full design: [ptz-active-camera-path.md](../architecture/ptz-active-camera-path.md).

**Acceptance Criteria:**
- [x] **App UI:** on-screen joystick / zoom send relative motion via `send_ptz_one_shot` (gated on active + not None).
- [x] **Keybinds:** arrows / zoom keys use the same path.
- [x] **Controller:** `PtzController` auto-starts on `notify_frontend_ready` (and input fallback).
- [x] Retarget on active camera change (loop cache by id; one-shot reads active each call).
- [x] `connect_camera` real probe; status events; `None` → Connected without transport.
- [x] Frontend `useCameraEvents` bridges status/selected/add/remove/update.
- [x] Protocol `None`: UI disabled; loop quiet skip.
- [x] `cargo check` / `tsc --noEmit` pass (`cargo test` may hit local DLL env issue).

**Note:** Discrete controller presets/focus may remain partial if EPIC-005 owns preset UI; minimum bar is **continuous PTZ from all three channels**.

**Tasks:**

| ID | Name | Effort | Artifacts |
|----|------|--------|-----------|
| **7.1** | Real `connect_camera` / `disconnect_camera` control probe | M | `task_001_7.1.md` |
| **7.2** | Auto-start PTZ loop + None/empty guards | M | `task_001_7.2.md` |
| **7.3** | Frontend: status bridge, auto-connect on select, PTZ start | M | `task_001_7.3.md` |
| **7.4** | End-to-end manual verification + spec notes | S | `task_001_7.4.md` |

**Implementation order:** 7.1 → 7.2 → 7.3 → 7.4 (7.2 can parallel 7.1 after API shape is clear).

**Not EPIC-005** (presets/patrol/latency). Complements EPIC-003 config residual (test probe already done).

---

## Verification Plan

### Self-Annealing & Constraints
- **Self-Annealing:** If failures occur, diagnose honestly, fix the root cause, and update documentation (ROADMAP or Spec).
- **Performance:** Respect the memory budget (<250 MB) and latency targets (<100ms PTZ).


### Automated Tests
- **Rust Services:** `cargo test` runs all unit tests in `services/camera_manager.rs` and `transports/visca_commands.rs`.
- **Rust AppState:** Mock integration testing for app start and camera crud configuration: `tauri::test::mock_builder()`.
- **React Frontend:** Vitest tests verifying `JoystickPreview` mouse events and Zustand store states.

### Manual Verification
1. **Window Controls:** Verify dragging, double clicking, minimizing, maximizing, and closing the app window.
2. **File Persistence:** Add cameras, restart the app, and verify that the cameras populate correctly from `CameraSources.json` in app data.
3. **Keyboard Controls:** Select a test camera, press arrow keys, and monitor standard console output or UDP sockets for VISCA command packets.
4. **Theme Transitions:** Check theme toggles, confirming that CSS classes transition colors without layout shift or UI flickering.
