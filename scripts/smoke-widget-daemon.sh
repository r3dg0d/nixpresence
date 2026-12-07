#!/usr/bin/env bash
# Reproduce the real widget/CLI/daemon lifecycle with no real network, IPC or device access.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
weston="${WESTON_BIN:-weston}"
quickshell="${QUICKSHELL_BIN:-quickshell}"
niri="${NIRI_BIN:-niri}"
tool_path=
command -v bwrap cargo >/dev/null
for tool in bash grep mkdir chmod touch sleep timeout readlink wtype "$weston" "$quickshell" "$niri"; do
    location=$(readlink -f "$(command -v "$tool")")
    if [[ "$location" != /nix/store/* ]]; then
        printf 'Sandbox tools must come from the Nix store: %s\n' "$tool" >&2
        exit 1
    fi
    tool_path+=":${location%/*}"
done
bash_path=$(readlink -f "$(command -v bash)")
weston_path=$(readlink -f "$(command -v "$weston")")
niri_path=$(readlink -f "$(command -v "$niri")")
quickshell_path=$(readlink -f "$(command -v "$quickshell")")
cargo build --offline --locked --target-dir "${CARGO_TARGET_DIR:-$PWD/target}"
cp --reflink=auto "${CARGO_TARGET_DIR:-$PWD/target}/debug/nixpresence" "$root/cli"
cp -R packaging/inir/widget "$root/widget"
cp packaging/inir/smoke-daemon.qml "$root/smoke.qml"
cat > "$root/test.bash" <<'STAGE'
set -euo pipefail
umask 077
cd /smoke
private_net_ns=$(readlink /proc/self/ns/net)
test -n "$private_net_ns"
test -n "$HOST_NET_NS"
test "$private_net_ns" != "$HOST_NET_NS"
test ! -e /dev/dri
test ! -e /dev/input
test ! -e /run/user
test ! -e /run/dbus
printf '%s\n' 'PASS fixture isolation: separate network; no live sockets, DRM or input devices'
mkdir -p home runtime config cache state data
chmod 700 runtime
export HOME=/smoke/home XDG_RUNTIME_DIR=/smoke/runtime XDG_CONFIG_HOME=/smoke/config
export XDG_CACHE_HOME=/smoke/cache XDG_STATE_HOME=/smoke/state XDG_DATA_HOME=/smoke/data
export XDG_CONFIG_DIRS=/smoke/config XDG_DATA_DIRS=/smoke/data
export DBUS_SESSION_BUS_ADDRESS=unix:path=/smoke/runtime/no-session-bus
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/smoke/runtime/no-system-bus
export QT_QPA_PLATFORM=wayland QT_QUICK_BACKEND=software LIBGL_ALWAYS_SOFTWARE=1 CUDA_VISIBLE_DEVICES=
export NIXPRESENCE_WIDGET_BIN=/smoke/cli
export XDG_CURRENT_DESKTOP=niri LANG=C.UTF-8 LC_ALL=C.UTF-8
"$WESTON_BIN" --backend=headless --renderer=pixman --no-config --idle-time=0 \
    --socket=nixpresence-widget-weston --width=1000 --height=700 > weston.log 2>&1 &
weston_pid=$!
niri_pid= qs_pid= daemon_pid=
cleanup() {
    for pid in "$daemon_pid" "$qs_pid" "$niri_pid" "$weston_pid"; do
        [[ -z "$pid" ]] || kill "$pid" 2>/dev/null || :
    done
    wait 2>/dev/null || :
}
trap cleanup EXIT

wait_until() {
    for _ in {1..90}; do
        if "$@"; then return; fi
        sleep .08
    done
    printf 'Timed out waiting for %s\n' "$*" >&2
    return 1
}
find_niri() {
    for path in /smoke/runtime/niri.wayland-*."$niri_pid".sock; do
        if [[ -S "$path" ]]; then printf '%s\n' "$path"; return; fi
    done
    return 1
}
ipc() {
    QT_QPA_PLATFORM=offscreen timeout 2s "$QUICKSHELL_BIN" --no-color --path /smoke/smoke.qml ipc call lifecycle "$1" 2>/dev/null
}
label_is() {
    ipc label | grep -Fx "NixPresence · $1" >/dev/null
}
health_is_running() {
    [[ "$(/smoke/cli status health)" == running ]]
}

wait_until test -S /smoke/runtime/nixpresence-widget-weston
printf 'prefer-no-csd\n' > niri.kdl
WAYLAND_DISPLAY=nixpresence-widget-weston RUST_LOG=niri=info "$NIRI_BIN" -c /smoke/niri.kdl > niri.log 2>&1 &
niri_pid=$!
wait_until find_niri >/dev/null
export NIRI_SOCKET=$(find_niri)
display=${NIRI_SOCKET##*/niri.}
export WAYLAND_DISPLAY=${display%%.*}
test -S "/smoke/runtime/$WAYLAND_DISPLAY"
# The config path comes from the same actual binary; no package default is relied on.
config=$(/smoke/cli config path)
[[ "$config" == /smoke/config/*/config.toml ]]
mkdir -p "${config%/*}"
cat > "$config" <<'TOML'
[general]
tick_secs = 0.2
[osc]
enabled = false
[discord]
enabled = false
[hardware]
nvml = false
[weather]
enabled = false
[modules]
system = false
hardware = false
nixos = false
kernel = false
network = false
mpris = false
kopuz = false
vrchat = false
focused_app = false
custom = false
location = false
time = false
weather = false
[ipc]
enabled = true
socket = "/smoke/runtime/alternate/control.sock"
TOML
/smoke/cli config validate --file "$config" | grep -F 'discord.enabled=false' >/dev/null
"$QUICKSHELL_BIN" --no-color --path /smoke/smoke.qml > quickshell.log 2>&1 &
qs_pid=$!
if ! wait_until label_is Unavailable; then
    "$QUICKSHELL_BIN" --path /smoke/smoke.qml ipc call lifecycle label >&2 || :
    exit 1
fi
printf '%s\n' 'PASS real card: Unavailable before daemon start'
start_daemon() {
    /smoke/cli daemon > "$1" 2>&1 &
    daemon_pid=$!
    wait_until health_is_running
    test -S /smoke/runtime/alternate/control.sock
    test ! -e /smoke/runtime/nixpresence.sock
}
stop_daemon() {
    test "$(/smoke/cli ipc shutdown)" == ok
    wait "$daemon_pid"
    daemon_pid=
}
refresh_to() {
    ipc refresh >/dev/null
    wait_until label_is "$1"
}
start_daemon first-daemon.log
ipc focus >/dev/null
focused() {
    ipc focused | grep -Fx true >/dev/null
}
wait_until focused
# Only the test compositor's verified socket is visible inside this namespace.
wtype -P space -s 70 -p space
wait_until label_is Running
printf '%s\n' 'PASS real card: Space focused and refreshed through the custom socket'
test "$(/smoke/cli status set 'private lifecycle fixture')" = ok
/smoke/cli status clear | grep -Fx ok >/dev/null
printf '%s\n' 'PASS CLI: status set and clear reached the same custom socket'
stop_daemon
# Graceful shutdown removes the daemon's own custom socket.
test ! -e /smoke/runtime/alternate/control.sock
test "$(/smoke/cli status health)" = unavailable
refresh_to Unavailable
printf '%s\n' 'PASS real card: Unavailable after IPC shutdown removed the custom socket'
start_daemon second-daemon.log
refresh_to Running
printf '%s\n' 'PASS real card: Running after real daemon restart at same private socket'
stop_daemon
refresh_to Unavailable
printf '%s\n' 'PASS real card: Unavailable after final graceful shutdown'
for log in first-daemon.log second-daemon.log; do
    grep -F 'IPC shutdown' "$log" >/dev/null
    if grep -E 'OSC clear failed|Discord not ready' "$log" >/dev/null; then
        printf 'Unexpected output-related log: %s\n' "$log" >&2
        exit 1
    fi
done
STAGE
extra=()
if [[ -n "${MESA_EGL_JSON:-}" ]]; then
    [[ "$MESA_EGL_JSON" == /nix/store/* && -f "$MESA_EGL_JSON" ]]
    extra+=(--setenv __EGL_VENDOR_LIBRARY_FILENAMES "$MESA_EGL_JSON")
fi
if ! timeout --kill-after=5s 45s bwrap --unshare-all --new-session --die-with-parent --clearenv \
    --ro-bind /nix/store /nix/store --proc /proc --dev /dev --tmpfs /run --tmpfs /tmp \
    --bind "$root" /smoke --setenv PATH "${tool_path#:}" \
    --setenv HOST_NET_NS "$(readlink /proc/self/ns/net)" \
    --setenv WESTON_BIN "$weston_path" --setenv NIRI_BIN "$niri_path" \
    --setenv QUICKSHELL_BIN "$quickshell_path" "${extra[@]}" \
    -- "$bash_path" /smoke/test.bash; then
    for file in "$root"/*.log; do
        if [[ -f "$file" ]]; then
            printf '\n--- %s ---\n' "${file##*/}" >&2
            tail -25 "$file" >&2
        fi
    done
    exit 1
fi
