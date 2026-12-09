# Implementation Plan — task_camera_save_fail

## Approach

1. **Report, don't roll back** — `CameraManager::save` returns `PersistReport` (`Saved`, `Failed { message }`, `Recovered`). IO and serialize errors log a warn, set `persist_dirty`, and leave the map as the mutation left it. Duplicate id and missing camera still return `Err` before any write.
2. **Retry** — every later `save` (the next add, update, remove, or active-camera change) writes the whole map. The first success after a failure clears dirty and is `Recovered`. The success after that is `Saved`.
3. **Events** — commands emit the normal camera event on `Ok`, then `camera-persist-failed` `{message}` or `camera-persist-recovered`. Other AppHandle call sites that persist (presets, import, button select, UVC name resolve) emit the persist event too, so a failure is not silent.
4. **Tests inject the writer** — `set_save_writer` replaces `write_atomic`. A chmod'd directory is not a reliable failure under root.
5. **Toast** — `useCameraEvents` (already mounted from `App` with the other app listeners) subscribes with `useTauriEvent` and `push`es the error and info copy. No raw `listen()`.

## Out of scope

`ptz_controller.rs`, menu bar, camera grid, `ui-store`, and `src/components/controller`.
