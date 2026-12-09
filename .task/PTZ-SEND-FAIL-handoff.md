# PTZ-SEND-FAIL

Consecutive PTZ send errors are counted in `SendFailTracker`. At `PTZ_SEND_FAIL_LIMIT` (10 ticks, ~0.5 s while moving) the loop drops the cached transport without a stop, sets that camera to Error, emits `camera-status-changed`, and clears its last pose.
A successful send resets the count. The first failure in a 5 s window logs one warn per camera.
The existing 5 s reconnect loop probes Error cameras and flips them back to Connected; the next tick then rebuilds the transport.
Tests cover the five new `ptz_controller` cases. Existing switch-stop and cancel-stop tests stay in this file.
Laptop gate: unplug a USB-serial adapter or the OBSBOT mid-move and the camera shows Error within about a second; replug and it returns to Connected and moves without selecting another camera. VISCA UDP is out of scope.
