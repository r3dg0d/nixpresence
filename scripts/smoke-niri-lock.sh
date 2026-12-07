#!/usr/bin/env bash
# Real niri session lock test, with no daemon/provider launch or host access.
set -euo pipefail
[[ "${MESA_EGL_JSON:-}" == /nix/store/* && -f "$MESA_EGL_JSON" ]]
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
resolve() { readlink -f "$(command -v "$1")"; }
weston=$(resolve "${WESTON_BIN:-weston}")
niri=$(resolve "${NIRI_BIN:-niri}")
qs=$(resolve "${QUICKSHELL_BIN:-quickshell}")
bash=$(resolve bash)
tools=
for p in "$weston" "$niri" "$qs" "$bash" $(for bin in readlink mkdir cat chmod sleep grep python3; do resolve "$bin"; done); do
    [[ "$p" == /nix/store/* ]]
    tools+="${p%/*}:"
done
binary=$(cargo test --locked --offline --bin nixpresence --no-run --message-format=json |
    python3 -c 'import json,sys; print(next(x["executable"] for x in map(json.loads,sys.stdin) if x.get("executable") and x["target"]["name"] == "nixpresence"))')
[[ -x "$binary" ]]
cat > "$scratch/stage" <<'STAGE'
set -euo pipefail
for ns in net ipc; do
    id=$(readlink "/proc/self/ns/$ns")
    [[ -n "$id" && "$id" != "$HOST_NET" && "$id" != "$HOST_IPC" ]]
done
for p in /home /etc /run/user /run/dbus /dev/input /dev/dri /dev/snd /dev/video0; do [[ ! -e "$p" ]]; done
cd /fixture
umask 077
mkdir home run cfg cache state data control
: >control/private-lock-test
export LANG=C.UTF-8 LC_ALL=C.UTF-8
export HOME=/fixture/home XDG_RUNTIME_DIR=/fixture/run XDG_CONFIG_HOME=/fixture/cfg
export XDG_CACHE_HOME=/fixture/cache XDG_STATE_HOME=/fixture/state XDG_DATA_HOME=/fixture/data
export XDG_CONFIG_DIRS=/fixture/cfg XDG_DATA_DIRS=/fixture/data
export LIBGL_ALWAYS_SOFTWARE=1 QT_QUICK_BACKEND=software QT_QPA_PLATFORM=wayland
export DBUS_SESSION_BUS_ADDRESS=unix:path=/fixture/run/no-session-bus
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/fixture/run/no-system-bus
echo 'PASS sealed network, IPC, runtime/config and devices before compositor launch'
/nixpresence-test outputs::discord::tests::privacy_ --nocapture
pids=()
finish() {
    local result=$?
    if ((result)); then for log in ./*.log; do [[ ! -f "$log" ]] || cat "$log" >&2; done; fi
    if ((${#pids[@]})); then kill "${pids[@]}" 2>/dev/null || :; fi
    wait 2>/dev/null || :
}
trap finish EXIT
wait_for() {
    for _ in {1..100}; do if "$@"; then return; fi; sleep .08; done
    echo "Timed out: $*" >&2; return 1
}
"$WESTON" --backend=headless --renderer=pixman --no-config --idle-time=0 \
    --socket=fixture-weston --width=960 --height=680 >weston.log 2>&1 &
pids+=("$!")
wait_for test -S "$XDG_RUNTIME_DIR/fixture-weston"
printf 'prefer-no-csd\n' > niri.kdl
WAYLAND_DISPLAY=fixture-weston "$NIRI" -c /fixture/niri.kdl >niri.log 2>&1 &
pid=$!
pids+=("$pid")
find_socket() {
    for socket in "$XDG_RUNTIME_DIR"/niri.wayland-*."$pid".sock; do
        if [[ -S "$socket" ]]; then export NIRI_SOCKET=$socket; return; fi
    done
    return 1
}
wait_for find_socket
display=${NIRI_SOCKET##*/niri.}
export WAYLAND_DISPLAY=${display%%.*}
cat >focus.qml <<'QML'
import QtQuick
import Quickshell
ShellRoot {
    FloatingWindow {
        implicitWidth: 200
        implicitHeight: 80
        title: "Synthetic focus fixture"
    }
}
QML
"$QS" --no-color --path /fixture/focus.qml >focus.log 2>&1 &
pids+=("$!")
focus_is_fixture() {
    "$NIRI" msg --json focused-window | python3 -c 'import json,sys; x=json.load(sys.stdin); sys.exit(not(x and x.get("title")=="Synthetic focus fixture" and x.get("app_id")))'
}
wait_for focus_is_fixture
/nixpresence-test --exact providers::focused::tests::private_niri_lock --ignored --nocapture >provider.log 2>&1 &
provider_pid=$!
pids+=("$provider_pid")
wait_for test -f control/seen
"$NIRI" msg version
"$NIRI" msg --json outputs | python3 -c 'import json,sys; print("Outputs within this nested niri:", len(json.load(sys.stdin)))'
cat >lock.qml <<'QML'
import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
ShellRoot {
    WlSessionLock {
        id: lock
        locked: true
        onSecureStateChanged: if (secure) console.log("FIXTURE_SECURE")
        WlSessionLockSurface { Rectangle { anchors.fill: parent; color: "black" } }
    }
    IpcHandler {
        target: "fixture"
        function unlock(): void { lock.locked = false; console.log("FIXTURE_UNLOCK_REQUESTED") }
    }
}
QML
"$QS" --no-color --path /fixture/lock.qml >lock.log 2>&1 &
pids+=("$!")
wait_for grep -Fq FIXTURE_SECURE lock.log
"$NIRI" msg --json focused-window | python3 -c '
import json,sys
x=json.load(sys.stdin)
if x is None:
    print("Secure lock: compositor FocusedWindow is null")
else:
    sys.exit("Unexpected focus payload during lock")
'
: >control/secure
wait_for test -f control/cleared
"$QS" --no-color --path /fixture/lock.qml ipc call fixture unlock
wait_for grep -Fq FIXTURE_UNLOCK_REQUESTED lock.log
wait_for focus_is_fixture
echo 'PASS compositor focus identifies synthetic window after requested unlock'
: >control/unlocked
wait "$provider_pid"
cat provider.log
STAGE
net=$(readlink /proc/self/ns/net)
ipc=$(readlink /proc/self/ns/ipc)
[[ -n "$net" && -n "$ipc" ]]
bwrap --unshare-all --new-session --die-with-parent --clearenv \
    --ro-bind /nix/store /nix/store --proc /proc --dev /dev --tmpfs /run --tmpfs /tmp \
    --bind "$scratch" /fixture --ro-bind "$binary" /nixpresence-test --setenv PATH "${tools%:}" \
    --setenv HOST_NET "$net" --setenv HOST_IPC "$ipc" \
    --setenv WESTON "$weston" --setenv NIRI "$niri" --setenv QS "$qs" \
    --setenv __EGL_VENDOR_LIBRARY_FILENAMES "$MESA_EGL_JSON" \
    "$bash" /fixture/stage
