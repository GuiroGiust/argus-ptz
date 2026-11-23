# CMD-ERR-DTO implementation plan

1. Replace `AppError::to_dto` (`Debug` formatting) with `From<AppError> for AppErrorDto` and a match on the variant name.
2. Delete per-command `fn to_dto` helpers. Convert with `?` or `AppErrorDto::from`.
3. Change `Result<T, String>` command signatures in controller, startup, memory, hotkey, and discovery modules to `CmdResult<T>`. Map parse failures to `ProfileParseError`, serial-port failures to `SerialError`, and the rest to `Internal`.
4. Move `getErrorMessage` to `src/lib/error-message.ts` and use it for the listed invoke catches.
5. Unit-test the code string and `getErrorMessage`.
