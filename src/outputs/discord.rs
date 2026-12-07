//! Discord Rich Presence via discord-rich-presence.
//! Never uses Kopuz's application id. Music mode defaults to coexist.
//!
//! Art assets (`large_image` / `small_image`) accept Discord Application asset
//! keys **or** HTTPS URLs. Prefer HTTPS when `prefer_https` is set and a value
//! looks like `https://`. Localhost / `file://` art is skipped by default
//! (Discord's CDN generally cannot fetch loopback).
//! Upload keys in Developer Portal → Rich Presence → Art Assets for the
//! application id in `[discord].application_id`.
use crate::compositor::apply_privacy;
use crate::config::load::effective_discord_app_id;
use crate::config::{Config, DiscordMusicMode};
use crate::providers::State;
use crate::util::find_discord_ipc_sockets;
use anyhow::{bail, Context, Result};
use discord_rich_presence::{activity, DiscordIpc, DiscordIpcClient};
use tracing::{debug, info, warn};

const FORBIDDEN_KOPUZ_APP_ID: &str = "1470087339639443658";

#[derive(Default)]
pub struct DiscordOutput {
    client: Option<DiscordIpcClient>,
    connected: bool,
    last_details: String,
    last_state: String,
    last_large: String,
    last_large_text: String,
    last_small: String,
    last_small_text: String,
}

impl DiscordOutput {
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(dead_code)]
    pub fn ipc_sockets_present() -> bool {
        !find_discord_ipc_sockets().is_empty()
    }

    fn resolve_app_id(cfg: &Config) -> Result<String> {
        let id = effective_discord_app_id(cfg).context("discord application_id not set")?;
        if id == FORBIDDEN_KOPUZ_APP_ID {
            bail!("refusing Kopuz Discord application id {FORBIDDEN_KOPUZ_APP_ID}");
        }
        Ok(id)
    }

    pub fn connect(&mut self, cfg: &Config) -> Result<()> {
        if !cfg.discord.enabled {
            return Ok(());
        }
        let id = Self::resolve_app_id(cfg)?;
        if find_discord_ipc_sockets().is_empty() {
            bail!("no discord-ipc-* under XDG_RUNTIME_DIR (is Equibop/Discord running?)");
        }
        let mut client = DiscordIpcClient::new(&id).map_err(|e| anyhow::anyhow!("{e}"))?;
        client
            .connect()
            .map_err(|e| anyhow::anyhow!("Discord IPC connect: {e}"))?;
        self.client = Some(client);
        self.connected = true;
        info!("Discord Rich Presence connected (app id set)");
        Ok(())
    }

    fn preferred_player_active(&self, cfg: &Config, state: &State) -> bool {
        let Some(player) = &state.player else {
            return false;
        };
        cfg.discord.music.prefer_players.iter().any(|p| {
            p.eq_ignore_ascii_case(player) || player.to_lowercase().contains(&p.to_lowercase())
        })
    }

    pub fn publish(&mut self, cfg: &Config, state: &State, composed: &str) -> Result<()> {
        if !cfg.discord.enabled {
            return Ok(());
        }
        if !self.connected {
            if let Err(e) = self.connect(cfg) {
                debug!("Discord connect deferred: {e}");
                return Ok(());
            }
        }

        let music_active = state.artist.is_some() || state.title.is_some();
        let prefer = self.preferred_player_active(cfg, state);
        // Coexist + preferred player: leave music RP to Kopuz (etc.), but still
        // publish non-music presence including focused-app small_image.
        let defer_music_rp =
            matches!(cfg.discord.music.mode, DiscordMusicMode::Coexist) && prefer && music_active;

        // Defer: clear our activity so a preferred player's own RPC can show.
        if matches!(cfg.discord.music.mode, DiscordMusicMode::Defer) && prefer {
            if self.has_published_presence() {
                debug!("discord.music=defer; clearing nixpresence activity for preferred player");
                let cleared = clear_presence_if_deferring(
                    self.client.as_mut(),
                    &cfg.discord.music.mode,
                    true,
                );
                debug_assert!(cleared);
                self.reset_presence_cache();
            }
            return Ok(());
        }

        match cfg.discord.music.mode {
            DiscordMusicMode::Coexist if prefer && music_active => {
                debug!("discord.music=coexist; preferred player owns music RPC");
            }
            _ => {}
        }

        let [large, small, small_text] =
            resolve_presence_assets(cfg, state, prefer, defer_music_rp);
        let username = std::env::var("USER").ok();
        let [details, state_s, large_text, small_text] = render_presence_text(
            cfg,
            state,
            composed,
            &small_text,
            defer_music_rp,
            username.as_deref(),
        );

        if details == self.last_details
            && state_s == self.last_state
            && large == self.last_large
            && large_text == self.last_large_text
            && small == self.last_small
            && small_text == self.last_small_text
        {
            return Ok(());
        }

        let Some(client) = self.client.as_mut() else {
            return Ok(());
        };

        let act = build_activity([&details, &state_s, &large, &large_text, &small, &small_text]);

        match client.set_activity(act) {
            Ok(()) => {
                debug!(
                    details = %details,
                    state = %state_s,
                    large_image = %large,
                    small_image = %small,
                    "Discord presence published"
                );
                self.last_details = details;
                self.last_state = state_s;
                self.last_large = large;
                self.last_large_text = large_text;
                self.last_small = small;
                self.last_small_text = small_text;
            }
            Err(e) => {
                warn!("Discord set_activity: {e}");
                self.connected = false;
            }
        }
        Ok(())
    }

    pub fn clear(&mut self) {
        if let Some(c) = self.client.as_mut() {
            c.clear_presence();
        }
        self.reset_presence_cache();
    }

    fn reset_presence_cache(&mut self) {
        self.last_details.clear();
        self.last_state.clear();
        self.last_large.clear();
        self.last_large_text.clear();
        self.last_small.clear();
        self.last_small_text.clear();
    }

    fn has_published_presence(&self) -> bool {
        !self.last_details.is_empty()
            || !self.last_state.is_empty()
            || !self.last_large.is_empty()
            || !self.last_large_text.is_empty()
            || !self.last_small.is_empty()
            || !self.last_small_text.is_empty()
    }
}

