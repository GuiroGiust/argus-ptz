POPOUT-WINDOW: the Cameras title bar opens the active camera in a native `popout` window that follows the selection.
One capture pump per session fans each frame out to every subscriber, so a second start_video no longer cancels the first.
Closing the pop-out releases only its lease. Closing main closes the pop-out and is the only window that stops input and PTZ.
Branch task/POPOUT-WINDOW from a8a13f4. Draft PR. Spec §7.1 describes the built pop-out.
cargo test --lib 449 passed (exit 0). clippy default and e2e-mock-video exit 0. tsc exit 0. vitest 495 passed (exit 0).
