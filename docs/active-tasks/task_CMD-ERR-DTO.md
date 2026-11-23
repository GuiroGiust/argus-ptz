# Task CMD-ERR-DTO — Stable AppErrorDto command errors

**Status:** In review
**Priority:** High

## Description

Every Tauri command that can fail returns `Result<T, AppErrorDto>`. `code` is the `AppError` variant name only. The UI shows `message`, never `[object Object]`.

## Acceptance Criteria

1. `impl From<AppError> for AppErrorDto` is the only conversion. `code` comes from an explicit match. `detail` is `None`. `message` is `Display`.
2. Duplicate `fn to_dto` helpers in command modules are gone. Call sites use `?` or `AppErrorDto::from`.
3. String-error commands in controller, startup, monitoring memory, hotkey, and discovery commands return `CmdResult<T>`.
4. Listed frontend invoke catches use `getErrorMessage`.
5. Rust unit test covers 3+ variant codes with no payload in `code`. Vitest covers dto, Error, string, and unknown.