/// Testable clear surface for Discord activity (real IPC client or a fake).
pub(crate) trait PresenceClear {
    fn clear_presence(&mut self);
}

impl PresenceClear for DiscordIpcClient {
    fn clear_presence(&mut self) {
        let _ = DiscordIpc::clear_activity(self);
    }
}

/// When music mode is `Defer` and a preferred player is active, clear our
/// presence so the real player's RPC can show. Returns `true` if the caller
/// must skip publishing.
pub(crate) fn clear_presence_if_deferring<P: PresenceClear>(
    publisher: Option<&mut P>,
    mode: &DiscordMusicMode,
    preferred_player_active: bool,
) -> bool {
    if !matches!(mode, DiscordMusicMode::Defer) || !preferred_player_active {
        return false;
    }
    if let Some(p) = publisher {
        p.clear_presence();
    }
    true
}

fn build_activity<'a>(
    [details, state_s, large, large_text, small, small_text]: [&'a str; 6],
) -> activity::Activity<'a> {
    let mut act = activity::Activity::new();
    if !details.is_empty() {
        act = act.details(details);
    }
    if !state_s.is_empty() {
        act = act.state(state_s);
    }

    if !large.is_empty() || !small.is_empty() {
        let mut assets = activity::Assets::new();
        if !large.is_empty() {
            assets = assets.large_image(large);
        }
        if !large_text.is_empty() {
            assets = assets.large_text(large_text);
        }
        if !small.is_empty() {
            assets = assets.small_image(small);
        }
        if !small_text.is_empty() {
            assets = assets.small_text(small_text);
        }
        act = act.assets(assets);
    }
    act
}

// Keep asset resolution behind the privacy gate. In particular an opt-out
// must not inspect desktop icon files or normalize provider URLs first.
fn resolve_presence_assets(
    cfg: &Config,
    state: &State,
    prefer: bool,
    defer_music_rp: bool,
) -> [String; 3] {
    if cfg.privacy.hide_discord_assets {
        return Default::default();
    }
    let (small, small_text) = resolve_small_asset(cfg, state, prefer, defer_music_rp);
    [resolve_large_asset(cfg), small, small_text]
}

/// Large image: configured HTTPS URL (preferred) or portal asset key.
fn resolve_large_asset(cfg: &Config) -> String {
    let raw = cfg.discord.assets.large_image.trim();
    if raw.is_empty() {
        return String::new();
    }
    if let Some(url) = normalize_image_ref(raw, cfg.discord.assets.prefer_https, false) {
        return url;
    }
    raw.to_string()
}

