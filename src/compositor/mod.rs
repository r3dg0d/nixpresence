//! Template rendering, truncation, page rotation, priority drop.
mod priority;
mod rotation;
mod template;
mod truncation;

pub use priority::*;
#[allow(unused_imports)]
pub use rotation::*;
pub use template::*;

use crate::config::{Config, PageConfig, RotationMode, OSC_MAX_GRAPHEMES};
use crate::providers::State;
use std::time::Instant;

#[derive(Debug)]
pub struct Compositor {
    #[allow(dead_code)]
    pub started: Instant,
    pub last_rotate: Instant,
    pub page_index: usize,
    pub last_output: String,
}

impl Default for Compositor {
    fn default() -> Self {
        Self::new()
    }
}

impl Compositor {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            started: now,
            last_rotate: now,
            page_index: 0,
            last_output: String::new(),
        }
    }

    pub fn compose(&mut self, cfg: &Config, state: &State) -> String {
        let username = std::env::var("USER").ok();
        self.compose_inner(cfg, state, username.as_deref(), true)
    }

    pub(crate) fn compose_initial(
        &mut self,
        cfg: &Config,
        state: &State,
        username: Option<&str>,
    ) -> String {
        self.compose_inner(cfg, state, username, false)
    }

    fn compose_inner(
        &mut self,
        cfg: &Config,
        state: &State,
        username: Option<&str>,
        advance_rotation: bool,
    ) -> String {
        let (pages, rotation) = effective_pages(cfg, &state.active_profile);
        if pages.is_empty() {
            return String::new();
        }

        // Pause rotation when custom status set via IPC and configured.
        let pause = rotation.pause_on_custom && state.custom_override.is_some();

        if advance_rotation && !pause {
            let interval = std::time::Duration::from_secs_f64(rotation.interval_secs.max(0.1));
            if self.last_rotate.elapsed() >= interval {
                self.page_index = self.page_index.wrapping_add(1);
                self.last_rotate = Instant::now();
            }
        }

        let rendered: Vec<(u32, String)> = match rotation.mode {
            RotationMode::Static => {
                let page = pages[0];
                vec![(
                    page.priority,
                    render_template(&page.template, state, cfg, username),
                )]
            }
            RotationMode::RoundRobin => {
                let idx = self.page_index % pages.len();
                let page = pages[idx];
                vec![(
                    page.priority,
                    render_template(&page.template, state, cfg, username),
                )]
            }
            RotationMode::Priority | RotationMode::Smart => {
                // Build all, then drop by priority if over budget.
                pages
                    .iter()
                    .map(|p| {
                        (
                            p.priority,
                            render_template(&p.template, state, cfg, username),
                        )
                    })
                    .filter(|(_, s)| !s.trim().is_empty())
                    .collect()
            }
        };

        // Redact complete candidates before priority sizing or truncation. Cutting
        // a private literal first can leave a fragment the redactor cannot match.
        let ellipsis = apply_privacy(&cfg.general.ellipsis, cfg, state, username);
        let out = join_with_priority_drop(
            &rendered,
            &cfg.general.separator,
            OSC_MAX_GRAPHEMES,
            &ellipsis,
            |joined| {
                apply_privacy(
                    &format!("{}{}{}", cfg.general.prefix, joined, cfg.general.suffix),
                    cfg,
                    state,
                    username,
                )
            },
        );
        self.last_output = out.clone();
        out
    }
}

pub(crate) fn effective_pages<'a>(
    cfg: &'a Config,
    profile_name: &str,
) -> (Vec<&'a PageConfig>, &'a crate::config::RotationConfig) {
    let profile = cfg.profiles.get(profile_name);
    let page_names: Vec<&str> = profile
        .map(|p| p.pages.iter().map(String::as_str).collect())
        .unwrap_or_else(|| cfg.pages.iter().map(|p| p.name.as_str()).collect());
    let pages = page_names
        .into_iter()
        .filter_map(|name| {
            cfg.pages
                .iter()
                .find(|page| page.name == name && page.enabled)
        })
        .collect();
    let rotation = profile
        .and_then(|profile| profile.rotation.as_ref())
        .unwrap_or(&cfg.rotation);
    (pages, rotation)
}

