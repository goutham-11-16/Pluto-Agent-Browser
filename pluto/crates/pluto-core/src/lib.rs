//! Pluto Core — Single unified Rust browser engine powering Windows, macOS, Linux,
//! Android, and Android TV.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub use pluto_protection::{self, DohProvider, ProtectionPolicy, ThreatLevel, UrlInspection};
pub use pluto_shields::{self, BlockerResult, ResourceType, ShieldsEngine, ShieldsMode, ShieldsStats};
pub use pluto_theme::{self, GlassMaterial, GlassPreset, Palette, ThemeConfig, ThemeMode};
pub use pluto_vault::{self, GeneratorOptions, PasswordStrength, PasswordVault};

pub const PLUTO_VERSION: &str = "2.0.0";
pub const PLUTO_NAME: &str = "Pluto";

/// Default search engine presets.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub enum SearchEngine {
    #[default]
    Brave,
    DuckDuckGo,
    Startpage,
    Google,
    Kagi,
}

impl SearchEngine {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Brave => "brave",
            Self::DuckDuckGo => "duckduckgo",
            Self::Startpage => "startpage",
            Self::Google => "google",
            Self::Kagi => "kagi",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "duckduckgo" | "ddg" => Self::DuckDuckGo,
            "startpage" => Self::Startpage,
            "google" => Self::Google,
            "kagi" => Self::Kagi,
            _ => Self::Brave,
        }
    }

    pub fn search_url(self, query: &str) -> String {
        let encoded = url_encode(query);
        match self {
            Self::Brave => format!("https://search.brave.com/search?q={encoded}"),
            Self::DuckDuckGo => format!("https://duckduckgo.com/?q={encoded}"),
            Self::Startpage => format!("https://www.startpage.com/do/search?query={encoded}"),
            Self::Google => format!("https://www.google.com/search?q={encoded}"),
            Self::Kagi => format!("https://kagi.com/search?q={encoded}"),
        }
    }
}

/// Persistent browser settings.
#[derive(Clone, Debug)]
pub struct BrowserSettings {
    pub onboarding_completed: bool,
    pub onboarding_step: u8,
    pub search_engine: SearchEngine,
    pub home_url: String,
    pub theme: ThemeConfig,
    pub shields_mode: ShieldsMode,
    pub protection: ProtectionPolicy,
    pub memory_saver_enabled: bool,
    pub sleep_tab_after_secs: u64,
    pub restore_session: bool,
    pub tv_mode: bool,
    pub agent_bridge_enabled: bool,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            onboarding_completed: false,
            onboarding_step: 0,
            search_engine: SearchEngine::Brave,
            home_url: "pluto://newtab".to_string(),
            theme: ThemeConfig::default(),
            shields_mode: ShieldsMode::Standard,
            protection: ProtectionPolicy::default(),
            memory_saver_enabled: true,
            sleep_tab_after_secs: 300,
            restore_session: true,
            tv_mode: false,
            agent_bridge_enabled: false,
        }
    }
}

impl BrowserSettings {
    pub fn serialize(&self) -> String {
        format!(
            concat!(
                "onboarding_completed={}\n",
                "onboarding_step={}\n",
                "search_engine={}\n",
                "home_url={}\n",
                "theme_mode={}\n",
                "glass_material={}\n",
                "glass_preset={}\n",
                "surface_opacity={:.3}\n",
                "shields_mode={}\n",
                "https_only={}\n",
                "strip_tracking_params={}\n",
                "phishing_guard={}\n",
                "block_fingerprinting={}\n",
                "block_third_party_cookies={}\n",
                "webrtc_ip_shield={}\n",
                "doh={}\n",
                "memory_saver_enabled={}\n",
                "sleep_tab_after_secs={}\n",
                "restore_session={}\n",
                "tv_mode={}\n",
                "agent_bridge_enabled={}\n"
            ),
            self.onboarding_completed,
            self.onboarding_step,
            self.search_engine.as_str(),
            self.home_url.replace(['\n', '\r'], ""),
            self.theme.mode.as_str(),
            self.theme.material.as_str(),
            self.theme.preset.as_str(),
            self.theme.surface_opacity,
            self.shields_mode.as_str(),
            self.protection.https_only,
            self.protection.strip_tracking_params,
            self.protection.phishing_guard,
            self.protection.block_fingerprinting,
            self.protection.block_third_party_cookies,
            self.protection.webrtc_ip_shield,
            self.protection.doh.as_str(),
            self.memory_saver_enabled,
            self.sleep_tab_after_secs,
            self.restore_session,
            self.tv_mode,
            self.agent_bridge_enabled
        )
    }

