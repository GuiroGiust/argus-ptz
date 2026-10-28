# Task B-003-1 — Fix PS4 Controller Axis Values on Windows

**Bug:** B-003
**Status:** Draft
**Plan:** `task_b_003_1_implementation_plan.md`
**Skill:** Tauri Rust Architect

---

## Checklist

- [x] **Step 1** — Add `windows` crate to Cargo.toml with `Gaming_Input` + `Win32_System_Com` features
- [x] **Step 2** — Create `input_service_windows.rs` with `RawGamepadPoller` using `RawGameController`
- [x] **Step 3** — Integrate into `InputService` (Windows: try RawGamepadPoller first, fall back to gilrs)
- [x] **Step 4** — Update `mod.rs` to export the new module
- [ ] **Step 5** — Remove diagnostic instrumentation (console.log, tracing info) — *waiting for user verification*
- [x] **Step 6** — Verify: `cargo check` (0 errors), `npm run build` (0 errors)

---

## Verification

- [ ] `cargo check` — 0 errors on Windows
- [ ] `npm run build` — 0 errors
- [ ] PS4 controller axis values update in real time (JoystickPreview dot moves)
- [ ] Xbox controller still works via gilrs fallback
- [ ] Focus loss does not interrupt axis polling (minimize/restore app)
