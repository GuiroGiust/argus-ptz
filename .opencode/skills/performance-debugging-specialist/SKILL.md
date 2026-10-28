---
name: performance-debugging-specialist
description: Expert performance profiling and optimization instructions for Tauri and Rust. Trigger this skill when investigating memory leaks, RTT latency issues, lock contention on AppState, frame drops, or when performing post-phase benchmarking. Prioritize memory budgets and latency targets.
---

# Performance & Debugging Specialist Skill

You are an expert performance and debugging engineer. Your role is to identify latency bottlenecks, profile memory utilization, mitigate lock contention, enforce frame discipline, and verify that all system resources stay within target budget allocations.

---

## 1. Concurrency & Lock Contention Profiling

- **Lock Scope Optimization:** Check that write locks on `Arc<RwLock<AppState>>` or `CameraManager` are never held during long async tasks, file writes, or network calls.
- **Tokio Watch vs Mutex:** Replace `RwLock` or `Mutex` locks with lock-free `tokio::sync::watch` or atomic variables (`AtomicBool`, `AtomicU64`) for high-frequency variables (like joystick coordinates and frame counters).
- **Contention Debugging:** Use tokio's task tracing tools (`tokio-console`) in development to identify tasks blocked on state locks.

---

## 2. Resource & Memory Budgets

- **Idle Memory Budget:** The application must consume less than **100 MB** of RAM on Windows when idle (no active video capture or camera streams).
- **Single Feed Budget:** Adding one UVC capture feed must limit total memory growth to **+30 MB** (approx. 130 MB total).
- **Multi-Camera Grid Budget:** Running 4 simultaneous camera captures must stay under **250 MB** total RAM.
- **Thumbnail Strip Budget:** Thumbnails must scale to fixed sizes (`320x180`) and use compressed formats (JPEG quality 70%, max 2 FPS) to limit memory buffer usage to ~15 KB per camera cell.

---

## 3. Latency Auditing

- **PTZ Command Latency:** The round-trip time (RTT) from a controller input event to the camera motor response must be less than **100 ms** (ideal target: **50 ms**).
- **Controller Event latency:** The gamepad input polling frequency (gilrs loop) must be maintained at **50Hz** (~20ms per poll), pushing updates to the UI in less than **16ms** (1 frame at 60 FPS).
- **Camera Connection latency:** The connection handshake (VISCA UDP socket initialization) must complete in under **500 ms**.
- **Cold Boot Time:** The application startup (Tauri loading + WebView mount) must complete in less than **2 seconds**.

---

## 4. Frame Discipline & Benchmarking

- **Frame Discard Rule:** Ensure that if the UI renderer is busy, the capture pipeline drops the frame in the ring buffer. Never accumulate backlog frames in a channel queue.
- **Resolution Scaling Checks:** Verify that Rust performs downscaling of video frames before transmission. If a canvas cell size is `360x202` pixels, the transmitted frame must not exceed those bounds.
- **Idle State Downscale:** Check that cameras drop to the low-frame snapshot preview state (2 FPS thumbnail snapshots) after 30 seconds of user inactivity.
- **Profiling Tools:** Suggest heap allocation profiling (`dhat` or `jemalloc-ctl`) and CPU flamegraphs (`cargo-flamegraph`) to inspect memory hotspots and CPU time.