    pub fn deserialize(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "onboarding_completed" => s.onboarding_completed = parse_bool(v, s.onboarding_completed),
                "onboarding_step" => {
                    if let Ok(n) = v.parse::<u8>() {
                        s.onboarding_step = n;
                    }
                }
                "search_engine" => s.search_engine = SearchEngine::parse(v),
                "home_url" if !v.is_empty() => s.home_url = v.to_string(),
                "theme_mode" => s.theme.mode = ThemeMode::parse(v),
                "glass_material" => s.theme.material = GlassMaterial::parse(v),
                "glass_preset" => s.theme.preset = GlassPreset::parse(v),
                "surface_opacity" => {
                    if let Ok(f) = v.parse::<f32>() {
                        s.theme.surface_opacity = f.clamp(0.05, 0.95);
                    }
                }
                "shields_mode" => s.shields_mode = ShieldsMode::parse(v),
                "https_only" => s.protection.https_only = parse_bool(v, s.protection.https_only),
                "strip_tracking_params" => {
                    s.protection.strip_tracking_params = parse_bool(v, s.protection.strip_tracking_params);
                }
                "phishing_guard" => s.protection.phishing_guard = parse_bool(v, s.protection.phishing_guard),
                "block_fingerprinting" => {
                    s.protection.block_fingerprinting = parse_bool(v, s.protection.block_fingerprinting);
                }
                "block_third_party_cookies" => {
                    s.protection.block_third_party_cookies =
                        parse_bool(v, s.protection.block_third_party_cookies);
                }
                "webrtc_ip_shield" => {
                    s.protection.webrtc_ip_shield = parse_bool(v, s.protection.webrtc_ip_shield);
                }
                "doh" => s.protection.doh = DohProvider::parse(v),
                "memory_saver_enabled" => {
                    s.memory_saver_enabled = parse_bool(v, s.memory_saver_enabled);
                }
                "sleep_tab_after_secs" => {
                    if let Ok(n) = v.parse::<u64>() {
                        s.sleep_tab_after_secs = n.clamp(30, 7200);
                    }
                }
                "restore_session" => s.restore_session = parse_bool(v, s.restore_session),
                "tv_mode" => s.tv_mode = parse_bool(v, s.tv_mode),
                "agent_bridge_enabled" => {
                    s.agent_bridge_enabled = parse_bool(v, s.agent_bridge_enabled);
                }
                _ => {}
            }
        }
        s
    }
}

/// Lightweight tab descriptor with hibernation support.
#[derive(Clone, Debug)]
pub struct Tab {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub back_stack: Vec<String>,
    pub forward_stack: Vec<String>,
    pub pinned: bool,
    pub incognito: bool,
    pub sleeping: bool,
    pub blocked_count: u64,
    pub last_active_at: u64,
}

#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visited_at: u64,
}

#[derive(Clone, Debug)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
    pub folder: String,
}

/// Unified runtime engine holding tabs, Shields, Protection, Vault, and Theme.
pub struct PlutoEngine {
    pub settings: BrowserSettings,
    pub shields: ShieldsEngine,
    pub vault: Option<PasswordVault>,
    pub tabs: Vec<Tab>,
    pub active_tab_id: u64,
    pub history: Vec<HistoryEntry>,
    pub bookmarks: Vec<Bookmark>,
    pub https_upgrades: u64,
    pub params_stripped: u64,
    next_tab_id: u64,
    data_dir: Option<PathBuf>,
}

impl Default for PlutoEngine {
    fn default() -> Self {
        Self::new(None)
    }
}

