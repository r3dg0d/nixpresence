//! Focused window detection (niri / Hyprland / X11) for Discord small_image.
use super::State;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::{
    fs::{FileTypeExt, MetadataExt},
    net::UnixStream,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tracing::debug;

#[derive(Debug, Default)]
pub struct FocusedAppProvider;

impl FocusedAppProvider {
    pub fn new() -> Self {
        Self
    }

    pub fn refresh(&self, state: &mut State) {
        state.focused_app = None;
        state.focused_title = None;

        let explicit_niri = std::env::var_os("NIRI_SOCKET")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from);
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let is_niri = desktop.split(':').any(|d| d.eq_ignore_ascii_case("niri"));
        let display = std::env::var("WAYLAND_DISPLAY").ok();
        if let Some(window) = probe_niri(
            explicit_niri.as_deref(),
            &crate::util::runtime_dir(),
            display.as_deref(),
            is_niri,
            desktop.is_empty(),
        ) {
            if let Some((app_id, title)) = window {
                state.focused_app = Some(app_id);
                state.focused_title = title;
            }
            return;
        }

        if let Some((class, title)) = detect_hyprland() {
            state.focused_app = Some(class);
            state.focused_title = title;
            return;
        }
        if let Some((class, title)) = detect_x11() {
            state.focused_app = Some(class);
            state.focused_title = title;
        }
    }
}

const NIRI_IPC_TIMEOUT: Duration = Duration::from_millis(250);
const NIRI_RESPONSE_MAX: u64 = 64 * 1024;

type FocusedWindow = Option<(String, Option<String>)>;

// The outer option marks niri as authoritative, even when its focus is empty
// or IPC is temporarily down. The inner option is the actual focused window.
fn probe_niri(
    explicit: Option<&Path>,
    runtime: &Path,
    display: Option<&str>,
    is_niri: bool,
    desktop_unknown: bool,
) -> Option<FocusedWindow> {
    if let Some(path) = explicit {
        if let Some(focus) = query_niri(path) {
            // A successful empty response is not evidence of a stale socket.
            return Some(focus);
        }
    } else if !is_niri && !desktop_unknown {
        return None;
    }

    let display = display
        .and_then(|path| path.rsplit('/').next())
        .filter(|name| !name.is_empty());
    let expected_display = if let Some(path) = explicit {
        // A stale explicit socket is still a session selector. Do not fall
        // through to an arbitrary compositor if WAYLAND_DISPLAY is unset.
        // A custom/external socket or conflicting display cannot safely be
        // recovered by looking for other sockets under this runtime.
        let Some(original_display) = niri_socket_display(path) else {
            return Some(None);
        };
        if path.parent() != Some(runtime) || display.is_some_and(|name| name != original_display) {
            return Some(None);
        }
        Some(original_display)
    } else {
        display
    };

    if let Some(path) = discover_niri_socket(runtime, expected_display, explicit) {
        return Some(query_niri(&path).flatten());
    }
    if explicit.is_some() || is_niri {
        Some(None)
    } else {
        None
    }
}

fn niri_socket_display(path: &Path) -> Option<&str> {
    let raw = path
        .file_name()?
        .to_str()?
        .strip_prefix("niri.")?
        .strip_suffix(".sock")?;
    let (display, pid) = raw.rsplit_once('.')?;
    let display_number = display.strip_prefix("wayland-")?;
    if display_number.is_empty()
        || !display_number.bytes().all(|byte| byte.is_ascii_digit())
        || pid.parse::<u32>().ok().filter(|pid| *pid > 0).is_none()
    {
        return None;
    }
    Some(display)
}

