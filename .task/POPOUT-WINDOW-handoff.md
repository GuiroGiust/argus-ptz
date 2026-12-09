POPOUT-WINDOW: the Cameras title bar opens the active camera in a native `popout` window that follows the selection.
One capture pump per session fans each frame out to every subscriber, so a second start_video no longer cancels the first.
Closing the pop-out releases only its lease. Closing main closes the pop-out and is the only window that stops input and PTZ.
Branch task/POPOUT-WINDOW from a8a13f4. Draft PR. Spec §7.1 describes the built pop-out.
cargo test --lib 449 passed (exit 0). clippy default and e2e-mock-video exit 0. tsc exit 0. vitest 495 passed (exit 0).

## rust review (argus-rust, 2026-12-08)
findings + fixes (commit 4cd5d24):
- pop-out close leaked its leases: React cleanup does not run when a webview is destroyed, so stop_video never came. lib.rs now handles WindowEvent::Destroyed for non-main windows -> release_window_subscribers(label). Subscribers carry an owner label (start_video takes the injected tauri::Webview; no IPC arg change). Last viewer gone -> same soft-stop path as stop_video.
- pump removed subscribers on a failed send, so a later stop_video on that lease came back Stale and the session never soft-stopped. Now a failed send only sets cancel; membership changes only via stop_video / window destroy / cancel_all.
- open_popout_window was a sync command: building a webview window from a sync command deadlocks on Windows. Made async.
- soft-stop grace task factored to spawn_soft_stop_grace; arm_soft_stop shared by stop_video and window release.
- new tests: popout_close_releases_only_its_subscribers, popout_close_as_last_viewer_arms_soft_stop, failed_send_keeps_lease_stoppable.
ok as-is: pip switch ordering (subscribe/unsubscribe under vm guard, finish_soft_stop checks 0 subs + closing lease), one pump per session, lock order vm -> subs -> cm -> pending, close handler main-only, capability (default.json + "popout", only core:default + window self-controls).
gates (box): test --lib 452 pass exit 0; --features e2e-mock-video 460 pass exit 0; clippy both exit 0; rustfmt clean on touched lines; merge-tree origin/main clean.
laptop: check closing the pop-out on Windows (no hang; main feed keeps running; camera soft-stops if the pop-out was its only viewer).

