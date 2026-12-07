#!/usr/bin/env bash
# Device-free probe: two virtual Weston parent outputs, one nested niri.
set -euo pipefail
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
shell=$(readlink -f "$(command -v bash)")
tool_path=
for name in bash cat grep mkdir python3 readlink sleep timeout; do
    path=$(command -v "$name")
    resolved=$(readlink -f "$path")
    [[ "$resolved" == /nix/store/* ]]
    tool_path+=":${path%/*}:${resolved%/*}"
done
weston=$(readlink -f "$(command -v "${WESTON_BIN:-weston}")")
niri=$(readlink -f "$(command -v "${NIRI_BIN:-niri}")")
qs=$(readlink -f "$(command -v "${QUICKSHELL_BIN:-quickshell}")")
for path in "$weston" "$niri" "$qs" "${MESA_EGL_JSON:-}"; do [[ "$path" == /nix/store/* && -f "$path" ]]; done
net=$(readlink /proc/self/ns/net)
ipc=$(readlink /proc/self/ns/ipc)
pid=$(readlink /proc/self/ns/pid)
[[ -n "$net" && -n "$ipc" && -n "$pid" ]]
cat >"$root/stage" <<'STAGE'
set -euo pipefail
for ns in net ipc pid; do
    current=$(readlink "/proc/self/ns/$ns")
    name=HOST_${ns^^}
    [[ -n "$current" && "$current" != "${!name}" ]]
done
for absent in /home /etc /run/user /run/dbus /dev/input /dev/dri /dev/snd /dev/video0; do [[ ! -e "$absent" ]]; done
cd /fixture
umask 077
mkdir home runtime config cache state data
export HOME=/fixture/home XDG_RUNTIME_DIR=/fixture/runtime XDG_CONFIG_HOME=/fixture/config
export XDG_CACHE_HOME=/fixture/cache XDG_STATE_HOME=/fixture/state XDG_DATA_HOME=/fixture/data
export XDG_CONFIG_DIRS=/fixture/config XDG_DATA_DIRS=/fixture/data
export DBUS_SESSION_BUS_ADDRESS=unix:path=/fixture/runtime/no-session-bus
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/fixture/runtime/no-system-bus
export LIBGL_ALWAYS_SOFTWARE=1 QT_QUICK_BACKEND=software QT_QPA_PLATFORM=wayland LANG=C.UTF-8 LC_ALL=C.UTF-8
printf '%s\n' 'PASS verified private net, IPC, PID, scratch HOME/XDG and no host devices before launch'
pids=()
cleanup() {
    local code=$?
    if ((code)); then for log in ./*.log; do [[ ! -f "$log" ]] || cat "$log" >&2; done; fi
    if ((${#pids[@]})); then kill "${pids[@]}" 2>/dev/null || :; fi
    wait 2>/dev/null || :
}
trap cleanup EXIT
wait_for() {
    for _ in {1..100}; do if "$@"; then return; fi; sleep .08; done
    printf 'Timeout: %s\n' "$*" >&2
    return 1
}
"$WESTON" --backend=headless --renderer=pixman --no-config --idle-time=0 \
    --socket=root-weston --width=1280 --height=800 >weston-root.log 2>&1 &
pids+=("$!")
wait_for test -S "$XDG_RUNTIME_DIR/root-weston"
WAYLAND_DISPLAY=root-weston "$WESTON" --backend=wayland --renderer=pixman --no-config --idle-time=0 \
    --output-count=2 --socket=dual-weston --width=640 --height=480 >weston-dual.log 2>&1 &
pids+=("$!")
wait_for test -S "$XDG_RUNTIME_DIR/dual-weston"
cat >screens.qml <<'QML'
import QtQuick
import Quickshell
ShellRoot {
    Timer {
        interval: 200
        running: true
        onTriggered: {
            const screens = Quickshell.screens.map(screen => screen.name);
            console.info("FIXTURE_OUTPUTS " + JSON.stringify(screens));
            Qt.exit(screens.length === 2 ? 0 : 1);
        }
    }
}
QML
WAYLAND_DISPLAY=dual-weston timeout 8s "$QS" --no-color --path /fixture/screens.qml >screens.log 2>&1
grep -F FIXTURE_OUTPUTS screens.log
printf 'prefer-no-csd\n' > niri.kdl
WAYLAND_DISPLAY=dual-weston "$NIRI" -c /fixture/niri.kdl >niri.log 2>&1 &
niri_pid=$!
pids+=("$niri_pid")
find_socket() {
    for socket in "$XDG_RUNTIME_DIR"/niri.wayland-*."$niri_pid".sock; do
        if [[ -S "$socket" ]]; then export NIRI_SOCKET=$socket; return; fi
    done
    return 1
}
wait_for find_socket
"$NIRI" msg version
"$NIRI" msg --json outputs | python3 -c '
import json,sys
outputs = json.load(sys.stdin)
print("Output count in exactly one nested niri:", len(outputs))
print("Nested niri output names:", ", ".join(sorted(outputs)))
if not outputs:
    sys.exit("Nested compositor did not produce an output")
if len(outputs) == 1:
    print("BLOCKED: Weston exported two outputs but niri nested winit exported only one")
else:
    print("CAPABILITY: niri exported multiple outputs; focus switching/removal not exercised by this probe")
'
if "$NIRI" --headless --help >headless.log 2>&1; then
    echo 'Headless option recognized; inspect before deciding whether multi-output is feasible.'
else
    grep -F "unexpected argument '--headless'" headless.log
fi
actions=$("$NIRI" msg action --help)
if grep -Eq '(^|[[:space:]])(create-output|add-output)([[:space:]]|$)' <<< "$actions"; then
    echo 'An IPC output creation action is available; further testing required.'
else
    echo 'No create-output or add-output in cached niri IPC action help'
fi
STAGE
bwrap --unshare-all --new-session --die-with-parent --clearenv \
    --ro-bind /nix/store /nix/store --proc /proc --dev /dev --tmpfs /run --tmpfs /tmp \
    --bind "$root" /fixture --setenv PATH "${tool_path#:}" --setenv HOST_NET "$net" \
    --setenv HOST_IPC "$ipc" --setenv HOST_PID "$pid" --setenv WESTON "$weston" \
    --setenv NIRI "$niri" --setenv QS "$qs" --setenv __EGL_VENDOR_LIBRARY_FILENAMES "$MESA_EGL_JSON" \
    "$shell" /fixture/stage