/// Resolve small-image asset (HTTPS URL or portal key) + tooltip.
///
/// Priority:
/// 1. `[discord.assets].small_image` override (if non-empty)
/// 2. MPRIS `art_url` when https (or safe http→https) and music RP is ours
///    (skipped in coexist-defer-to-Kopuz path — focused app still shown)
/// 3. Focused window class → `map` / built-in aliases (HTTPS preferred)
/// 4. VRChat running → `map.vrchat`
/// 5. Preferred music player → `map.<player>` / `map.kopuz`
/// 6. `map.default` — or omit when unset / empty
fn resolve_small_asset(
    cfg: &Config,
    state: &State,
    prefer: bool,
    defer_music_rp: bool,
) -> (String, String) {
    let assets = &cfg.discord.assets;
    let prefer_https = assets.prefer_https;
    let serve_local = assets.serve_local_art;

    if let Some(over) = &assets.small_image {
        let key = over.trim();
        if !key.is_empty() {
            let resolved = normalize_image_ref(key, prefer_https, serve_local)
                .unwrap_or_else(|| key.to_string());
            let text = assets
                .small_text
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("")
                .to_string();
            return (resolved, text);
        }
    }

    // Album art when we own music presence (not coexist→Kopuz).
    if !defer_music_rp {
        if let Some(art) = state.art_url.as_deref() {
            if let Some(url) = normalize_image_ref(art, prefer_https, serve_local) {
                let text = assets
                    .small_text
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| {
                        state
                            .title
                            .clone()
                            .or_else(|| state.player.clone())
                            .unwrap_or_else(|| "Now playing".into())
                    });
                return (url, text);
            }
        }
    }

    // Focused app (always eligible, including coexist).
    if let Some(class) = state.focused_app.as_deref() {
        if let Some(key) = resolve_app_asset(&assets.map, class, prefer_https) {
            let text = assets
                .small_text
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    state
                        .focused_title
                        .clone()
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| class.to_string())
                });
            return (key, text);
        }
    }

    if state.vrchat_running {
        if let Some(key) = map_get_resolved(&assets.map, "vrchat", prefer_https) {
            let text = assets
                .small_text
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "VRChat".into());
            return (key, text);
        }
    }

    if prefer {
        if let Some(player) = &state.player {
            if let Some(key) = map_get_for_player(&assets.map, player, prefer_https) {
                let text = assets
                    .small_text
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| player.clone());
                return (key, text);
            }
        }
    }

    if let Some(key) = map_get_resolved(&assets.map, "default", prefer_https) {
        if !key.is_empty() {
            let text = assets
                .small_text
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "nixpresence".into());
            return (key, text);
        }
    }

    (String::new(), String::new())
}

/// Normalize an image reference for Discord Assets.
///
/// - `https://…` → keep
/// - `http://…` → upgrade to `https://` when `prefer_https` (same host/path)
/// - `file://…` / other local → only if `serve_local` (still usually useless for Discord)
/// - portal key / bare string → `None` here (caller uses as key), except we return None
///   so callers can distinguish URL vs key via `is_https_url` / separate paths.
///
/// Returns `Some` only for network URLs Discord can fetch (or local when opted in).
fn normalize_image_ref(raw: &str, prefer_https: bool, serve_local: bool) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if s.starts_with("https://") {
        return Some(s.to_string());
    }
    if let Some(rest) = s.strip_prefix("http://") {
        if prefer_https {
            // Safe upgrade: same URL with https scheme (common for album CDNs).
            return Some(format!("https://{rest}"));
        }
        return Some(s.to_string());
    }
    if s.starts_with("file://") || s.starts_with('/') {
        if serve_local {
            // Documented limitation: Discord CDN rarely can fetch 127.0.0.1.
            // We do not start a loopback server unless/until verified; skip.
            debug!(
                path = s,
                "serve_local_art enabled but loopback hosting is not active; skipping local art"
            );
        }
        return None;
    }
    None
}

fn is_https_url(s: &str) -> bool {
    s.trim().starts_with("https://")
}

fn map_get(map: &std::collections::HashMap<String, String>, logical: &str) -> Option<String> {
    if let Some(v) = map.get(logical) {
        let t = v.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    map.iter()
        .find(|(k, v)| k.eq_ignore_ascii_case(logical) && !v.trim().is_empty())
        .map(|(_, v)| v.trim().to_string())
}

fn map_get_resolved(
    map: &std::collections::HashMap<String, String>,
    logical: &str,
    prefer_https: bool,
) -> Option<String> {
    let raw = map_get(map, logical)?;
    if let Some(url) = normalize_image_ref(&raw, prefer_https, false) {
        return Some(url);
    }
    // Bare portal key: keep only when prefer_https is false (user uploaded assets).
    if prefer_https {
        debug!(key = %raw, logical, "omitting non-HTTPS discord asset (prefer_https)");
        return None;
    }
    Some(raw)
}

fn resolve_app_asset(
    map: &std::collections::HashMap<String, String>,
    class: &str,
    prefer_https: bool,
) -> Option<String> {
    let normalized = normalize_class_key(class);
    let lower = class.to_lowercase();
    let variants = class_lookup_variants(class);
    // Direct class / normalized / variant lookup
    for candidate in std::iter::once(class)
        .chain(std::iter::once(normalized.as_str()))
        .chain(std::iter::once(lower.as_str()))
        .chain(variants.iter().map(String::as_str))
    {
        if let Some(v) = map_get_resolved(map, candidate, prefer_https) {
            return accept_image_ref(&v, prefer_https);
        }
    }
    // Aliases: VRChat, browsers, steam, …
    for alias in class_aliases(class) {
        if let Some(v) = map_get_resolved(map, alias, prefer_https) {
            return accept_image_ref(&v, prefer_https);
        }
    }
    // Freedesktop .desktop Icon= → map / omit (never emit dead local paths)
    if let Some(icon) = desktop_icon_name(class) {
        if let Some(v) = map_get_resolved(map, &icon, prefer_https) {
            return accept_image_ref(&v, prefer_https);
        }
        for alias in class_aliases(&icon) {
            if let Some(v) = map_get_resolved(map, alias, prefer_https) {
                return accept_image_ref(&v, prefer_https);
            }
        }
    }
    None
}

/// When `prefer_https`, skip bare portal keys that Discord will not render
/// unless the user uploaded them — omit rather than show a blank badge.
/// Explicit `https://` values always pass. Portal keys pass only when
/// `prefer_https` is false.
fn accept_image_ref(raw: &str, prefer_https: bool) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if is_https_url(t) || t.starts_with("http://") {
        return Some(t.to_string());
    }
    if prefer_https {
        debug!(
            key = t,
            "skipping non-HTTPS discord asset key (prefer_https)"
        );
        return None;
    }
    Some(t.to_string())
}

