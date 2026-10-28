# Implementation Plan — B-004-1 Cold Start

## Diagnosis (Performance skill)

| Layer | Bottleneck | Est. impact |
|-------|------------|-------------|
| Frontend | Eager import of remap/config/PTZ trees | First JS parse large; blocks paint |
| Frontend | `list_controllers` on mount | IPC before UI stable |
| Frontend | Zustand persist sync hydrate | Extra work before first paint |
| Backend | `HidApi::new()` 2–5s (Bluetooth HID) | Controllers late; CPU during boot |
| Backend | Empty rediscovery `refresh_devices` @ 200ms | Sustained SetupAPI load |
| Backend | Input start in `.setup()` + 50ms sleep | Contends with WebView init |

Spec: **App cold start < 2s** (`SPECIFICATION-TAURI.md` §8.2).

## Steps

1. Lazy-load heavy UI; mount remap only when open
2. Defer controller list IPC + skipHydration rehydrate after paint
3. Defer HID service start; time HidApi; backoff empty scan
4. Verify tsc + cargo test
