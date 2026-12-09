# Implementation plan — Pop-out window

Chosen design: one pump per session fans out to N subscribers. `start_video` / `stop_video` keep their signatures. `CameraFeed` is unchanged.

1. `VideoSession::subscribe` / `unsubscribe`. The first subscriber is the only one that starts the pump.
2. The pump encodes each frame once and sends a clone to every live subscriber. A failed send or a set cancel drops that subscriber only.
3. `stop_video` removes one lease. Remaining viewers return `alreadyPending`. The last viewer arms the existing soft-stop (`scheduled`). An unknown lease is `stale`.
4. Disconnect and capture failure call `cancel_all` (pump plus every subscriber) and drop the session. Capture failure does not join the capture thread.
5. `open_popout_window` builds label `popout` at `index.html?view=popout`, or focuses it. `CloseRequested` shutdown runs only when the label is `main`, and that path also closes the pop-out.
6. `main.tsx` renders `PopoutApp` for `?view=popout`. The pop-out follows `camera-selected` and does not start input, PTZ, or a control probe.
