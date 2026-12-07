#!/usr/bin/env bash
# No live display or daemon connections; runs only the private provider test.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
weston="${WESTON_BIN:-weston}"
niri="${NIRI_BIN:-niri}"
quickshell="${QUICKSHELL_BIN:-quickshell}"
for tool in "$weston" "$niri" "$quickshell" cargo python3 timeout; do
    command -v "$tool" >/dev/null
done
binary=$(cargo test --locked --offline --bin nixpresence --no-run --message-format=json |
    python3 -c 'import json,sys; messages=[json.loads(line) for line in sys.stdin]; print(next(x["executable"] for x in messages if x.get("executable") and x["target"]["name"] == "nixpresence"))')
[[ -x "$binary" ]]
[[ "${MESA_EGL_JSON:-}" == /nix/store/* && -f "$MESA_EGL_JSON" ]]
shell=$(readlink -f "$(command -v bash)")
tool_path=
for tool in bash readlink cat mkdir rm tail touch sleep grep python3 timeout mktemp; do
    path=$(command -v "$tool")
    executable=$(readlink -f "$path")
    [[ "$executable" == /nix/store/* ]]
    tool_path+=":${path%/*}:${executable%/*}"
done
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
cat >"$scratch/stage" <<'STAGE'
set -euo pipefail
for ns in net ipc pid; do
    current=$(readlink "/proc/self/ns/$ns")
    name=HOST_${ns^^}
    [[ -n "$current" && "$current" != "${!name}" ]]
done
for absent in /home /etc /run/user /run/dbus /dev/input /dev/dri /dev/snd /dev/video0; do
    [[ ! -e "$absent" ]]
done
echo 'PASS verified private net, IPC, PID, config/runtime and devices before compositor launch'
weston=$WESTON niri=$NIRI quickshell=$QUICKSHELL binary=/nixpresence-test
root=$(mktemp -d /fixture/session.XXXXXXXX)
weston_pid= main_pid= other_pid= main_window_pid= other_window_pid= test_pid=
cleanup() {
    local result=$?
    if ((result != 0)); then
        for log in "$root"/*.log; do
            [[ ! -f "$log" ]] || { printf '\n--- %s ---\n' "${log##*/}"; tail -25 "$log"; }
        done >&2
    fi
    for pid in "$test_pid" "$main_window_pid" "$other_window_pid" "$main_pid" "$other_pid" "$weston_pid"; do
        [[ -z "$pid" ]] || kill "$pid" 2>/dev/null || :
    done
    wait 2>/dev/null || :
    rm -rf -- "$root"
}
trap cleanup EXIT
mkdir -m700 "$root"/{runtime,home,config,cache,state,data,control}
touch "$root/control/private-niri-test"
export HOME="$root/home" XDG_RUNTIME_DIR="$root/runtime" XDG_CONFIG_HOME="$root/config"
export XDG_CACHE_HOME="$root/cache" XDG_STATE_HOME="$root/state" XDG_DATA_HOME="$root/data"
export XDG_CONFIG_DIRS="$root/config" XDG_DATA_DIRS="$root/data"
export XDG_CURRENT_DESKTOP=niri LIBGL_ALWAYS_SOFTWARE=1 QT_QUICK_BACKEND=software
export QT_QPA_PLATFORM=wayland CUDA_VISIBLE_DEVICES=
unset DISPLAY WAYLAND_DISPLAY NIRI_SOCKET NIRI_CONFIG HYPRLAND_INSTANCE_SIGNATURE
export DBUS_SESSION_BUS_ADDRESS="unix:path=$root/runtime/no-session-bus"
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$root/runtime/no-system-bus"
export LANG=C.UTF-8 LC_ALL=C.UTF-8
export NIXPRESENCE_NIRI_SMOKE_CONTROL="$root/control"

