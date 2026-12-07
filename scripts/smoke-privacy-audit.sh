#!/usr/bin/env bash
# Actual read-only audit and preview CLI with configuration-only fixtures.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
tools=
for tool in bash cat mkdir grep readlink strace; do
    path=$(command -v "$tool")
    resolved=$(readlink -f "$path")
    [[ "$resolved" == /nix/store/* ]]
    tools+=":${path%/*}:${resolved%/*}"
done
shell=$(readlink -f "$(command -v bash)")
target=${CARGO_TARGET_DIR:-$PWD/target}
cargo build --offline --locked --target-dir "$target"
cat >"$root/stage" <<'STAGE'
set -euo pipefail
for ns in net ipc pid uts; do
    current=$(readlink "/proc/self/ns/$ns")
    name=HOST_${ns^^}
    test -n "$current"
    test "$current" != "${!name}"
done
for absent in /home /etc /run/user /run/dbus /dev/input /dev/dri /dev/snd /dev/video0; do test ! -e "$absent"; done
cd /fixture
umask 077
mkdir -p home runtime config/nixpresence cache state data
export HOME=/fixture/home XDG_RUNTIME_DIR=/fixture/runtime XDG_CONFIG_HOME=/fixture/config
export XDG_CACHE_HOME=/fixture/cache XDG_STATE_HOME=/fixture/state XDG_DATA_HOME=/fixture/data
export XDG_CONFIG_DIRS=/fixture/config XDG_DATA_DIRS=/fixture/data USER=fixture-audit-user
export DBUS_SESSION_BUS_ADDRESS=unix:path=/fixture/runtime/no-session-bus
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/fixture/runtime/no-system-bus
echo 'PASS verified private net, IPC, PID, UTS, config, runtime and devices before command'
cat >fixture.toml <<'TOML'
[general]
active_profile = "fixture"
[auto_profile]
enabled = false
[rotation]
mode = "static"
[privacy]
hide_hostname = false
hide_username = false
hide_ip = false
[osc]
enabled = false
[discord]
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
[profiles.fixture]
pages = ["fixture"]
[[pages]]
name = "fixture"
template = "fixture-audit-user fixture-audit-host 203.0.113.9 PRIVATE-AUDIT-MARKER"
TOML
cat fixture.toml >config/nixpresence/config.toml
invoke() {
    strace -f -qq -e trace=socket,connect,sendto,sendmsg,sendmmsg -o trace /nixpresence "$@"
    if [[ -s trace ]]; then cat trace >&2; return 1; fi
}
invoke preview >raw-fixture.txt
grep -Fq 'fixture-audit-user fixture-audit-host 203.0.113.9 PRIVATE-AUDIT-MARKER' raw-fixture.txt
invoke privacy audit >audit.txt
grep -Fq 'username appears in composition' audit.txt
grep -Fq 'hostname appears in composition' audit.txt
grep -Fq 'IPv4-like token appears in composition' audit.txt
if grep -Eq 'fixture-audit-(user|host)|203\.0\.113\.9|PRIVATE-AUDIT-MARKER|composed:' audit.txt; then
    echo 'Audit disclosed an input marker' >&2
    exit 1
fi
fixture=$(<fixture.toml)
fixture=${fixture/fixture-audit-user fixture-audit-host 203.0.113.9 PRIVATE-AUDIT-MARKER/PLAIN-NEUTRAL-TEXT}
printf '%s\n' "$fixture" >config/nixpresence/config.toml
invoke privacy audit >neutral.txt
grep -Fq 'audit: no recognized markers (not a complete privacy check)' neutral.txt
if grep -Fq 'PLAIN-NEUTRAL-TEXT' neutral.txt; then exit 1; fi
echo 'PASS neutral sample reports the narrow audit scope without printing the composition'
echo 'PASS actual audit flags all three marker categories without exposing composition or raw matches'
echo 'PASS raw preview/control confirms the synthetic sample contained all markers; no socket syscalls'
STAGE
net=$(readlink /proc/self/ns/net)
ipc=$(readlink /proc/self/ns/ipc)
pid=$(readlink /proc/self/ns/pid)
uts=$(readlink /proc/self/ns/uts)
[[ -n "$net" && -n "$ipc" && -n "$pid" && -n "$uts" ]]
bwrap --unshare-all --new-session --die-with-parent --clearenv --hostname fixture-audit-host \
    --ro-bind /nix/store /nix/store --ro-bind "$target/debug/nixpresence" /nixpresence \
    --proc /proc --dev /dev --tmpfs /run --tmpfs /tmp --bind "$root" /fixture \
    --setenv PATH "${tools#:}" --setenv HOST_NET "$net" --setenv HOST_IPC "$ipc" \
    --setenv HOST_PID "$pid" --setenv HOST_UTS "$uts" "$shell" /fixture/stage
