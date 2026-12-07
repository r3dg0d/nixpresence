# Renaissance release notes: NixPresence

**Unreleased local changes** on `renaissance/nixpresence-niri`. No tag, publication,
desktop activation, or real presence test is implied.

## Highlights

- Local control requests have bounded length, idle time and concurrent
  handlers. The control CLI reports daemon refusal or a missing reply
  with a nonzero exit status.

- Native niri focused-window IPC no longer needs to launch an external CLI every poll.
  It clears absent focus and can recover from a stale preferred socket when exactly
  one replacement matches the display, without following a different compositor.
- The widget's health check, the daemon and the interactive CLI commands now use the
  same `[ipc].socket`. An explicitly disabled IPC endpoint is not probed. Disabled
  OSC also suppresses the final chatbox-clear packet on graceful shutdown.
- The optional iNiR status card ships as Nix package data and can be enabled
  separately in Home Manager without starting the daemon. It reports daemon
  reachability, not Discord or VRChat readiness, and distinguishes a missing
  CLI, a failed check and a deadline.

## Offline verification

The final Rust verification compiled the locked targets offline, then ran their
test executables inside Bubblewrap with independently checked private network,
filesystem/runtime, and device namespaces. **53 unit and 5 integration tests
passed; 2 independent opt-ins were skipped.** IPC tests cover precedence of the
configured socket, a nonresponding peer, and no probes when IPC is disabled.

Reproduce the real widget/CLI/daemon check with cached Cargo dependencies and
local Bubblewrap, niri, Quickshell, wtype, Weston and software Mesa EGL:

```sh
WESTON_BIN=/nix/store/.../bin/weston \
MESA_EGL_JSON=/nix/store/.../share/glvnd/egl_vendor.d/50_mesa.json \
./scripts/smoke-widget-daemon.sh
```

In this fixture the actual card accepted synthetic Space under private Wayland,
reached the actual daemon over a nondefault Unix socket, showed Unavailable when
that socket was stale, and returned to Running after restart. Discord, OSC,
weather and desktop providers were disabled, and live sockets and devices were
not exposed. Separately, a private niri restart test verified recovery
after the compositor itself restarted, with a competing isolated display still
running.

## What remains unverified

Private and one-time live iNiR trials established card placement and removal.
The live trial used an inert status reply. Physical input, Discord and VRChat
publishing, focus changes across multiple outputs in the same compositor, and
lock-screen privacy remain outside this preview. An empty focus reply alone
cannot detect a lock, and a configured window-title tooltip may expose document
or page names. See the [README](../README.md) for opt-in, privacy and rollback
instructions.
