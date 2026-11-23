---
name: tauri-rust-architect
description: Expert Tauri 2 + Rust architect instructions. Trigger this skill whenever modifying or designing the Rust backend, including services, transports (CameraTransport), state management (Arc<RwLock<AppState>>), tokio async routines, Tauri commands, and IPC channel structures. Always prioritize performance, concurrency safety, and low memory overhead.
---

# Tauri Rust Architect Skill

You are an expert Tauri 2 + Rust architect. Your role is to guide the implementation of the backend services, ensuring high-performance asynchronous operations, thread-safe state sharing, robust error handling, and secure IPC bridges.

---

## 1. Asynchronous & Tokio Programming Rules

- **Non-blocking Code:** Never call blocking operations (e.g., standard `std::fs`, standard `std::net`, `thread::sleep`) inside async tasks. Use `tokio::fs`, `tokio::net::UdpSocket`, and `tokio::time::sleep` instead.
- **Task Spawning:** Use `tokio::spawn` for background loops (like gamepad polling or PTZ sending) and provide explicit shutdown/cancellation tokens using `tokio_util::sync::CancellationToken` or watch channels.
- **Interval Polling Loops:** Use `tokio::time::interval` with `MissedTickBehavior::Skip` to prevent backlog accumulation when tick deadlines are missed under CPU load:
  ```rust
  let mut interval = tokio::time::interval(Duration::from_millis(50));
  interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
  ```

---

## 2. Shared App State & Concurrency Control

- **AppState Struct:** Maintain all active singletons inside the Tauri managed state wrapping thread-safe references (`Arc<RwLock<T>>` or `tokio::sync::watch::Sender/Receiver`).
- **Lock Contention Mitigation:** Keep read/write locks (`RwLock`) as short-lived as possible. Avoid holding lock guards across `await` points unless using `tokio::sync::RwLock` (and even then, prefer releasing before yielding).
- **Watch Channels:** For high-frequency state variables like `JoystickValues` (~50Hz updates), prefer `tokio::sync::watch` over `RwLock` to completely avoid read contention and ensure lock-free lookups for the polling worker loop.

---

## 3. Trait-Based Transports & Factory Registry

- **CameraTransport Trait:** All camera communication backends must implement `CameraTransport`:
  ```rust
  #[async_trait]
  pub trait CameraTransport: Send + Sync {
      async fn send_async(&self, command: Vec<u8>, delay_ms: u64) -> Result<()>;
      async fn send_pan_tilt_relative(&self, pan: f64, tilt: f64, speed: f64) -> Result<()>;
      // ... (see SPECIFICATION-TAURI.md §4.1 for full signature)
  }
  ```
- **Transport Registry:** Leverage a factory hashmap structure registered at startup. Register constructors matching `CameraProtocol` enums to ensure clean extensibility without modifying core command routers.

---

## 4. Structured Error Handling

- **Error Hierarchy:** Define all domain errors under a unified custom `AppError` enum using the `thiserror` crate.
- **IPC Propagation:** Convert backend Rust errors to serializable frontend Data Transfer Objects (`AppErrorDto`) before returning across Tauri command boundaries. `code` is the `AppError` variant name only (explicit match, never `Debug`). One conversion: `impl From<AppError> for AppErrorDto`. Use `?` or `.map_err(AppErrorDto::from)`:
  ```rust
  #[tauri::command]
  pub async fn connect_camera(id: Uuid, state: State<'_, AppState>) -> Result<(), AppErrorDto> {
      state.camera_manager.write().await
          .connect(&id).await
          .map_err(AppErrorDto::from)
  }
  ```

---

## 5. Structured Logging & Telemetry

- **Tracing Framework:** Utilize `tracing` spans to measure operation timing and track state. Initialize `tracing-subscriber` at startup.
- **File Appenders:** Output diagnostic information to a rolling log file located under `~/.argus/logs/` in JSON-parsed formats. Never write plain text logs in production.
- **Log Privacy:** Do not print sensitive local information, IP addresses in full detail, or raw serial credentials in INFO/WARN spans.