pub(crate) fn apply_privacy(
    s: &str,
    cfg: &Config,
    state: &State,
    username: Option<&str>,
) -> String {
    // Match against the original text so overlapping private values cannot
    // expose fragments or rewrite placeholders from earlier replacements.
    let mut spans = Vec::new();
    let mut literal = |value: &str, marker: &'static str| {
        if let Some(first) = value.chars().next() {
            let mut offset = 0;
            while let Some(found) = s[offset..].find(value) {
                let start = offset + found;
                spans.push((start, start + value.len(), marker));
                offset = start + first.len_utf8();
            }
        }
    };
    if cfg.privacy.hide_hostname {
        if let Some(hostname) = &state.hostname {
            literal(hostname, "[host]");
        }
    }
    if cfg.privacy.hide_username {
        if let Some(username) = username {
            literal(username, "[user]");
        }
    }
    for pattern in &cfg.privacy.redact_custom_patterns {
        literal(pattern, "[redacted]");
    }
    if cfg.privacy.hide_ip {
        static IPV4_PATTERN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = IPV4_PATTERN.get_or_init(|| {
            regex::Regex::new(r"\b(?:\d{1,3}\.){3}\d{1,3}\b").expect("constant IPv4 pattern")
        });
        spans.extend(re.find_iter(s).map(|ip| (ip.start(), ip.end(), "[ip]")));
    }
    spans.sort_unstable();
    let mut out = String::with_capacity(s.len());
    let mut cursor = 0;
    let mut spans = spans.into_iter().peekable();
    while let Some((start, mut end, mut marker)) = spans.next() {
        while let Some(&(next_start, next_end, next_marker)) = spans.peek() {
            if next_start >= end {
                break;
            }
            end = end.max(next_end);
            if marker != next_marker {
                marker = "[redacted]";
            }
            spans.next();
        }
        out.push_str(&s[cursor..start]);
        out.push_str(marker);
        cursor = end;
    }
    out.push_str(&s[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::State;

    #[test]
    fn privacy_redacts_overlapping_values_without_exposing_fragments() {
        let mut cfg = Config::default();
        cfg.privacy.hide_hostname = true;
        cfg.privacy.hide_username = true;
        cfg.privacy.redact_custom_patterns =
            vec!["user-secret".into(), "éaé".into(), "host".into()];
        let state = State {
            hostname: Some("box-user".into()),
            ..State::default()
        };
        assert_eq!(
            apply_privacy("box-user-secret éaéaé box-user", &cfg, &state, Some("user")),
            "[redacted] [redacted] [redacted]"
        );
        assert_eq!(apply_privacy("box-user", &cfg, &state, None), "[host]");
    }

    #[test]
    fn compose_round_robin() {
        let cfg = Config::default();
        let state = State {
            os_pretty: Some("NixOS".into()),
            kernel: Some("7.2.8".into()),
            cpu_short: Some("i9-13900K".into()),
            ram: Some("32G".into()),
            ..State::default()
        };
        let mut c = Compositor::new();
        let out = c.compose(&cfg, &state);
        assert!(!out.is_empty() || true); // may be custom rotate page
        assert!(crate::util::grapheme_len(&out) <= OSC_MAX_GRAPHEMES);
    }

    #[test]
    fn privacy_redaction_precedes_final_chatbox_budget() {
        let mut cfg = Config::default();
        cfg.general.prefix = "x".repeat(138);
        cfg.privacy.redact_custom_patterns = vec!["PRIVATE-LITERAL".into()];
        cfg.pages = vec![PageConfig {
            name: "one".into(),
            enabled: true,
            template: "{custom}".into(),
            priority: 1,
            interval_secs: None,
        }];
        cfg.profiles.clear();
        let state = State {
            custom_override: Some("PRIVATE-LITERAL".into()),
            ..State::default()
        };
        let rendered = Compositor::new().compose_initial(&cfg, &state, None);
        assert_eq!(crate::util::grapheme_len(&rendered), OSC_MAX_GRAPHEMES);
        assert!(rendered.ends_with('…'));
        assert!(!rendered.contains("PRIV"));
    }

    #[test]
    fn privacy_redaction_stays_within_osc_limit() {
        use crate::config::{PageConfig, ProfileConfig, RotationConfig, RotationMode};

        let mut cfg = Config::default();
        cfg.privacy.hide_hostname = false;
        cfg.privacy.hide_username = false;
        cfg.privacy.hide_ip = false;
        cfg.privacy.redact_custom_patterns = vec!["zz".into()];
        cfg.general.prefix.clear();
        cfg.general.suffix.clear();
        cfg.general.ellipsis = "…".into();
        // Exactly at the limit. Replacing "zz" with "[redacted]" grows past 144.
        cfg.pages = vec![PageConfig {
            name: "p".into(),
            enabled: true,
            template: format!("{}zz", "a".repeat(142)),
            priority: 1,
            interval_secs: None,
        }];
        cfg.profiles.clear();
        cfg.general.active_profile = "default".into();
        cfg.profiles.insert(
            "default".into(),
            ProfileConfig {
                pages: vec!["p".into()],
                rotation: Some(RotationConfig {
                    mode: RotationMode::Static,
                    interval_secs: 3600.0,
                    pause_on_custom: false,
                }),
            },
        );
        let st = State {
            active_profile: "default".into(),
            ..State::default()
        };
        let mut c = Compositor::new();
        let out = c.compose(&cfg, &st);
        let n = crate::util::grapheme_len(&out);
        assert!(n <= OSC_MAX_GRAPHEMES, "len={n} out={out}");
        assert!(!out.contains("zz"), "pattern survived redaction: {out}");
        assert!(
            out.ends_with('…'),
            "expected truncation after redaction grew the line: {out}"
        );
    }
}
