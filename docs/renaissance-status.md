# Project Renaissance status: NixPresence

## First milestone: native niri focus

- Confirmed on baseline `e014552`: the focused-window provider only supported Hyprland and X11, leaving native niri applications without focused-app badges.
- Implemented a newline-delimited native IPC request on an existing Unix socket. The provider prefers `NIRI_SOCKET`, falls back to an unambiguous same-user socket, and does not use stale XWayland focus when niri is active.
- Existing Discord behavior remains unchanged: a mapped app may use its window title as a tooltip. The README documents both controls for opting out.

## Verification and next actions

- Baseline: 48 unit tests and one OSC integration test passed.
- Updated: 51 unit tests and one OSC integration test passed. The separately invoked live IPC smoke test passed on niri 26.04 without sending Discord or VRChat activity.
- No new dependencies, desktop configuration changes, or remote changes. No latency or power benchmark was run.
- Next: measure focus polling overhead before choosing whether to add an event-driven observer; verify the badge mapping on representative niri app IDs with a test publisher.