impl PlutoEngine {
    pub fn new(data_dir: Option<PathBuf>) -> Self {
        let settings = data_dir
            .as_ref()
            .and_then(|d| fs::read_to_string(d.join("pluto.conf")).ok())
            .map(|txt| BrowserSettings::deserialize(&txt))
            .unwrap_or_default();

        let mut shields = ShieldsEngine::with_default_lists();
        shields.mode = settings.shields_mode;
        shields.block_fingerprinting = settings.protection.block_fingerprinting;

        let now = unix_now();
        let initial_tab = Tab {
            id: 1,
            title: "New Tab".to_string(),
            url: "pluto://newtab".to_string(),
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            pinned: false,
            incognito: false,
            sleeping: false,
            blocked_count: 0,
            last_active_at: now,
        };

        let bookmarks = vec![
            Bookmark { title: "GitHub".into(), url: "https://github.com".into(), folder: "Speed Dial".into() },
            Bookmark { title: "Rust".into(), url: "https://www.rust-lang.org".into(), folder: "Speed Dial".into() },
            Bookmark { title: "Brave Search".into(), url: "https://search.brave.com".into(), folder: "Speed Dial".into() },
            Bookmark { title: "YouTube".into(), url: "https://www.youtube.com".into(), folder: "Speed Dial".into() },
            Bookmark { title: "Wikipedia".into(), url: "https://en.wikipedia.org".into(), folder: "Speed Dial".into() },
            Bookmark { title: "MDN Docs".into(), url: "https://developer.mozilla.org".into(), folder: "Speed Dial".into() },
        ];

        Self {
            settings,
            shields,
            vault: None,
            tabs: vec![initial_tab],
            active_tab_id: 1,
            history: Vec::new(),
            bookmarks,
            https_upgrades: 0,
            params_stripped: 0,
            next_tab_id: 2,
            data_dir,
        }
    }

    pub fn vault_path(&self) -> Option<PathBuf> {
        self.data_dir.as_ref().map(|d| d.join("vault.plt"))
    }

    pub fn vault_exists(&self) -> bool {
        self.vault_path().is_some_and(|p| p.exists())
    }

    pub fn save_settings(&self) -> Result<(), String> {
        let Some(ref dir) = self.data_dir else {
            return Ok(());
        };
        fs::create_dir_all(dir).map_err(|e| format!("failed to create data dir: {e}"))?;
        fs::write(dir.join("pluto.conf"), self.settings.serialize())
            .map_err(|e| format!("failed to write settings: {e}"))
    }

    pub fn save_vault(&self) -> Result<(), String> {
        if let (Some(vault), Some(path)) = (&self.vault, self.vault_path()) {
            vault.save_to_file(&path)?;
        }
        Ok(())
    }

