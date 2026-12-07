# nixpresence

NixOS-friendly **VRChat chatbox** compositor + optional **Discord Rich Presence (HTTPS app badges / focused window)** daemon.

Independent **MIT** implementation inspired by the *ideas* behind MagicChatBox — **not** a port
of that proprietary codebase. Music comes from **MPRIS** (Kopuz preferred by name); Kopuz gRPC
is optional best-effort.

## Quick start

```bash
cd ~/Projects/nixpresence
cargo build --release
./target/release/nixpresence config init
./target/release/nixpresence doctor
./target/release/nixpresence preview
./target/release/nixpresence test osc          # harmless msg → 127.0.0.1:9000
./target/release/nixpresence daemon --stdout   # foreground
```

Systemd user unit (after install):

```bash
systemctl --user enable --now nixpresence.service
```

## Architecture

```
Providers → shared State → Template/Compositor → Outputs (vrchat_osc, discord, stdout)
```

## Discord

Create **your own** Discord Application ID.  
**Never** use Kopuz’s id `1470087339639443658`.  
Default `[discord.music] mode = "coexist"` — do not fight Kopuz/arrpc music presence.

Rich Presence images prefer **HTTPS URLs**, with portal **asset keys** as
fallback (`prefer_https = true`). Upload keys under Developer Portal → your
Application → **Rich Presence → Art Assets**. Ship a NixOS snowflake as key
`nixos` (see [`assets/discord/`](./assets/discord/)). Local/`file://` art is
skipped by default — Discord cannot fetch localhost.

```bash
export NIXPRESENCE_DISCORD_APP_ID=your_id   # for tests
```

### Focused window badges on niri

nixpresence reads the focused window via niri's native IPC without launching
`niri msg` on each poll. `NIRI_SOCKET` is preferred. A user service missing
that variable can use a single current user's niri socket in `XDG_RUNTIME_DIR`;
`WAYLAND_DISPLAY`, if set, narrows the match. If more than one socket still
matches, nixpresence does not guess. If the preferred socket stops responding,
nixpresence can recover to one unambiguous replacement; a valid reply with
no focused window does not trigger a fallback. To explicitly select the current session
from its terminal, run `systemctl --user import-environment NIRI_SOCKET WAYLAND_DISPLAY`
and restart your enabled nixpresence user service when convenient.

When the focused app has a matching Discord asset, its window title can be
used as the badge tooltip (including document names or page titles). To disable
focused window collection, set `[modules] focused_app = false`. To keep badges
without displaying titles, set a fixed `small_text` in `[discord.assets]`.

An empty focus response clears the captured app and title on the next poll,
but this is **not** a lock detector or a promise to clear a previously published
Discord activity on locking. Disable focused-window collection if you do not
want window metadata shared.

### Optional iNiR widget

Copy the **contents** of `packaging/inir/widget/` from a checkout, or of
`share/nixpresence/widgets/nixpresence/` in the Nix package output, into
`${XDG_CONFIG_HOME:-$HOME/.config}/inir/widgets/nixpresence/`, ensure a version
of `nixpresence` with `status health` is on iNiR's PATH, then select
**NixPresence** in the iNiR custom widget picker. Remove that subdirectory to
uninstall the widget. Building or installing the Nix package does not activate
the widget or modify your iNiR settings.

For declarative setup, import `homeManagerModules.nixpresence` from the
NixPresence flake in your Home Manager configuration:

```nix
xdg.enable = true;
programs.nixpresence.widget.enable = true;
# services.nixpresence.enable remains a separate choice.
```

Home Manager adds only its own widget directory. If you previously copied the
widget manually into the same path, move that copy somewhere safe before the
first activation; the module does not force replacement. To roll back, remove
the widget opt-in or revert to the prior Home Manager generation. Any separately
enabled daemon or other widget is unaffected. You still choose the placement
in iNiR's picker.

The widget checks the local daemon socket every 15 seconds while loaded; click
to refresh. **Running** means that socket answered, not that Discord or VRChat
is connected. **Unavailable** means the daemon did not answer. Separate states
show when the CLI cannot start, a check fails, or it times out. Set
`NIXPRESENCE_WIDGET_BIN` in iNiR’s environment to select a trusted executable
if `nixpresence` is not on PATH. The widget does not start the daemon, edit
configuration, or inspect or display activity text. The widget's health check
and CLI IPC commands use the same `[ipc].socket` as the daemon. If you override
it, use an absolute socket path and run the CLI and daemon with the same
NixPresence configuration.

### Local daemon control socket

When IPC is enabled, the daemon must bind its configured socket before
starting outputs. It won't replace an existing file or socket. SIGTERM,
Ctrl-C, and `nixpresence ipc shutdown` release a socket that daemon owns.
After a hard kill or crash, a stale socket can remain. Before removing
one, verify the prior daemon is stopped, the path is the configured
socket, and no other service owns it. Do not remove a regular file or
symlink to work around startup refusal.

Control requests are single UTF-8 lines of up to 4,096 bytes, excluding
the line ending. A connection that sends no complete request within five
seconds is closed. The daemon services up to 32 clients at once, and the
CLI exits with an error if its request is rejected or the reply is
absent, invalid, or times out. Retry after a busy connection clears.

### Preview privacy rules without running providers

```sh
nixpresence privacy preview --scenario idle --json
nixpresence privacy preview --scenario vrchat
nixpresence privacy preview --profile default --message 'fixture-user · 203.0.113.9'
```

This command only reads the NixPresence configuration and renders the initial
chatbox composition using fixed stand-in values. It does not probe the desktop,
media players, runtime sockets or live VRChat state, or send anything to OSC or
Discord. The report shows the effective profile, its selection rule, enabled
pages, rotation mode, privacy settings and final chatbox length. The scenario
respects whether the VRChat detector is configured; an explicit profile pins
an existing profile without applying the automatic switch.

This is not the ordinary provider-backed `preview` command and not a complete
privacy audit: it does not inspect real activity or Discord assets/tooltips,
run a rotation cycle, verify all sensitive values, or approximate a current
session. The preview reports whether `hide_discord_assets` is configured
on or off, without inspecting or rendering Discord artwork or activity.
Configured templates and custom messages may contain literal private text. Review preview output before sharing it; the lexical redactor
does not detect all identifiers, network address forms, or private facts.
Filtered token values are redacted before filtering, with another check over
the composed line; fragments transformed separately across tokens can still
escape literal matching.

The separate `nixpresence privacy audit` command checks one chatbox
composition with enabled live providers and reports recognized marker
categories, not the composition or matched values. It does not publish.
Use the synthetic preview above if you don't want to query providers.

Discord's details, state and asset tooltips also apply the configured
lexical redactions before shortening text. Asset keys and URLs are not
redacted and can identify your active app. To omit NixPresence's Discord
image keys, URLs and tooltips entirely, set `hide_discord_assets = true`
under `[privacy]`. This is off by default and does not hide details/state
or control activity published by other apps.

## License

MIT — see [LICENSE](./LICENSE).


## Chatbox pages (defaults)

Rotating pages include status/custom, Discord add-me, music, **local** (`{time}` + `{location}` + `{weather}` via Open-Meteo), system (`{cpu_short}` …), and GPU.
Location/weather are opt-in in config (`[location]` / `[weather]`) so privacy defaults stay safe.