fn class_aliases(class: &str) -> Vec<&'static str> {
    let c = class.to_lowercase();
    let mut out = Vec::new();
    if c.contains("vrchat") {
        out.push("vrchat");
    }
    if c.contains("firefox") {
        out.push("firefox");
    }
    if c.contains("brave") {
        out.push("brave-browser");
        out.push("brave");
    } else if c == "helium" || c.contains("helium") {
        out.push("helium");
        out.push("chrome");
    } else if c.contains("chrom") || c == "google-chrome" || c.contains("chrome-") {
        out.push("chrome");
        out.push("chromium");
    }
    if c.contains("steam") {
        out.push("steam");
    }
    if c.contains("spotif") {
        out.push("spotify");
    }
    if c.contains("cursor") {
        out.push("cursor");
    } else if c == "code"
        || c.contains("code-url")
        || c.contains("codium")
        || c.contains("code-oss")
    {
        out.push("code");
    }
    if c.contains("equibop") {
        out.push("equibop");
        out.push("discord");
    } else if c.contains("vesktop") {
        out.push("vesktop");
        out.push("discord");
    } else if c.contains("discord") {
        out.push("discord");
    }
    if c.contains("ghostty") {
        out.push("ghostty");
    }
    if c.contains("kitty") {
        out.push("kitty");
    }
    if c.contains("alacritty") {
        out.push("alacritty");
    }
    if c.contains("wezterm") {
        out.push("wezterm");
    }
    if c.contains("thunar") {
        out.push("thunar");
    }
    if c.contains("nautilus") {
        out.push("org.gnome.Nautilus");
    }
    if c.contains("dolphin") {
        out.push("dolphin");
    }
    if c == "mpv" || c.ends_with(".mpv") || c.contains("mpv") {
        out.push("mpv");
    }
    if c.contains("obs") {
        out.push("obs");
    }
    if c.contains("thunderbird") {
        out.push("thunderbird");
    }
    if c.contains("texteditor") || c.contains("text-editor") {
        out.push("org.gnome.TextEditor");
    }
    if c.contains("nvim") || c.contains("neovim") {
        out.push("neovim");
    }
    if c.contains("kopuz") {
        out.push("kopuz");
    }
    out
}

/// Extra lookup keys: strip `.desktop`, reverse-DNS last component, chrome PWA quirks.
fn class_lookup_variants(class: &str) -> Vec<String> {
    let mut out = Vec::new();
    let trimmed = class.trim();
    let lower = trimmed.to_lowercase();
    let no_desktop = lower
        .strip_suffix(".desktop")
        .unwrap_or(lower.as_str())
        .to_string();
    if no_desktop != lower {
        out.push(no_desktop.clone());
    }
    // org.gnome.TextEditor → TextEditor / texteditor
    if let Some(last) = no_desktop.rsplit('.').next() {
        if last.len() != no_desktop.len() {
            out.push(last.to_string());
        }
    }
    // chrome-chatgpt.com__-Default → chrome
    if no_desktop.starts_with("chrome-") || no_desktop.starts_with("chromium-") {
        out.push("chrome".into());
    }
    out
}

fn normalize_class_key(class: &str) -> String {
    let mut s = class.trim().to_lowercase();
    if let Some(stripped) = s.strip_suffix(".desktop") {
        s = stripped.to_string();
    }
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>()
        .trim_matches('_')
        .to_string()
}