    pub fn open_tab(&mut self, url: &str, incognito: bool) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let resolved = self.resolve_omnibox(url);
        let inspection = pluto_protection::inspect_url(&resolved, self.settings.protection);
        if inspection.upgraded_https {
            self.https_upgrades += 1;
        }
        self.params_stripped += inspection.stripped_params as u64;
        let target = if inspection.threat == ThreatLevel::Blocked {
            "about:blank".to_string()
        } else {
            inspection.sanitized_url
        };
        self.tabs.push(Tab {
            id,
            title: short_title(&target),
            url: target,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            pinned: false,
            incognito,
            sleeping: false,
            blocked_count: 0,
            last_active_at: unix_now(),
        });
        self.active_tab_id = id;
        id
    }

    pub fn close_tab(&mut self, id: u64) -> bool {
        if self.tabs.len() <= 1 {
            return false;
        }
        let before = self.tabs.len();
        self.tabs.retain(|t| t.id != id);
        if self.active_tab_id == id
            && let Some(first) = self.tabs.last()
        {
            self.active_tab_id = first.id;
        }
        self.tabs.len() < before
    }

    pub fn navigate_tab(&mut self, id: u64, input: &str) -> UrlInspection {
        let resolved = self.resolve_omnibox(input);
        let inspection = pluto_protection::inspect_url(&resolved, self.settings.protection);
        if inspection.upgraded_https {
            self.https_upgrades += 1;
        }
        self.params_stripped += inspection.stripped_params as u64;

        let now = unix_now();
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            if tab.url != inspection.sanitized_url {
                tab.back_stack.push(tab.url.clone());
                tab.forward_stack.clear();
            }
            tab.url = inspection.sanitized_url.clone();
            tab.title = short_title(&tab.url);
            tab.sleeping = false;
            tab.last_active_at = now;
            if !tab.incognito && !tab.url.starts_with("pluto://") && tab.url != "about:blank" {
                self.history.push(HistoryEntry {
                    url: tab.url.clone(),
                    title: tab.title.clone(),
                    visited_at: now,
                });
                if self.history.len() > 1000 {
                    let drop = self.history.len() - 1000;
                    self.history.drain(0..drop);
                }
            }
        }
        inspection
    }

    /// Suspend idle background tabs to keep memory footprint ultra-low.
    pub fn hibernate_idle_tabs(&mut self, now_unix: u64) -> usize {
        if !self.settings.memory_saver_enabled {
            return 0;
        }
        let threshold = self.settings.sleep_tab_after_secs;
        let active = self.active_tab_id;
        let mut slept = 0usize;
        for tab in &mut self.tabs {
            if tab.id == active || tab.pinned || tab.sleeping || tab.url.starts_with("pluto://") {
                continue;
            }
            if now_unix.saturating_sub(tab.last_active_at) >= threshold {
                tab.sleeping = true;
                slept += 1;
            }
        }
        slept
    }

    /// Convert omnibox text to either an internal `pluto://` URI, an HTTP(S) URL, or a search query.
    pub fn resolve_omnibox(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return "pluto://newtab".to_string();
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("pluto://")
            || lower.starts_with("https://")
            || lower.starts_with("http://")
            || lower.starts_with("about:")
            || lower.starts_with("javascript:")
            || lower.starts_with("vbscript:")
            || lower.starts_with("data:")
        {
            return trimmed.to_string();
        }
        if lower == "localhost" || lower.starts_with("localhost:") || lower.starts_with("127.0.0.1") {
            return format!("http://{trimmed}");
        }
        let looks_like_domain = !trimmed.contains(' ') && trimmed.contains('.') && !trimmed.ends_with('.');
        if looks_like_domain {
            return format!("https://{trimmed}");
        }
        self.settings.search_engine.search_url(trimmed)
    }

    pub fn set_shields_mode(&mut self, mode: ShieldsMode) {
        self.settings.shields_mode = mode;
        self.shields.mode = mode;
    }

    pub fn intercept_for_tab(&mut self, tab_id: u64, url: &str, source_url: &str, rtype: ResourceType) -> BlockerResult {
        let res = self.shields.intercept_request(url, source_url, rtype);
        if res.matched
            && let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id)
        {
            tab.blocked_count += 1;
        }
        res
    }

    /// Compact JSON snapshot sent to Desktop UI, Android, and Android TV.
    pub fn state_json(&self) -> String {
        let palette = self.settings.theme.resolve();
        let theme_json = palette.to_json(self.settings.theme.material, self.settings.theme.preset);
        let tabs_json: Vec<String> = self
            .tabs
            .iter()
            .map(|t| {
                format!(
                    "{{\"id\":{},\"title\":\"{}\",\"url\":\"{}\",\"pinned\":{},\"incognito\":{},\"sleeping\":{},\"blockedCount\":{}}}",
                    t.id,
                    json_escape(&t.title),
                    json_escape(&t.url),
                    t.pinned,
                    t.incognito,
                    t.sleeping,
                    t.blocked_count
                )
            })
            .collect();
        let bookmarks_json: Vec<String> = self
            .bookmarks
            .iter()
            .map(|b| {
                format!(
                    "{{\"title\":\"{}\",\"url\":\"{}\",\"folder\":\"{}\"}}",
                    json_escape(&b.title),
                    json_escape(&b.url),
                    json_escape(&b.folder)
                )
            })
            .collect();
        let vault_unlocked = self.vault.as_ref().is_some_and(PasswordVault::is_unlocked);
        let vault_count = self.vault.as_ref().map_or(0, PasswordVault::len);
        format!(
            concat!(
                "{{\"name\":\"{}\",\"version\":\"{}\",\"onboardingCompleted\":{},\"onboardingStep\":{},",
                "\"searchEngine\":\"{}\",\"shieldsMode\":\"{}\",\"ruleCount\":{},\"cosmeticCount\":{},",
                "\"httpsOnly\":{},\"stripParams\":{},\"phishingGuard\":{},\"fingerprintShield\":{},",
                "\"blockThirdPartyCookies\":{},\"webrtcShield\":{},\"doh\":\"{}\",",
                "\"memorySaver\":{},\"sleepAfterSecs\":{},\"tvMode\":{},",
                "\"httpsUpgrades\":{},\"paramsStripped\":{},",
                "\"vaultExists\":{},\"vaultUnlocked\":{},\"vaultCount\":{},",
                "\"activeTabId\":{},\"stats\":{},\"theme\":{},\"tabs\":[{}],\"bookmarks\":[{}]}}"
            ),
            PLUTO_NAME,
            PLUTO_VERSION,
            self.settings.onboarding_completed,
            self.settings.onboarding_step,
            self.settings.search_engine.as_str(),
            self.shields.mode.as_str(),
            self.shields.rule_count(),
            self.shields.cosmetic_rule_count(),
            self.settings.protection.https_only,
            self.settings.protection.strip_tracking_params,
            self.settings.protection.phishing_guard,
            self.settings.protection.block_fingerprinting,
            self.settings.protection.block_third_party_cookies,
            self.settings.protection.webrtc_ip_shield,
            self.settings.protection.doh.as_str(),
            self.settings.memory_saver_enabled,
            self.settings.sleep_tab_after_secs,
            self.settings.tv_mode,
            self.https_upgrades,
            self.params_stripped,
            self.vault_exists(),
            vault_unlocked,
            vault_count,
            self.active_tab_id,
            self.shields.stats.to_json(),
            theme_json,
            tabs_json.join(","),
            bookmarks_json.join(",")
        )
    }
}

