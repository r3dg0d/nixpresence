//! Configuration and synthetic state in; no provider setup, runtime reads or IPC.
use super::PreviewScenario;
use crate::compositor::{effective_pages, Compositor};
use crate::config::{Config, RotationMode, OSC_MAX_GRAPHEMES};
use crate::providers::State;
use crate::util::grapheme_len;
use anyhow::{bail, Result};
use serde::Serialize;

#[derive(Debug, Serialize)]
struct PrivacySummary {
    hide_hostname: bool,
    hide_username: bool,
    hide_ip: bool,
    hide_ssid_configured: bool,
    hide_discord_assets_configured: bool,
    custom_pattern_count: usize,
}

#[derive(Debug, Serialize)]
struct PreviewReport<'a> {
    source: &'static str,
    preview_scope: &'static str,
    scenario: &'static str,
    simulated_vrchat_detected: bool,
    profile: String,
    profile_source: &'static str,
    fallback_all_pages: bool,
    eligible_pages: Vec<&'a str>,
    rotation: &'a RotationMode,
    chatbox_graphemes: usize,
    chatbox_limit: usize,
    chatbox: String,
    privacy_settings: PrivacySummary,
}

fn report(
    cfg: &Config,
    scenario: PreviewScenario,
    profile: Option<String>,
    message: Option<String>,
) -> Result<PreviewReport<'_>> {
    let vrchat_scenario = matches!(scenario, PreviewScenario::Vrchat);
    let in_vrchat = vrchat_scenario && cfg.modules.vrchat;
    let mut state = State {
        active_profile: cfg.general.active_profile.clone(),
        vrchat_running: in_vrchat,
        os_pretty: cfg.modules.system.then(|| "Fixture Linux".into()),
        os_id: cfg.modules.system.then(|| "fixture-linux".into()),
        hostname: cfg.modules.system.then(|| "fixture-host".into()),
        uptime: cfg.modules.system.then(|| "1h".into()),
        ram: cfg.modules.system.then(|| "8G".into()),
        cpu_short: cfg.modules.system.then(|| "Fixture CPU".into()),
        kernel: cfg.modules.kernel.then(|| "0.0-fixture".into()),
        nixos_version: cfg.modules.nixos.then(|| "fixture".into()),
        gpu_name: cfg.modules.hardware.then(|| "Fixture GPU".into()),
        gpu_temp_c: cfg.modules.hardware.then_some(42.0),
        gpu_util_pct: cfg.modules.hardware.then_some(12),
        artist: (cfg.modules.mpris && cfg.music.mpris).then(|| "Fixture artist".into()),
        title: (cfg.modules.mpris && cfg.music.mpris).then(|| "Fixture track".into()),
        player: (cfg.modules.mpris && cfg.music.mpris).then(|| "Fixture player".into()),
        local_time: (cfg.modules.time && cfg.time.enabled).then(|| "12:00".into()),
        location: (cfg.modules.location && cfg.location.enabled).then(|| "Fixture location".into()),
        weather: (cfg.modules.weather && cfg.weather.enabled).then(|| "Fixture weather".into()),
        custom_override: message,
        ..State::default()
    };

    let profile_source = if let Some(profile) = profile {
        if !cfg.profiles.contains_key(&profile) {
            bail!("unknown configured profile");
        }
        state.active_profile = profile;
        "explicit"
    } else {
        let automatic = cfg.auto_profile.enabled
            && (in_vrchat
                || state.active_profile.is_empty()
                || state.active_profile == cfg.auto_profile.on_vrchat);
        state.resolve_active_profile(cfg);
        if automatic {
            "automatic"
        } else {
            "configured"
        }
    };
    let (pages, rotation) = effective_pages(cfg, &state.active_profile);
    let chatbox = Compositor::new().compose_initial(cfg, &state, Some("fixture-user"));
    Ok(PreviewReport {
        source: "synthetic",
        preview_scope: "chatbox_only",
        scenario: if vrchat_scenario { "vrchat" } else { "idle" },
        simulated_vrchat_detected: in_vrchat,
        fallback_all_pages: !cfg.profiles.contains_key(&state.active_profile),
        profile: state.active_profile,
        profile_source,
        eligible_pages: pages.into_iter().map(|page| page.name.as_str()).collect(),
        rotation: &rotation.mode,
        chatbox_graphemes: grapheme_len(&chatbox),
        chatbox_limit: OSC_MAX_GRAPHEMES,
        chatbox,
        privacy_settings: PrivacySummary {
            hide_hostname: cfg.privacy.hide_hostname,
            hide_username: cfg.privacy.hide_username,
            hide_ip: cfg.privacy.hide_ip,
            hide_ssid_configured: cfg.privacy.hide_ssid,
            hide_discord_assets_configured: cfg.privacy.hide_discord_assets,
            custom_pattern_count: cfg.privacy.redact_custom_patterns.len(),
        },
    })
}

pub fn print(
    cfg: &Config,
    scenario: PreviewScenario,
    profile: Option<String>,
    message: Option<String>,
    json: bool,
) -> Result<()> {
    let report = report(cfg, scenario, profile, message)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Synthetic preview (no providers or outputs): {} (chatbox only)",
            report.scenario
        );
        println!(
            "Profile: {:?} ({}) · {:?}",
            report.profile, report.profile_source, report.rotation
        );
        if report.fallback_all_pages {
            println!("Profile not configured; using all enabled pages.");
        }
        println!("Eligible pages: {:?}", report.eligible_pages);
        println!(
            "Discord asset hiding configured: {}. Discord activity and artwork are not previewed.",
            if report.privacy_settings.hide_discord_assets_configured {
                "on"
            } else {
                "off"
            },
        );
        println!(
            "Chatbox ({}/{} graphemes): {:?}",
            report.chatbox_graphemes, report.chatbox_limit, report.chatbox
        );
    }
    Ok(())
}