/// Best-effort: read `Icon=` from a matching freedesktop `.desktop` file.
fn desktop_icon_name(class: &str) -> Option<String> {
    let class_l = class.trim().to_lowercase();
    let class_nd = class_l.strip_suffix(".desktop").unwrap_or(&class_l);
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        dirs.push(std::path::PathBuf::from(xdg).join("applications"));
    }
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(std::path::PathBuf::from(home).join(".local/share/applications"));
    }
    if let Ok(xdg_dirs) = std::env::var("XDG_DATA_DIRS") {
        for d in xdg_dirs.split(':').filter(|s| !s.is_empty()) {
            dirs.push(std::path::PathBuf::from(d).join("applications"));
        }
    }
    dirs.push("/usr/share/applications".into());
    dirs.push("/run/current-system/sw/share/applications".into());

    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        // Exact class.desktop
        let exact = dir.join(format!("{class}.desktop"));
        if let Some(icon) = read_desktop_icon(&exact) {
            return Some(icon);
        }
        let exact_l = dir.join(format!("{class_nd}.desktop"));
        if exact_l != exact {
            if let Some(icon) = read_desktop_icon(&exact_l) {
                return Some(icon);
            }
        }
        // Scan for StartupWMClass / Name match (capped)
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut checked = 0usize;
        for ent in rd.flatten() {
            checked += 1;
            if checked > 400 {
                break;
            }
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            if stem == class_nd || stem.ends_with(&format!(".{class_nd}")) {
                if let Some(icon) = read_desktop_icon(&p) {
                    return Some(icon);
                }
            }
        }
    }
    None
}

fn read_desktop_icon(path: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Icon=") {
            let icon = rest.trim();
            if icon.is_empty() {
                continue;
            }
            // Absolute / relative file paths are not usable without loopback serve.
            if icon.starts_with('/') || icon.starts_with('.') {
                return None;
            }
            return Some(icon.to_string());
        }
    }
    None
}

fn map_get_for_player(
    map: &std::collections::HashMap<String, String>,
    player: &str,
    prefer_https: bool,
) -> Option<String> {
    let normalized = normalize_player_key(player);
    if let Some(k) = map_get_resolved(map, &normalized, prefer_https) {
        return Some(k);
    }
    for alias in ["kopuz", "equibop", "spotify", "vlc"] {
        if player.to_lowercase().contains(alias) {
            if let Some(k) = map_get_resolved(map, alias, prefer_https) {
                return Some(k);
            }
        }
    }
    map_get_resolved(map, player, prefer_https)
}

fn normalize_player_key(player: &str) -> String {
    player
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>()
        .trim_matches('_')
        .to_string()
}

fn truncate_tooltip(s: &str) -> String {
    if s.chars().count() > 128 {
        s.chars().take(125).collect::<String>() + "…"
    } else {
        s.to_string()
    }
}

fn render_simple(tmpl: &str, state: &State, composed: &str, cfg: &Config) -> String {
    let mut s = tmpl.to_string();
    s = s.replace("{custom}", &state.custom_text(cfg));
    s = s.replace("{os}", state.os_pretty.as_deref().unwrap_or(""));
    s = s.replace("{gpu_name}", state.gpu_name.as_deref().unwrap_or(""));
    s = s.replace("{gpu}", state.gpu_name.as_deref().unwrap_or(""));
    s = s.replace("{music}", &state.music_display(cfg));
    s = s.replace("{composed}", composed);
    s = s.replace("{profile}", &state.active_profile);
    s
}

fn render_presence_text(
    cfg: &Config,
    state: &State,
    composed: &str,
    small_text: &str,
    defer_music_rp: bool,
    username: Option<&str>,
) -> [String; 4] {
    let mut details = render_simple(&cfg.discord.details_template, state, composed, cfg);
    let mut state_text = render_simple(&cfg.discord.state_template, state, composed, cfg);
    if defer_music_rp {
        if looks_like_music(&details, state) {
            details =
                composed_without_music(composed, state).unwrap_or_else(|| state.custom_text(cfg));
        }
        if looks_like_music(&state_text, state) {
            state_text.clear();
        }
    }
    // Apply the same lexical rules to complete outbound display text, including
    // fallback fields. Only then size them; truncation can hide the match.
    let (large_tooltip, small_tooltip) = if cfg.privacy.hide_discord_assets {
        ("", "")
    } else {
        (cfg.discord.assets.large_text.trim(), small_text)
    };
    [
        details.as_str(),
        state_text.as_str(),
        large_tooltip,
        small_tooltip,
    ]
    .map(|text| truncate_tooltip(&apply_privacy(text, cfg, state, username)))
}

#[cfg(test)]
pub(crate) fn fixture_presence_assets(cfg: &Config, state: &State) -> [String; 4] {
    let [large, small, raw_tooltip] = resolve_presence_assets(cfg, state, false, false);
    let [_, _, large_tooltip, small_tooltip] =
        render_presence_text(cfg, state, "", &raw_tooltip, false, None);
    [large, small, large_tooltip, small_tooltip]
}