/// Platform default configuration directory (`~/.config/pluto`, `%APPDATA%\Pluto`, macOS Application Support).
pub fn default_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("Pluto");
    }
    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join("Library/Application Support/Pluto");
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("pluto");
    }
    if let Ok(home) = std::env::var("HOME") {
        return Path::new(&home).join(".config/pluto");
    }
    PathBuf::from(".pluto")
}

fn short_title(url: &str) -> String {
    match url {
        "pluto://newtab" => "New Tab".to_string(),
        "pluto://settings" => "Settings".to_string(),
        "pluto://passwords" => "Passwords".to_string(),
        "pluto://protection" => "Protection".to_string(),
        "pluto://onboarding" => "Welcome to Pluto".to_string(),
        _ => {
            let host = pluto_shields::extract_host(url);
            if host.is_empty() {
                "Page".to_string()
            } else {
                host.trim_start_matches("www.").to_string()
            }
        }
    }
}

fn parse_bool(s: &str, fallback: bool) -> bool {
    match s.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => true,
        "false" | "0" | "no" | "off" => false,
        _ => fallback,
    }
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            other => out.push(other),
        }
    }
    out
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omnibox_and_settings_roundtrip() {
        let mut engine = PlutoEngine::new(None);
        assert_eq!(engine.resolve_omnibox("rust-lang.org"), "https://rust-lang.org");
        assert_eq!(engine.resolve_omnibox("localhost:3000"), "http://localhost:3000");
        assert!(engine.resolve_omnibox("pluto rust browser").starts_with("https://search.brave.com/search?q="));

        engine.settings.onboarding_completed = true;
        engine.settings.theme.material = GlassMaterial::Acrylic;
        engine.settings.tv_mode = true;
        let roundtrip = BrowserSettings::deserialize(&engine.settings.serialize());
        assert!(roundtrip.onboarding_completed);
        assert_eq!(roundtrip.theme.material, GlassMaterial::Acrylic);
        assert!(roundtrip.tv_mode);
    }

    #[test]
    fn hibernates_only_idle_background_unpinned_tabs() {
        let mut engine = PlutoEngine::new(None);
        let bg = engine.open_tab("https://example.com", false);
        let fg = engine.open_tab("https://rust-lang.org", false);
        let pinned = engine.open_tab("https://github.com", false);
        engine.tabs.iter_mut().find(|t| t.id == pinned).unwrap().pinned = true;
        engine.active_tab_id = fg;
        let future = unix_now() + 600;
        let slept = engine.hibernate_idle_tabs(future);
        assert_eq!(slept, 1);
        assert!(engine.tabs.iter().find(|t| t.id == bg).unwrap().sleeping);
        assert!(!engine.tabs.iter().find(|t| t.id == fg).unwrap().sleeping);
        assert!(!engine.tabs.iter().find(|t| t.id == pinned).unwrap().sleeping);
    }
}
