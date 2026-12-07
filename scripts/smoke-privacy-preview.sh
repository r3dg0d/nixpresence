#!/usr/bin/env bash
# Synthetic CLI acceptance; no potentially communicating test runs outside Bubblewrap.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
command -v bwrap cargo >/dev/null
tool_path=
for name in bash cat grep mkdir chmod python3 readlink sed strace; do
    path=$(command -v "$name")
    location=$(readlink -f "$path")
    [[ "$location" == /nix/store/* ]]
    # Preserve the invoked basename for multicall coreutils commands.
    tool_path+=":${path%/*}:${location%/*}"
done
shell=$(readlink -f "$(command -v bash)")
host_ns=$(readlink /proc/self/ns/net)
host_ipc=$(readlink /proc/self/ns/ipc)
[[ -n "$host_ns" && -n "$host_ipc" ]]
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
target=${CARGO_TARGET_DIR:-$PWD/target}
cargo build --offline --locked --target-dir "$target"
cat > "$root/stage.bash" <<'STAGE'
set -euo pipefail
private_ns=$(readlink /proc/self/ns/net)
test -n "$private_ns"
test "$private_ns" != "$HOST_NET_NS"
private_ipc=$(readlink /proc/self/ns/ipc)
test -n "$private_ipc"
test "$private_ipc" != "$HOST_IPC_NS"
for absent in /home /etc /dev/video0 /dev/snd; do test ! -e "$absent"; done
test ! -e /run/user
test ! -e /run/dbus
test ! -e /dev/input
test ! -e /dev/dri
cd /fixture
umask 077
mkdir -p home runtime config/nixpresence state cache data
chmod 700 runtime
export HOME=/fixture/home XDG_RUNTIME_DIR=/fixture/runtime XDG_CONFIG_HOME=/fixture/config
export XDG_STATE_HOME=/fixture/state XDG_CACHE_HOME=/fixture/cache XDG_DATA_HOME=/fixture/data
export DBUS_SESSION_BUS_ADDRESS=unix:path=/fixture/runtime/no-session-bus
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/fixture/runtime/no-system-bus
export USER=not-the-synthetic-user
printf '%s\n' 'PASS verified private network, filesystem, runtime and devices before CLI entry'
cat >config/nixpresence/config.toml <<'TOML'
[general]
active_profile = "vrchat"
[rotation]
mode = "static"
[auto_profile]
enabled = true
on_idle = "quiet"
on_vrchat = "vrchat"
[privacy]
redact_custom_patterns = ["PRIVATE-LITERAL"]
[custom]
message = "hello fixture-user at 203.0.113.9 PRIVATE-LITERAL"
[discord]
enabled = true
[discord.assets]
large_image = "https://example.invalid/NO-ARTWORK"
large_text = "NO-TOOLTIP"
[osc]
enabled = true
[weather]
enabled = true
[modules]
mpris = true
focused_app = true
vrchat = true
[profiles.quiet]
pages = ["missing", "quiet-page", "disabled"]
[profiles.vrchat]
pages = ["vr-page"]
[profiles.pinned]
pages = ["pin-page"]
[profiles.filtered]
pages = ["filtered-page"]
[[pages]]
name = "quiet-page"
template = "{custom}"
[[pages]]
name = "vr-page"
template = "{profile}/{vrchat}"
[[pages]]
name = "pin-page"
template = "{profile}/{hostname}"
[[pages]]
name = "filtered-page"
template = "{custom|truncate:6}"
[[pages]]
name = "disabled"
enabled = false
template = "must not appear"
TOML
# Deliberately configure communication-capable providers and destinations on,
# but the synthetic entry point must not attempt to open any socket at all.
preview() {
    local status=0
    strace -qq -f -e trace=socket,connect,sendto,sendmsg,sendmmsg -o network.trace \
        /nixpresence privacy preview "$@" || status=$?
    if [[ -s network.trace ]]; then
        printf '%s\n' 'Synthetic preview attempted socket-related syscalls' >&2
        return 99
    fi
    return "$status"
}
preview --json > idle.json
preview > human-off.txt
sed -i '/^\[privacy\]$/a hide_discord_assets = true' config/nixpresence/config.toml
preview --json > hidden-assets.json
preview > human-on.txt
preview --scenario vrchat --json > vrchat.json
preview --scenario vrchat --profile pinned --json > pinned.json
padding=$(python3 -c 'print("a" * 138 + "PRIVATE-LITERAL")')
preview --message "$padding" --json > truncated.json
preview --profile pinned > human.txt
preview --profile filtered --message PRIVATE-LITERAL --json > filtered.json
if preview --profile unknown --json > rejected.json 2>rejected.err; then
    printf '%s\n' 'Unknown profile should have failed' >&2
    exit 1
fi
test ! -s network.trace
grep -Fq 'unknown configured profile' rejected.err
sed -i 's/^vrchat = true$/vrchat = false/' config/nixpresence/config.toml
preview --scenario vrchat --json > disabled-detection.json
sed -i 's/^on_idle = "quiet"$/on_idle = "missing-profile"/' config/nixpresence/config.toml
preview --json > fallback.json
python3 - <<'PY'
import json
from pathlib import Path

def read(name):
    return json.loads(Path(name + ".json").read_text())

idle = read("idle")
assert idle["source"] == "synthetic" and not idle["simulated_vrchat_detected"]
assert idle["profile"] == "quiet" and idle["profile_source"] == "automatic"
assert idle["eligible_pages"] == ["quiet-page"] and idle["rotation"] == "static"
assert idle["chatbox"] == "hello [user] at [ip] [redacted]"
assert idle["privacy_settings"]["custom_pattern_count"] == 1
assert idle["preview_scope"] == "chatbox_only"
assert idle["privacy_settings"]["hide_discord_assets_configured"] is False
hidden = read("hidden-assets")
assert hidden["privacy_settings"]["hide_discord_assets_configured"] is True
assert hidden["chatbox"] == idle["chatbox"]
for name, state in [("human-on.txt", "on"), ("human-off.txt", "off")]:
    text = Path(name).read_text()
    assert "chatbox only" in text and "Discord activity and artwork are not previewed" in text
    assert f"Discord asset hiding configured: {state}." in text
for name in ["idle.json", "hidden-assets.json", "human-on.txt", "human-off.txt"]:
    assert "NO-ARTWORK" not in Path(name).read_text()
    assert "NO-TOOLTIP" not in Path(name).read_text()
print("PASS actual CLI: explicit Discord asset hiding on/off and chatbox-only scope; no asset data exposed")
vrchat = read("vrchat")
assert vrchat["simulated_vrchat_detected"] and vrchat["profile"] == "vrchat"
assert vrchat["eligible_pages"] == ["vr-page"] and vrchat["chatbox"] == "vrchat/VRChat"
pinned = read("pinned")
assert pinned["profile_source"] == "explicit" and pinned["profile"] == "pinned"
assert pinned["eligible_pages"] == ["pin-page"] and pinned["chatbox"] == "pinned/"
truncated = read("truncated")
assert truncated["chatbox_graphemes"] == truncated["chatbox_limit"] == 144
assert truncated["chatbox"].endswith("…") and "PRIV" not in truncated["chatbox"]
assert "Synthetic preview (no providers or outputs)" in Path("human.txt").read_text()
disabled = read("disabled-detection")
assert disabled["scenario"] == "vrchat" and not disabled["simulated_vrchat_detected"]
assert disabled["profile"] == "quiet"
fallback = read("fallback")
assert fallback["fallback_all_pages"] and fallback["eligible_pages"] == ["quiet-page", "vr-page", "pin-page", "filtered-page"]
filtered = read("filtered")
assert filtered["chatbox"] == "[reda…" and filtered["chatbox_graphemes"] == 6
print("PASS actual CLI: synthetic idle, automatic VRChat, explicit profile, enabled-page metadata")
print("PASS actual CLI: custom/IP/username redaction, omitted hostname, template-filter and grapheme-boundary redaction")
print("PASS actual CLI: unknown profile fails; no socket/connect/send syscalls in any preview")
PY
STAGE
bwrap --unshare-all --new-session --die-with-parent --clearenv \
    --ro-bind /nix/store /nix/store --ro-bind "$target/debug/nixpresence" /nixpresence \
    --proc /proc --dev /dev --tmpfs /run --tmpfs /tmp --bind "$root" /fixture \
    --setenv HOST_NET_NS "$host_ns" --setenv HOST_IPC_NS "$host_ipc" --setenv PATH "${tool_path#:}" \
    -- "$shell" /fixture/stage.bash