wait_until() {
    local i
    for i in {1..100}; do
        if "$@"; then return; fi
        sleep 0.08
    done
    printf 'Timed out waiting for %s\n' "$*" >&2
    return 1
}
find_socket() {
    local pid=$1 path
    for path in "$XDG_RUNTIME_DIR"/niri.wayland-*."$pid".sock; do
        if [[ -S "$path" ]]; then printf '%s\n' "$path"; return; fi
    done
    return 1
}
display_for() {
    local name=${1##*/niri.}
    printf '%s\n' "${name%%.*}"
}
focus_is() {
    NIRI_SOCKET="$1" "$niri" msg --json focused-window 2>/dev/null |
        python3 -c 'import json,sys; x=json.load(sys.stdin); sys.exit(not x or x.get("title") != sys.argv[1] or not x.get("app_id"))' "$2" 2>/dev/null
}
output_count() {
    NIRI_SOCKET="$1" "$niri" msg --json outputs |
        python3 -c 'import json,sys; print(len(json.load(sys.stdin)))'
}

"$binary" providers::focused::tests:: --nocapture

"$weston" --backend=headless --renderer=pixman --no-config --idle-time=0 \
    --socket=nixpresence-weston --width=1000 --height=700 >"$root/weston.log" 2>&1 &
weston_pid=$!
wait_until test -S "$XDG_RUNTIME_DIR/nixpresence-weston"
printf 'prefer-no-csd\n' > "$root/niri.kdl"
cat > "$root/focus.qml" <<'QML'
import QtQuick
import Quickshell
ShellRoot {
    FloatingWindow {
        implicitWidth: 220
        implicitHeight: 80
        title: Quickshell.env("NIXPRESENCE_FOCUS_TITLE")
        Text { anchors.centerIn: parent; text: "Private focus fixture" }
    }
}
QML

WAYLAND_DISPLAY=nixpresence-weston RUST_LOG=niri=info "$niri" -c "$root/niri.kdl" >"$root/main.log" 2>&1 &
main_pid=$!
wait_until find_socket "$main_pid" >/dev/null
original=$(find_socket "$main_pid")
display=$(display_for "$original")
WAYLAND_DISPLAY="$display" NIXPRESENCE_FOCUS_TITLE="NixPresence focus before restart" \
    "$quickshell" --no-color --path "$root/focus.qml" >"$root/first-window.log" 2>&1 &
main_window_pid=$!
wait_until focus_is "$original" "NixPresence focus before restart"

WAYLAND_DISPLAY=nixpresence-weston RUST_LOG=niri=info "$niri" -c "$root/niri.kdl" >"$root/other.log" 2>&1 &
other_pid=$!
wait_until find_socket "$other_pid" >/dev/null
other=$(find_socket "$other_pid")
other_display=$(display_for "$other")
[[ "$display" != "$other_display" ]]
WAYLAND_DISPLAY="$other_display" NIXPRESENCE_FOCUS_TITLE="NixPresence other display fixture" \
    "$quickshell" --no-color --path "$root/focus.qml" >"$root/other-window.log" 2>&1 &
other_window_pid=$!
wait_until focus_is "$other" "NixPresence other display fixture"
printf 'Private compositor outputs: primary=%s competing=%s (separate compositors)\n' \
    "$(output_count "$original")" "$(output_count "$other")"
NIRI_SOCKET="$original" "$niri" msg version

NIRI_SOCKET="$original" timeout 55s "$binary" \
    --exact providers::focused::tests::private_niri_restart --ignored --nocapture > "$root/provider.log" 2>&1 &
test_pid=$!
wait_until test -f "$root/control/initial"
kill "$main_pid"
wait "$main_pid" 2>/dev/null || :
main_pid=
kill "$main_window_pid" 2>/dev/null || :
wait "$main_window_pid" 2>/dev/null || :
main_window_pid=
wait_until test -f "$root/control/cleared"
wait_until focus_is "$other" "NixPresence other display fixture"

WAYLAND_DISPLAY=nixpresence-weston RUST_LOG=niri=info "$niri" -c "$root/niri.kdl" >"$root/replacement.log" 2>&1 &
main_pid=$!
wait_until find_socket "$main_pid" >/dev/null
replacement=$(find_socket "$main_pid")
[[ "$replacement" != "$original" && "$(display_for "$replacement")" == "$display" ]]
WAYLAND_DISPLAY="$display" NIXPRESENCE_FOCUS_TITLE="NixPresence focus after restart" \
    "$quickshell" --no-color --path "$root/focus.qml" >"$root/replacement-window.log" 2>&1 &
main_window_pid=$!
wait_until focus_is "$replacement" "NixPresence focus after restart"
wait "$test_pid"
test_pid=
grep -F '1 passed; 0 failed' "$root/provider.log" >/dev/null
cat "$root/provider.log"
STAGE
net=$(readlink /proc/self/ns/net)
ipc=$(readlink /proc/self/ns/ipc)
pid=$(readlink /proc/self/ns/pid)
[[ -n "$net" && -n "$ipc" && -n "$pid" ]]
bwrap --unshare-all --new-session --die-with-parent --clearenv \
    --ro-bind /nix/store /nix/store --ro-bind "$binary" /nixpresence-test \
    --proc /proc --dev /dev --tmpfs /run --tmpfs /tmp --bind "$scratch" /fixture \
    --setenv PATH "${tool_path#:}" --setenv HOST_NET "$net" --setenv HOST_IPC "$ipc" --setenv HOST_PID "$pid" \
    --setenv WESTON "$(readlink -f "$(command -v "$weston")")" \
    --setenv NIRI "$(readlink -f "$(command -v "$niri")")" \
    --setenv QUICKSHELL "$(readlink -f "$(command -v "$quickshell")")" \
    --setenv __EGL_VENDOR_LIBRARY_FILENAMES "$MESA_EGL_JSON" "$shell" /fixture/stage