fn looks_like_music(text: &str, state: &State) -> bool {
    if text.is_empty() {
        return false;
    }
    if let Some(t) = &state.title {
        if !t.is_empty() && text.contains(t) {
            return true;
        }
    }
    if let Some(a) = &state.artist {
        if !a.is_empty() && text.contains(a) {
            return true;
        }
    }
    text.contains('🎵')
}

fn composed_without_music(composed: &str, state: &State) -> Option<String> {
    let mut s = composed.to_string();
    if let Some(t) = &state.title {
        s = s.replace(t, "");
    }
    if let Some(a) = &state.artist {
        s = s.replace(a, "");
    }
    s = s.replace('🎵', "");
    let s = s
        .trim()
        .trim_matches(|c| c == '┆' || c == '|' || c == '-')
        .trim()
        .to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DiscordAssetsConfig, DiscordConfig, DiscordMusicConfig, DiscordMusicMode};
    use std::collections::HashMap;

    fn cfg_with_assets() -> Config {
        Config {
            discord: DiscordConfig {
                enabled: true,
                application_id: "1554458551001550851".into(),
                assets: DiscordAssetsConfig::default(),
                music: DiscordMusicConfig::default(),
                ..DiscordConfig::default()
            },
            ..Config::default()
        }
    }

    #[test]
    fn privacy_opt_in_omits_asset_overrides_urls_and_tooltips_but_preserves_body() {
        let mut cfg = cfg_with_assets();
        assert!(!cfg.privacy.hide_discord_assets);
        cfg.discord.details_template = "visible fixture details".into();
        cfg.discord.state_template = "visible fixture state".into();
        cfg.discord.assets.large_image = "https://example.invalid/private-large".into();
        cfg.discord.assets.large_text = "private large label".into();
        cfg.discord.assets.small_text = Some("private small label".into());
        let state = State {
            art_url: Some("https://example.invalid/private-cover".into()),
            ..State::default()
        };

        for override_url in [None, Some("https://example.invalid/explicit-small".into())] {
            cfg.discord.assets.small_image = override_url;
            cfg.privacy.hide_discord_assets = false;
            let [large, small, raw_small_tooltip] =
                resolve_presence_assets(&cfg, &state, false, false);
            assert!(large.ends_with("/private-large"));
            assert!(
                small.ends_with(if cfg.discord.assets.small_image.is_some() {
                    "/explicit-small"
                } else {
                    "/private-cover"
                })
            );
            assert_eq!(raw_small_tooltip, "private small label");

            cfg.privacy.hide_discord_assets = true;
            assert_eq!(
                resolve_presence_assets(&cfg, &state, false, false),
                ["", "", ""]
            );
            let fields = render_presence_text(&cfg, &state, "", &raw_small_tooltip, false, None);
            assert_eq!(
                fields,
                ["visible fixture details", "visible fixture state", "", ""]
            );
            let [large, small, _] = resolve_presence_assets(&cfg, &state, false, false);
            let [details, status, large_tooltip, small_tooltip] = fields;
            let activity = build_activity([
                &details,
                &status,
                &large,
                &large_tooltip,
                &small,
                &small_tooltip,
            ]);
            assert_eq!(
                serde_json::to_value(activity).unwrap(),
                serde_json::json!({"details": "visible fixture details", "state": "visible fixture state"})
            );
        }
    }

    #[test]
    fn privacy_asset_opt_in_is_backward_compatible_toml() {
        let old: crate::config::PrivacyConfig = toml::from_str("hide_ip = true").unwrap();
        let new: crate::config::PrivacyConfig =
            toml::from_str("hide_discord_assets = true").unwrap();
        assert!(!old.hide_discord_assets);
        assert!(new.hide_discord_assets);
    }

    #[test]
    fn privacy_redacts_all_discord_display_fields_before_sizing() {
        let mut cfg = cfg_with_assets();
        cfg.discord.details_template = "{custom}".into();
        cfg.discord.state_template = "{music}".into();
        cfg.discord.assets.large_text = "fixture-host / fixture-user / PRIVATE-LITERAL".into();
        cfg.privacy.redact_custom_patterns = vec!["PRIVATE-LITERAL".into()];
        let state = State {
            hostname: Some("fixture-host".into()),
            custom_override: Some("x".repeat(120) + "PRIVATE-LITERAL"),
            title: Some("203.0.113.9 PRIVATE-LITERAL".into()),
            ..State::default()
        };
        let [details, status, large, small] = render_presence_text(
            &cfg,
            &state,
            "",
            "fixture-user PRIVATE-LITERAL",
            false,
            Some("fixture-user"),
        );
        assert!(!details.contains("PRIVA"));
        assert_eq!(details, "x".repeat(120) + "[reda…");
        assert!(status.contains("[ip] [redacted]"));
        assert_eq!(large, "[host] / [user] / [redacted]");
        assert_eq!(small, "[user] [redacted]");
    }

    #[test]
    fn privacy_redacts_discord_coexist_fallback() {
        let mut cfg = cfg_with_assets();
        cfg.discord.details_template = "{music}".into();
        cfg.discord.state_template = "{music}".into();
        cfg.privacy.redact_custom_patterns = vec!["PRIVATE-LITERAL".into()];
        let state = State {
            title: Some("fixture track".into()),
            custom_override: Some("PRIVATE-LITERAL".into()),
            ..State::default()
        };
        let [details, status, _, _] = render_presence_text(&cfg, &state, "", "", true, None);
        assert_eq!(details, "[redacted]");
        assert!(status.is_empty());
    }

    #[test]
    fn large_keeps_portal_key() {
        let cfg = cfg_with_assets();
        assert_eq!(resolve_large_asset(&cfg), "nixos");
    }

    #[test]
    fn large_prefers_https_url() {
        let mut cfg = cfg_with_assets();
        cfg.discord.assets.large_image = "https://cdn.simpleicons.org/nixos/5277C3".into();
        assert!(resolve_large_asset(&cfg).starts_with("https://"));
    }

    #[test]
    fn small_prefers_https_art_url_when_music_ours() {
        let cfg = cfg_with_assets();
        let state = State {
            art_url: Some("https://i.scdn.co/image/abc".into()),
            title: Some("Song".into()),
            player: Some("vlc".into()),
            ..State::default()
        };
        let (key, _) = resolve_small_asset(&cfg, &state, false, false);
        assert_eq!(key, "https://i.scdn.co/image/abc");
    }

    #[test]
    fn small_upgrades_http_art_url() {
        let cfg = cfg_with_assets();
        let state = State {
            art_url: Some("http://example.com/cover.png".into()),
            title: Some("Song".into()),
            ..State::default()
        };
        let (key, _) = resolve_small_asset(&cfg, &state, false, false);
        assert_eq!(key, "https://example.com/cover.png");
    }

    #[test]
    fn small_skips_file_art_by_default() {
        let cfg = cfg_with_assets();
        let state = State {
            art_url: Some("file:///tmp/cover.png".into()),
            title: Some("Song".into()),
            focused_app: Some("firefox".into()),
            ..State::default()
        };
        let (key, _) = resolve_small_asset(&cfg, &state, false, false);
        assert!(key.starts_with("https://"), "got {key}");
    }

    #[test]
    fn small_uses_focused_app_in_coexist_defer() {
        let cfg = cfg_with_assets();
        let state = State {
            art_url: Some("https://i.scdn.co/image/abc".into()),
            title: Some("Song".into()),
            player: Some("Kopuz".into()),
            focused_app: Some("firefox".into()),
            focused_title: Some("MDN".into()),
            ..State::default()
        };
        let (key, text) = resolve_small_asset(&cfg, &state, true, true);
        assert!(key.starts_with("https://"), "got {key}");
        assert!(key.contains("firefox") || key.contains("simpleicons"));
        assert_eq!(text, "MDN");
    }

    #[test]
    fn small_prefers_vrchat_when_running_no_focus_map() {
        let mut cfg = cfg_with_assets();
        // Empty focus path: no focused_app
        cfg.discord.assets.map.retain(|k, _| {
            !matches!(
                k.as_str(),
                "firefox"
                    | "chrome"
                    | "steam"
                    | "helium"
                    | "code"
                    | "spotify"
                    | "discord"
                    | "vesktop"
                    | "brave-browser"
                    | "chromium"
                    | "google-chrome"
                    | "firefox-esr"
                    | "code-url-handler"
            )
        });
        let state = State {
            vrchat_running: true,
            player: Some("Kopuz".into()),
            ..State::default()
        };
        let (key, text) = resolve_small_asset(&cfg, &state, true, false);
        assert!(key.starts_with("https://"), "got {key}");
        assert!(
            key.contains("vrchat") || key.contains("simpleicons"),
            "got {key}"
        );
        assert_eq!(text, "VRChat");
    }

    #[test]
    fn small_uses_kopuz_when_preferred_player() {
        let cfg = cfg_with_assets();
        let state = State {
            player: Some("Kopuz".into()),
            ..State::default()
        };
        let (key, text) = resolve_small_asset(&cfg, &state, true, false);
        assert!(key.starts_with("https://"), "got {key}");
        assert_eq!(text, "Kopuz");
    }

    #[test]
    fn small_falls_back_to_default_map() {
        let cfg = cfg_with_assets();
        let state = State::default();
        let (key, text) = resolve_small_asset(&cfg, &state, false, false);
        assert!(key.starts_with("https://"), "got {key}");
        assert!(key.contains("nixos"), "got {key}");
        assert_eq!(text, "nixpresence");
    }

    #[test]
    fn small_override_wins() {
        let mut cfg = cfg_with_assets();
        cfg.discord.assets.small_image = Some("equibop".into());
        cfg.discord.assets.small_text = Some("Equibop".into());
        let state = State {
            vrchat_running: true,
            focused_app: Some("firefox".into()),
            ..State::default()
        };
        let (key, text) = resolve_small_asset(&cfg, &state, false, false);
        assert_eq!(key, "equibop");
        assert_eq!(text, "Equibop");
    }

    #[test]
    fn small_override_https() {
        let mut cfg = cfg_with_assets();
        cfg.discord.assets.small_image = Some("https://cdn.simpleicons.org/nixos/5277C3".into());
        let state = State::default();
        let (key, _) = resolve_small_asset(&cfg, &state, false, false);
        assert!(key.starts_with("https://"));
    }

    #[test]
    fn small_omitted_when_default_unset() {
        let mut cfg = cfg_with_assets();
        cfg.discord.assets.map = HashMap::new();
        let state = State::default();
        let (key, text) = resolve_small_asset(&cfg, &state, false, false);
        assert!(key.is_empty());
        assert!(text.is_empty());
    }

    #[test]
    fn normalize_player_key_strips_junk() {
        assert_eq!(normalize_player_key("Kopuz"), "kopuz");
        assert_eq!(
            normalize_player_key(" org.mpris.MediaPlayer2.kopuz "),
            "org_mpris_mediaplayer2_kopuz"
        );
    }

    #[test]
    fn normalize_class_strips_desktop() {
        assert_eq!(normalize_class_key("Firefox.desktop"), "firefox");
        assert_eq!(
            normalize_class_key("org.gnome.TextEditor"),
            "org_gnome_texteditor"
        );
    }

    #[test]
    fn aliases_cover_helium_and_chrome_pwa() {
        assert!(class_aliases("helium").contains(&"chrome"));
        assert!(class_aliases("chrome-chatgpt.com__-Default").contains(&"chrome"));
        assert!(class_aliases("equibop").contains(&"discord"));
        assert!(class_aliases("com.mitchellh.ghostty").contains(&"ghostty"));
    }

    #[test]
    fn small_resolves_helium_to_https() {
        let cfg = cfg_with_assets();
        let state = State {
            focused_app: Some("helium".into()),
            focused_title: Some("New Tab".into()),
            ..State::default()
        };
        let (key, text) = resolve_small_asset(&cfg, &state, false, false);
        assert!(key.starts_with("https://"), "got {key}");
        assert_eq!(text, "New Tab");
    }

    #[test]
    fn normalize_http_upgrade() {
        assert_eq!(
            normalize_image_ref("http://a.com/x.png", true, false).as_deref(),
            Some("https://a.com/x.png")
        );
        assert!(normalize_image_ref("file:///tmp/x.png", true, false).is_none());
        assert!(normalize_image_ref("nixos", true, false).is_none());
    }

    #[derive(Default)]
    struct FakePublisher {
        clear_count: u32,
    }

    impl PresenceClear for FakePublisher {
        fn clear_presence(&mut self) {
            self.clear_count += 1;
        }
    }

    #[test]
    fn defer_clears_via_fake_publisher_when_preferred_player_active() {
        let mut fake = FakePublisher::default();
        let skip = clear_presence_if_deferring(Some(&mut fake), &DiscordMusicMode::Defer, true);
        assert!(skip, "Defer + preferred player must skip publish");
        assert_eq!(fake.clear_count, 1, "must clear nixpresence activity");
    }

    #[test]
    fn defer_does_not_clear_when_preferred_player_inactive() {
        let mut fake = FakePublisher::default();
        let skip = clear_presence_if_deferring(Some(&mut fake), &DiscordMusicMode::Defer, false);
        assert!(!skip);
        assert_eq!(fake.clear_count, 0);
    }

    #[test]
    fn coexist_does_not_clear_when_preferred_player_active() {
        let mut fake = FakePublisher::default();
        let skip = clear_presence_if_deferring(Some(&mut fake), &DiscordMusicMode::Coexist, true);
        assert!(!skip);
        assert_eq!(fake.clear_count, 0);
    }

    #[test]
    fn takeover_does_not_clear_when_preferred_player_active() {
        let mut fake = FakePublisher::default();
        let skip = clear_presence_if_deferring(Some(&mut fake), &DiscordMusicMode::Takeover, true);
        assert!(!skip);
        assert_eq!(fake.clear_count, 0);
    }

    #[test]
    fn defer_still_skips_publish_with_no_publisher() {
        let skip =
            clear_presence_if_deferring(None::<&mut FakePublisher>, &DiscordMusicMode::Defer, true);
        assert!(skip);
    }
}
