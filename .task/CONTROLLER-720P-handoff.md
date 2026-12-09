CONTROLLER-720P: every controller settings screen fits the restored 720p window.
Cause: `relative` beat `fixed inset-2`, so tall byte-map and review cards centered past the viewport; the naming popover flipped with a hardcoded 380px height.
Fix: the shell caps at the viewport, the body scrolls, save/next/confirm stay in a footer, and the popover measures itself and clamps inside the window.
Checks: `npx tsc --noEmit` clean; `npx vitest run` 56 files, 470 tests; audit 16 screens at 1264×681, 1280×720, and 1920×1080, 0 unreachable after (9 screens had unreachable controls before).
Screenshots and the clip report are in `.task/CONTROLLER-720P/before` and `.task/CONTROLLER-720P/after`.
