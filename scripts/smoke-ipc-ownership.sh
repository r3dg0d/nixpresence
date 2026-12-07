#!/usr/bin/env bash
# Run actual daemon and CLI against only private, deliberately configured sockets.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
tools=
for tool in bash cat grep mkdir readlink rm sleep timeout; do
    path=$(command -v "$tool")
    resolved=$(readlink -f "$path")
    [[ "$resolved" == /nix/store/* ]]
    tools+=":${path%/*}:${resolved%/*}"
done
shell=$(readlink -f "$(command -v bash)")
if [[ -n "${NIXPRESENCE_TEST_BIN:-}" ]]; then
    binary=$(readlink -f "$NIXPRESENCE_TEST_BIN")
    [[ "$binary" == /nix/store/*/bin/nixpresence && -x "$binary" ]]
    printf 'Using immutable packaged binary: %s\n' "$binary"
else
    target=${CARGO_TARGET_DIR:-$PWD/target}
    cargo build --offline --locked --target-dir "$target"
    binary=$target/debug/nixpresence
fi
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
mkdir home config cache state data runtime config/nixpresence
export HOME=/fixture/home XDG_RUNTIME_DIR=/fixture/runtime XDG_CONFIG_HOME=/fixture/config
export XDG_CACHE_HOME=/fixture/cache XDG_STATE_HOME=/fixture/state XDG_DATA_HOME=/fixture/data
export XDG_CONFIG_DIRS=/fixture/config XDG_DATA_DIRS=/fixture/data
export DBUS_SESSION_BUS_ADDRESS=unix:path=/fixture/runtime/no-session-bus
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/fixture/runtime/no-system-bus
echo 'PASS separate net, IPC, PID, scratch config/runtime and no host devices'
cat >config/nixpresence/config.toml <<'TOML'
[general]
tick_secs = 0.2
[ipc]
socket = "/fixture/runtime/control.sock"
enabled = true
[discord]
enabled = false
[osc]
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
time = false
location = false
weather = false
TOML
sock=$XDG_RUNTIME_DIR/control.sock
daemon_pid=
finish() {
    if [[ -n "$daemon_pid" ]]; then kill -KILL "$daemon_pid" 2>/dev/null || :; fi
    wait 2>/dev/null || :
}
trap finish EXIT
expect_collision() {
    local result=0
    timeout --kill-after=1s 3s /nixpresence daemon >collision.log 2>&1 || result=$?
    if ((result != 1)) || ! grep -Fq 'control socket already exists' collision.log ||
        grep -Fq 'daemon started' collision.log; then
        printf 'Expected startup refusal; status=%s\n' "$result" >&2
        if [[ -S "$sock" ]]; then echo "collision path is a socket" >&2; fi
        cat collision.log >&2
        return 1
    fi
}
printf 'fixture-content\n' >"$sock"
expect_collision
[[ -f "$sock" && "$(<"$sock")" == fixture-content ]]
echo 'PASS existing regular file survives without starting daemon'
# Reuse the exact path only after verifying that it is our synthetic file.
rm -- "$sock"
/nixpresence daemon >daemon.log 2>&1 &
daemon_pid=$!
health() { /nixpresence status health; }
for _ in {1..80}; do
    if [[ "$(health)" == running ]]; then break; fi
    sleep .04
done
[[ "$(health)" == running && -S "$sock" ]]
expect_collision
[[ "$(health)" == running && -S "$sock" ]]
echo 'PASS duplicate refuses startup and original daemon still answers health'
kill -TERM "$daemon_pid"
wait "$daemon_pid"
daemon_pid=
[[ ! -e "$sock" && "$(health)" == unavailable ]]
echo 'PASS SIGTERM shuts down and removes only the daemon-owned socket'
/nixpresence daemon >restarted.log 2>&1 &
daemon_pid=$!
for _ in {1..80}; do
    if [[ "$(health)" == running ]]; then break; fi
    sleep .04
done
[[ "$(health)" == running && -S "$sock" ]]
[[ "$(/nixpresence ipc shutdown)" == ok ]]
wait "$daemon_pid"
daemon_pid=
[[ ! -e "$sock" && "$(health)" == unavailable ]]
echo 'PASS daemon restarts on same socket and IPC shutdown cleans up'
/nixpresence daemon >stale.log 2>&1 &
daemon_pid=$!
for _ in {1..80}; do
    if [[ "$(health)" == running ]]; then break; fi
    sleep .04
done
[[ "$(health)" == running && -S "$sock" ]]
kill -KILL "$daemon_pid"
wait "$daemon_pid" 2>/dev/null || :
daemon_pid=
[[ -S "$sock" && "$(health)" == unavailable ]]
expect_collision
[[ -S "$sock" && "$(health)" == unavailable ]]
echo 'PASS unclean-exit socket is left untouched and needs verified operator recovery'
rm -- "$sock"
/nixpresence daemon >replacement.log 2>&1 &
daemon_pid=$!
for _ in {1..80}; do
    if [[ "$(health)" == running ]]; then break; fi
    sleep .04
done
[[ "$(health)" == running && -S "$sock" ]]
rm -- "$sock"
printf 'replacement-fixture\n' >"$sock"
kill -TERM "$daemon_pid"
wait "$daemon_pid"
daemon_pid=
[[ -f "$sock" && "$(<"$sock")" == replacement-fixture ]]
echo 'PASS daemon exit preserves a separate file put at its old path'

STAGE
net=$(readlink /proc/self/ns/net)
ipc=$(readlink /proc/self/ns/ipc)
pid=$(readlink /proc/self/ns/pid)
[[ -n "$net" && -n "$ipc" && -n "$pid" ]]
bwrap --unshare-all --new-session --die-with-parent --clearenv \
    --ro-bind /nix/store /nix/store --ro-bind "$binary" /nixpresence \
    --proc /proc --dev /dev --tmpfs /run --tmpfs /tmp --bind "$root" /fixture \
    --setenv PATH "${tools#:}" --setenv HOST_NET "$net" --setenv HOST_IPC "$ipc" \
    --setenv HOST_PID "$pid" "$shell" /fixture/stage
