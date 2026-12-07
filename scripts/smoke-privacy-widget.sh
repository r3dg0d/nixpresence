#!/usr/bin/env bash
# Actual packaged widget/CLI under nested Wayland with no host sockets or devices.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
command -v bwrap cargo >/dev/null
weston=${WESTON_BIN:-weston}
niri=${NIRI_BIN:-niri}
qs=${QUICKSHELL_BIN:-quickshell}
[[ "${MESA_EGL_JSON:-}" == /nix/store/* && -f "$MESA_EGL_JSON" ]]
tool_path=
for name in bash cat grep mkdir chmod python3 readlink sha256sum sleep strace timeout wc wtype "$weston" "$niri" "$qs"; do
    p=$(command -v "$name")
    exe=$(readlink -f "$p")
    [[ "$exe" == /nix/store/* ]]
    tool_path+=":${p%/*}:${exe%/*}"
done
shell=$(readlink -f "$(command -v bash)")
host_ns=$(readlink /proc/self/ns/net)
host_ipc=$(readlink /proc/self/ns/ipc)
[[ -n "$host_ns" && -n "$host_ipc" ]]
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
cargo build --offline --locked --target-dir "${CARGO_TARGET_DIR:-$PWD/target}"
cp -R packaging/inir/{widget,smoke-privacy-widget.qml} "$root/"
printf '#!%s\nexec %s /private/wrapper.bash "$@"\n' "$shell" "$shell" > "$root/cli"
chmod 700 "$root/cli"
cat > "$root/wrapper.bash" <<'WRAPPER'
set -euo pipefail
if [[ "$*" == 'status health' ]]; then
    printf 'unavailable\n'
    exit 0
fi
[[ "$#" == 5 || "$#" == 6 ]]
[[ "$1 $2 $3 $4" == 'privacy preview --json --scenario' ]]
[[ "$5" == idle || "$5" == vrchat ]]
if [[ "$#" == 6 ]]; then [[ "$6" == --profile=* ]]; fi
printf '%s\n' "$*" >> /private/preview-calls
if [[ "$PREVIEW_MODE" == malformed ]]; then
    printf '%s\n' '{"source":"live","chatbox":"do not render"}'
    exit 0
fi
if [[ "$PREVIEW_MODE" == late ]]; then sleep 0.7; fi
status=0
strace -qq -f -e trace=socket,connect,sendto,sendmsg,sendmmsg -o /private/network.trace \
    /nixpresence "$@" > /private/raw-preview.json || status=$?
if [[ -s /private/network.trace ]]; then
    cat /private/network.trace >> /private/network-violations
    exit 99
fi
if [[ "$status" != 0 ]]; then exit "$status"; fi
if [[ "$PREVIEW_MODE" == legacy || "$PREVIEW_MODE" == badflag ]]; then
    python3 - "$PREVIEW_MODE" <<'PYTHON'
import json, sys
from pathlib import Path
data = json.loads(Path("/private/raw-preview.json").read_text())
if sys.argv[1] == "legacy":
    del data["preview_scope"]
    del data["privacy_settings"]["hide_discord_assets_configured"]
else:
    data["privacy_settings"]["hide_discord_assets_configured"] = "on"
print(json.dumps(data))
PYTHON
else
    cat /private/raw-preview.json
fi
WRAPPER
cat > "$root/stage.bash" <<'STAGE'
set -euo pipefail
cd /private
umask 077
net=$(readlink /proc/self/ns/net)
test -n "$net"
test "$net" != "$HOST_NET_NS"
ipc=$(readlink /proc/self/ns/ipc)
test -n "$ipc"
test "$ipc" != "$HOST_IPC_NS"
for absent in /home /etc /dev/video0 /dev/snd; do test ! -e "$absent"; done
for absent in /run/user /run/dbus /dev/dri /dev/input; do test ! -e "$absent"; done
mkdir -p home runtime config/nixpresence cache state data
chmod 700 runtime
export HOME=/private/home XDG_RUNTIME_DIR=/private/runtime XDG_CONFIG_HOME=/private/config
export XDG_CACHE_HOME=/private/cache XDG_STATE_HOME=/private/state XDG_DATA_HOME=/private/data
export XDG_CONFIG_DIRS=/private/config XDG_DATA_DIRS=/private/data
export DBUS_SESSION_BUS_ADDRESS=unix:path=/private/runtime/no-session-bus
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/private/runtime/no-system-bus
export LIBGL_ALWAYS_SOFTWARE=1 QT_QUICK_BACKEND=software QT_QPA_PLATFORM=wayland CUDA_VISIBLE_DEVICES=
export LANG=C.UTF-8 LC_ALL=C.UTF-8 NIXPRESENCE_WIDGET_BIN=/private/cli
printf '%s\n' 'PASS sealed network, runtime, config and devices before any widget/CLI launch'
weston_pid= niri_pid=
cleanup() {
    for pid in "$niri_pid" "$weston_pid"; do
        [[ -z "$pid" ]] || kill "$pid" 2>/dev/null || :
    done
    wait 2>/dev/null || :
}
trap cleanup EXIT
wait_until() {
    for _ in {1..80}; do
        if "$@"; then return; fi
        sleep .08
    done
    printf 'Timed out waiting for %s\n' "$*" >&2
    return 1
}
find_socket() {
    for path in "$XDG_RUNTIME_DIR"/niri.wayland-*."$niri_pid".sock; do
        if [[ -S "$path" ]]; then printf '%s\n' "$path"; return; fi
    done
    return 1
}
"$WESTON" --backend=headless --renderer=pixman --no-config --idle-time=0 \
    --socket=nixpresence-privacy-weston --width=1000 --height=750 >weston.log 2>&1 &
weston_pid=$!
wait_until test -S "$XDG_RUNTIME_DIR/nixpresence-privacy-weston"
printf 'prefer-no-csd\n' > niri.kdl
WAYLAND_DISPLAY=nixpresence-privacy-weston RUST_LOG=niri=info "$NIRI" -c /private/niri.kdl >niri.log 2>&1 &
niri_pid=$!
wait_until find_socket >/dev/null
export NIRI_SOCKET=$(find_socket)
display0=${NIRI_SOCKET##*/niri.}
export WAYLAND_DISPLAY=${display0%%.*}
test -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
cat > config/nixpresence/config.toml <<'TOML'
[general]
active_profile = "vrchat"
[rotation]
mode = "static"
[auto_profile]
enabled = true
on_idle = "quiet"
on_vrchat = "vrchat"
[discord.assets]
large_image = "https://example.invalid/NO-ARTWORK"
large_text = "NO-TOOLTIP"
[privacy]
hide_discord_assets = true
redact_custom_patterns = ["PRIVATE-LITERAL"]
[custom]
message = "hello fixture-user 203.0.113.9 PRIVATE-LITERAL"
[profiles.quiet]
pages = ["quiet"]
[profiles.vrchat]
pages = ["vr"]
[profiles.pinned]
pages = ["pin"]
[[pages]]
name = "quiet"
template = "{custom}"
[[pages]]
name = "vr"
template = "{profile}/{vrchat}"
[[pages]]
name = "pin"
template = "{profile}"
TOML
original=$(sha256sum config/nixpresence/config.toml)
for case in real legacy badflag malformed late; do
    export PREVIEW_MODE="$case"
    : >preview-calls
    timeout 13s "$QS" --no-color --path /private/smoke-privacy-widget.qml >"$case.log" 2>&1
    grep -F 'PASS packaged privacy preview:' "$case.log"
    if [[ "$case" == real ]]; then
        [[ $(wc -l <preview-calls) == 5 ]]
        grep -Fx 'privacy preview --json --scenario vrchat --profile=--not-a-profile' preview-calls >/dev/null
    else
        [[ $(wc -l <preview-calls) == 1 ]]
    fi
done
test "$original" = "$(sha256sum config/nixpresence/config.toml)"
test ! -e "$XDG_RUNTIME_DIR/nixpresence.sock"
test ! -e /private/network-violations
printf '%s\n' 'PASS manual-preview call counts; no profile or socket mutations; no CLI socket-related syscalls'
STAGE

if ! timeout --kill-after=5s 45s bwrap --unshare-all --new-session --die-with-parent --clearenv \
    --ro-bind /nix/store /nix/store --ro-bind "${CARGO_TARGET_DIR:-$PWD/target}/debug/nixpresence" /nixpresence \
    --proc /proc --dev /dev --tmpfs /run --tmpfs /tmp --bind "$root" /private \
    --setenv HOST_NET_NS "$host_ns" --setenv HOST_IPC_NS "$host_ipc" --setenv PATH "${tool_path#:}" \
    --setenv WESTON "$(readlink -f "$(command -v "$weston")")" \
    --setenv NIRI "$(readlink -f "$(command -v "$niri")")" \
    --setenv QS "$(readlink -f "$(command -v "$qs")")" \
    --setenv __EGL_VENDOR_LIBRARY_FILENAMES "$MESA_EGL_JSON" \
    -- "$shell" /private/stage.bash; then
    for log in "$root"/*.log; do
        if [[ -f "$log" ]]; then printf '\n--- %s ---\n' "${log##*/}" >&2; tail -18 "$log" >&2; fi
    done
    exit 1
fi