fn discover_niri_socket(
    runtime: &Path,
    display: Option<&str>,
    exclude: Option<&Path>,
) -> Option<PathBuf> {
    let mut sockets = std::fs::read_dir(runtime).ok()?.filter_map(|entry| {
        let entry = entry.ok()?;
        let path = entry.path();
        if Some(path.as_path()) == exclude {
            return None;
        }
        let wayland_display = niri_socket_display(&path)?;
        if display.is_some_and(|expected| expected != wayland_display) {
            return None;
        }
        let metadata = std::fs::symlink_metadata(&path).ok()?;
        (metadata.file_type().is_socket()
            && metadata.uid() == nix::unistd::Uid::effective().as_raw())
        .then_some(path)
    });
    let first = sockets.next()?;
    // If a nested session is active and no display disambiguates them, don't
    // guess which desktop's window titles this service should read.
    sockets.next().is_none().then_some(first)
}

fn niri_response(socket: &Path) -> Option<Value> {
    let mut stream = UnixStream::connect(socket).ok()?;
    stream.set_read_timeout(Some(NIRI_IPC_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(NIRI_IPC_TIMEOUT)).ok()?;
    stream.write_all(b"\"FocusedWindow\"\n").ok()?;
    let mut response = Vec::new();
    BufReader::new(stream)
        .take(NIRI_RESPONSE_MAX)
        .read_until(b'\n', &mut response)
        .ok()?;
    if response.last() != Some(&b'\n') {
        return None;
    }
    serde_json::from_slice(&response).ok()
}

fn query_niri(socket: &Path) -> Option<FocusedWindow> {
    let response = niri_response(socket)?;
    let window = response.get("Ok")?.get("FocusedWindow")?;
    if window.is_null() {
        return Some(None);
    }
    if !window.is_object() {
        return None;
    }
    let normalized = |key: &str| {
        window
            .get(key)?
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    Some(normalized("app_id").map(|app_id| (app_id, normalized("title"))))
}

/// Resolve a tool that systemd units often miss (minimal PATH).
fn resolve_bin(name: &str) -> Option<std::path::PathBuf> {
    // Absolute / relative path as given
    let as_path = std::path::Path::new(name);
    if as_path.is_absolute() && as_path.is_file() {
        return Some(as_path.to_path_buf());
    }
    // PATH lookup
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':').filter(|s| !s.is_empty()) {
            let candidate = std::path::Path::new(dir).join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    // NixOS / common fallbacks (user systemd often strips PATH)
    for dir in ["/run/current-system/sw/bin", "/usr/bin", "/bin"] {
        let candidate = std::path::Path::new(dir).join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let local = std::path::Path::new(&home).join(".local/bin").join(name);
        if local.is_file() {
            return Some(local);
        }
        // /etc/profiles/per-user/<user>/bin
        if let Some(user) = std::path::Path::new(&home).file_name() {
            let prof = std::path::Path::new("/etc/profiles/per-user")
                .join(user)
                .join("bin")
                .join(name);
            if prof.is_file() {
                return Some(prof);
            }
        }
    }
    None
}

/// Run a binary with a clean dynamic linker env so NixOS system tools
/// (hyprctl) are not broken by cargo/dev LD_LIBRARY_PATH pollution.
fn run_clean(bin: &str, args: &[&str]) -> Option<String> {
    let Some(path) = resolve_bin(bin) else {
        debug!(
            bin,
            "focused-app binary not found on PATH or NixOS fallbacks"
        );
        return None;
    };
    let mut cmd = Command::new(&path);
    cmd.args(args);
    cmd.env_remove("LD_LIBRARY_PATH");
    cmd.env_remove("LD_PRELOAD");
    // Ensure hyprland socket vars survive even if somehow cleared
    match cmd.output() {
        Ok(out) if out.status.success() => {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if s.is_empty() {
                None
            } else {
                Some(s)
            }
        }
        Ok(out) => {
            debug!(
                bin,
                status = ?out.status,
                stderr = %String::from_utf8_lossy(&out.stderr).trim(),
                "focused-app probe failed"
            );
            None
        }
        Err(e) => {
            debug!(bin, error = %e, "focused-app binary missing");
            None
        }
    }
}

fn detect_hyprland() -> Option<(String, Option<String>)> {
    // Prefer hyprctl when HYPRLAND_INSTANCE_SIGNATURE is set (or socket dir exists).
    let has_sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some();
    let rt = crate::util::runtime_dir();
    let has_sock = rt.join("hypr").is_dir();
    if !has_sig && !has_sock {
        return None;
    }
    let json = run_clean("hyprctl", &["activewindow", "-j"])?;
    if json == "{}" || json == "null" {
        return None;
    }
    let v: Value = serde_json::from_str(&json).ok()?;
    let class = v
        .get("class")
        .and_then(|c| c.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let title = v
        .get("title")
        .and_then(|c| c.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some((class, title))
}

fn detect_x11() -> Option<(String, Option<String>)> {
    // xprop -id $(xdotool getactivewindow) WM_CLASS WM_NAME
    let id = run_clean("xdotool", &["getactivewindow"])?;
    let out = run_clean("xprop", &["-id", &id, "WM_CLASS", "WM_NAME"])?;
    let mut class = None;
    let mut title = None;
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("WM_CLASS(STRING) = ") {
            // "instance", "Class"
            let parts: Vec<&str> = rest.split(',').collect();
            if let Some(last) = parts.last() {
                let c = last.trim().trim_matches('"');
                if !c.is_empty() {
                    class = Some(c.to_string());
                }
            }
        } else if let Some(rest) = line.strip_prefix("WM_NAME(STRING) = ") {
            let t = rest.trim().trim_matches('"');
            if !t.is_empty() {
                title = Some(t.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("WM_NAME(UTF8_STRING) = ") {
            let t = rest.trim().trim_matches('"');
            if !t.is_empty() {
                title = Some(t.to_string());
            }
        }
    }
    class.map(|c| (c, title))
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::os::unix::net::UnixListener;

    fn with_reply(reply: &str) -> Option<(String, Option<String>)> {
        let runtime = tempfile::tempdir().unwrap();
        let path = runtime.path().join("test.sock");
        let listener = UnixListener::bind(&path).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let (mut socket, _) = listener.accept().unwrap();
                let mut request = String::new();
                BufReader::new(&socket).read_line(&mut request).unwrap();
                assert_eq!(request, "\"FocusedWindow\"\n");
                socket.write_all(reply.as_bytes()).unwrap();
            });
            query_niri(&path).flatten()
        })
    }

    #[test]
    fn reads_and_normalizes_niri_focused_window() {
        assert_eq!(
            with_reply("{\"Ok\":{\"FocusedWindow\":{\"app_id\":\" org.mozilla.firefox \",\"title\":\" Docs \"}}}\n"),
            Some(("org.mozilla.firefox".into(), Some("Docs".into())))
        );
        assert_eq!(
            with_reply("{\"Ok\":{\"FocusedWindow\":{\"app_id\":\"foot\",\"title\":null}}}\n"),
            Some(("foot".into(), None))
        );
    }

    #[test]
    fn niri_empty_or_broken_focus_is_not_a_window() {
        for response in [
            "{\"Ok\":{\"FocusedWindow\":null}}\n",
            "{\"Ok\":{\"FocusedWindow\":{\"app_id\":\"  \"}}}\n",
            "{\"Err\":\"invalid request\"}\n",
            "invalid JSON\n",
            "{\"Ok\":{\"FocusedWindow\":{\"app_id\":\"foot\"}}}",
        ] {
            assert_eq!(with_reply(response), None);
        }
    }

    #[test]
    fn socket_discovery_matches_display_and_rejects_ambiguity() {
        let runtime = tempfile::tempdir().unwrap();
        let first = runtime.path().join("niri.wayland-1.42.sock");
        let second = runtime.path().join("niri.wayland-2.43.sock");
        let _first = UnixListener::bind(&first).unwrap();
        std::fs::write(runtime.path().join("niri.wayland-9.44.sock"), "").unwrap();
        std::os::unix::fs::symlink(&first, runtime.path().join("niri.wayland-8.45.sock")).unwrap();
        assert_eq!(
            discover_niri_socket(runtime.path(), None, None),
            Some(first.clone())
        );
        let _second = UnixListener::bind(second).unwrap();
        assert_eq!(discover_niri_socket(runtime.path(), None, None), None);
        assert_eq!(
            discover_niri_socket(runtime.path(), Some("wayland-1"), None),
            Some(first)
        );
        assert_eq!(
            discover_niri_socket(runtime.path(), Some("wayland-0"), None),
            None
        );
    }

    #[test]
    fn stale_socket_reconnects_only_to_the_matching_display() {
        let runtime = tempfile::tempdir().unwrap();
        let stale = runtime.path().join("niri.wayland-1.42.sock");
        // Dropping the listener simulates a stale socket still in the runtime directory.
        drop(UnixListener::bind(&stale).unwrap());
        let other = runtime.path().join("niri.wayland-2.44.sock");
        let other_listener = UnixListener::bind(other).unwrap();
        other_listener.set_nonblocking(true).unwrap();
        for (path, display) in [
            (stale.clone(), None),
            (stale.clone(), Some("wayland-2")),
            (runtime.path().join("custom.sock"), Some("wayland-2")),
            (runtime.path().join("foreign/niri.wayland-2.45.sock"), None),
        ] {
            assert_eq!(
                probe_niri(Some(&path), runtime.path(), display, true, false),
                Some(None)
            );
        }
        assert_eq!(
            other_listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let replacement = runtime.path().join("niri.wayland-1.43.sock");
        let listener = UnixListener::bind(replacement).unwrap();

        std::thread::scope(|scope| {
            scope.spawn(|| {
                for reply in [
                    b"{\"Ok\":{\"FocusedWindow\":{\"app_id\":\"foot\"}}}\n".as_slice(),
                    b"{\"Ok\":{\"FocusedWindow\":null}}\n".as_slice(),
                    b"{\"Ok\":{\"FocusedWindow\":{\"app_id\":\"org.mozilla.firefox\"}}}\n"
                        .as_slice(),
                ] {
                    let (mut socket, _) = listener.accept().unwrap();
                    let mut request = String::new();
                    BufReader::new(&socket).read_line(&mut request).unwrap();
                    assert_eq!(request, "\"FocusedWindow\"\n");
                    socket.write_all(reply).unwrap();
                }
            });
            let focus = |display| probe_niri(Some(&stale), runtime.path(), display, true, false);
            assert_eq!(focus(None), Some(Some(("foot".into(), None))));
            assert_eq!(focus(Some("wayland-1")), Some(None));
            assert_eq!(
                focus(Some("/private/runtime/wayland-1")),
                Some(Some(("org.mozilla.firefox".into(), None)))
            );
        });
    }

    #[test]
    #[ignore = "reads the local niri IPC socket but never publishes presence"]
    fn live_niri_ipc_response() {
        let path = std::env::var_os("NIRI_SOCKET").expect("run inside a niri session");
        let response = niri_response(Path::new(&path)).expect("niri returned no IPC response");
        assert!(response
            .get("Ok")
            .and_then(|r| r.get("FocusedWindow"))
            .is_some());
    }

    #[test]
    #[ignore = "requires the private Weston/niri harness in scripts/smoke-niri-restart.sh"]
    fn private_niri_restart() {
        use std::time::Instant;

        let control = PathBuf::from(std::env::var_os("NIXPRESENCE_NIRI_SMOKE_CONTROL").unwrap());
        let runtime = crate::util::runtime_dir();
        let original = PathBuf::from(std::env::var_os("NIRI_SOCKET").expect("private niri socket"));
        assert_eq!(runtime.parent(), control.parent());
        assert_eq!(original.parent(), Some(runtime.as_path()));
        assert!(control.join("private-niri-test").is_file());
        assert!(std::env::var_os("WAYLAND_DISPLAY").is_none());

        let provider = FocusedAppProvider::new();
        let mut state = State::default();
        let mut wait_for = |title: Option<&str>| {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                provider.refresh(&mut state);
                assert_ne!(
                    state.focused_title.as_deref(),
                    Some("NixPresence other display fixture"),
                    "leaked focus from the competing compositor",
                );
                if state.focused_title.as_deref() == title
                    && state.focused_app.is_some() == title.is_some()
                {
                    break;
                }
                assert!(Instant::now() < deadline, "timed out waiting for {title:?}");
                std::thread::sleep(Duration::from_millis(50));
            }
        };

        wait_for(Some("NixPresence focus before restart"));
        std::fs::write(control.join("initial"), []).unwrap();
        println!("initial private focus reached the provider");

        wait_for(None);
        std::fs::write(control.join("cleared"), []).unwrap();
        println!("focus cleared while a different private compositor stayed live");

        wait_for(Some("NixPresence focus after restart"));
        assert_eq!(std::env::var_os("NIRI_SOCKET").unwrap(), original);
        println!("same provider recovered focus with its original socket environment");
    }

    #[test]
    #[ignore = "requires scripts/smoke-niri-lock.sh with verified private namespaces"]
    fn private_niri_lock() {
        use std::time::Instant;

        let control = Path::new("/fixture/control");
        assert!(control.join("private-lock-test").is_file());
        let runtime = crate::util::runtime_dir();
        assert_eq!(runtime, Path::new("/fixture/run"));
        let socket = PathBuf::from(std::env::var_os("NIRI_SOCKET").expect("private socket"));
        assert_eq!(socket.parent(), Some(runtime.as_path()));

        let await_stage = |stage: &str| {
            let deadline = Instant::now() + Duration::from_secs(12);
            while !control.join(stage).is_file() {
                assert!(Instant::now() < deadline, "timed out waiting for {stage}");
                std::thread::sleep(Duration::from_millis(30));
            }
        };
        let provider = FocusedAppProvider::new();
        let mut state = State::default();
        provider.refresh(&mut state);
        let app = state.focused_app.clone().expect("fixture app ID");
        assert_eq!(
            state.focused_title.as_deref(),
            Some("Synthetic focus fixture")
        );
        let mut cfg = crate::config::Config::default();
        cfg.discord.assets.prefer_https = false;
        cfg.discord
            .assets
            .map
            .insert(app.clone(), "synthetic".into());
        cfg.privacy.redact_custom_patterns = vec!["Synthetic focus fixture".into()];
        let [_, small, _, tooltip] = crate::outputs::discord::fixture_presence_assets(&cfg, &state);
        assert_eq!(small, "synthetic");
        assert_eq!(tooltip, "[redacted]");
        println!("PASS real niri title flowed through the Discord tooltip renderer and was redacted without IPC");
        cfg.privacy.hide_discord_assets = true;
        assert_eq!(
            crate::outputs::discord::fixture_presence_assets(&cfg, &state),
            ["", "", "", ""]
        );
        println!("PASS opt-in suppression omitted real niri-derived asset key and tooltip without Discord IPC");
        std::fs::write(control.join("seen"), []).unwrap();

        await_stage("secure");
        provider.refresh(&mut state);
        assert!(state.focused_app.is_none());
        assert!(state.focused_title.is_none());
        std::fs::write(control.join("cleared"), []).unwrap();

        await_stage("unlocked");
        provider.refresh(&mut state);
        assert_eq!(state.focused_app.as_deref(), Some(app.as_str()));
        assert_eq!(
            state.focused_title.as_deref(),
            Some("Synthetic focus fixture")
        );
        println!("PASS same real FocusedAppProvider clears app/title at secure lock and restores both after unlock");
    }

    #[test]
    fn refresh_does_not_panic() {
        let p = FocusedAppProvider::new();
        let mut state = State::default();
        p.refresh(&mut state);
    }
}
