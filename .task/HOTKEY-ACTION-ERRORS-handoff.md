HOTKEY-ACTION-ERRORS: generic toast store (`push(message, kind)`) and top-right `ToastContainer` (`role="status"`, dismiss, theme vars), mounted beside `AppShell`.
Discrete `dispatch_button_action` failures in `useHotkeys` push `getErrorMessage(err)` as kind `error`. Hold-axis invokes stay silent on purpose.
Store: 4s auto-dismiss, timer cleared on dismiss and container unmount, cap 3 drops the oldest, identical message within 1s coalesced (sliding).
Tests: toast-store 4, toast-container 1, use-hotkeys 13 (10 existing + 3). `npx tsc --noEmit` and `npx vitest run` are the checks.
No Rust, no backend event, no other invoke sites. A later camera-save failure reuses `push`.
