LAYOUT-LIST: compact list layout (hero + 36px rows). Removed single; a persisted single rehydrates as pip.
Branch task/LAYOUT-LIST from 9853650. Draft PR. No Rust. Did not touch App.tsx or the #138 files.
tsc --noEmit clean. vitest 469 passed, including list rows, click-to-select, grid/pip/list toggle, and single→pip.
List PTZ dock scrolls (overflow-y-auto, height cap) so the command buttons are not clipped.
Spec §7.1: layouts are grid, pip, list. Pop-out of the active camera to its own window is a future feature, not built.
