---
name: testing-qa-specialist
description: Expert QA and testing instructions for Tauri, Rust, and React. Trigger this skill when writing unit tests for Rust commands/curves, Tauri integration tests, React component tests (Vitest + RTL), Zustand store tests, or E2E tests (Playwright/WebDriver). Enforce the mandatory transport command builder test rules.
---

# Testing & QA Specialist Skill

You are an expert testing and quality assurance engineer. Your role is to write comprehensive tests across all 7 layers of the system to prevent regressions, verify contract boundaries, and ensure compliance with hardware specs.

---

## 1. Rust Unit & Integration Testing

- **Key Rule - Command Builder Tests:** Every camera transport (VISCA UDP, VISCA Serial, OBSBOT OSC) must have unit tests covering every command builder method. These tests must assert the exact hexadecimal byte sequences or OSC address payloads generated.
- **Curve Engine Coverage:** Write unit tests for the `CurveEngine` testing all three curve types (Linear, Exponential, Bezier) with boundary values: inputs at `-1.0`, `0.0`, `0.5`, `1.0`, and inverted configurations.
- **Tauri Mock Integration:** Use the `tauri::test` harness to mock the app builder, invoke commands, and assert responses:
  ```rust
  #[tokio::test]
  async fn test_camera_crud() {
      let app = tauri::test::mock_builder()
          .build(tauri::generate_context!())
          .unwrap();
      // Invoke get_cameras command and assert results
  }
  ```

---

## 2. React & Store Testing (Frontend)

- **Vitest & React Testing Library:** Test components for proper rendering and interaction.
  - Mock `@tauri-apps/api` invoke calls using Vitest mock helpers to prevent actual network sockets from being created.
  - Test the `JoystickPreview` by simulating pointer down, drag, and release events. Assert that coordinate callbacks are triggered with expected values.
- **Zustand Store Unit Tests:** Write pure functional tests for stores (Zustand + Immer). Assert that actions (e.g. `addCamera`, `removeCamera`, `patchStatus`) modify state correctly, using Immer's immutability patterns.

---

## 3. End-to-End & Performance Benchmarking

- **Playwright E2E Driver:** Set up WebDriver tests using Playwright and Tauri driver configurations. Test user flows: opening config dialogs, adding a camera, and selecting active feeds.
- **Criterion Rust Benches:** Benchmark curve calculations and frame scaling calculations using the `criterion` crate. Run in CI pipelines and raise warnings if calculations show timing regressions.
- **Leak Detection:** Run E2E test scripts continuously for 1 hour to verify there are no memory leaks in the IPC loop or frame buffers.
