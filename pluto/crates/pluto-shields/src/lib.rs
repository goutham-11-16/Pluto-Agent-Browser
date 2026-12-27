//! Pluto Shields — Ultra-fast, Brave Core (`adblock-rust`)-compatible ad blocker,
//! tracker disabler, cosmetic CSS filter generator, and live bandwidth/time telemetry engine.
//!
//! Parses standard Adblock Plus / EasyList / EasyPrivacy / uBlock Origin / hosts syntax:
//! - Domain anchors: `||example.com^` (O(labels) HashMap suffix lookup — sub-microsecond!)
//! - Exceptions: `@@||safe.example.com^`
//! - Wildcards & separators: `/ads/*$third-party`, `^` matches non-word URL boundary
//! - Options: `$script`, `$image`, `$stylesheet`, `$xhr`/`$xmlhttprequest`, `$subdocument`,
//!   `$font`, `$media`, `$third-party`, `$~third-party`, `$important`, `$badfilter`,
//!   `$domain=a.com|~b.com`, `$redirect=...`
//! - Hosts syntax: `0.0.0.0 tracker.example.com`
//! - Cosmetic filtering: `##.adsbygoogle`, `news.example##.promo`, `news.example#@#.keep`
//!
//! When built with CI network access, `pluto/integrations/pluto-brave-adapter` can plug in
//! upstream `brave/adblock-rust` 0.14 directly behind the same Shields API.

pub mod default_lists;

use std::collections::{HashMap, HashSet};

/// Resource category for network request matching.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ResourceType {
    Document,
    Subdocument,
    Script,
    Image,
    Stylesheet,
    Font,
    Media,
    Xhr,
    Websocket,
    Other,
}

impl ResourceType {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "document" | "main_frame" => Some(Self::Document),
            "subdocument" | "sub_frame" | "iframe" => Some(Self::Subdocument),
            "script" => Some(Self::Script),
            "image" | "img" => Some(Self::Image),
            "stylesheet" | "css" => Some(Self::Stylesheet),
            "font" => Some(Self::Font),
            "media" => Some(Self::Media),
            "xmlhttprequest" | "xhr" | "fetch" => Some(Self::Xhr),
            "websocket" | "ws" => Some(Self::Websocket),
            "other" => Some(Self::Other),
            _ => None,
        }
    }

    fn bit(self) -> u16 {
        1u16 << (self as u16)
    }

    /// Average bytes saved per blocked resource (used for transparent telemetry).
    fn estimated_bytes(self) -> u64 {
        match self {
            Self::Script => 48_000,
            Self::Image => 64_000,
            Self::Media => 256_000,
            Self::Subdocument => 96_000,
            Self::Stylesheet => 22_000,
            Self::Font => 32_000,
            Self::Xhr => 12_000,
            _ => 18_000,
        }
    }
}

/// Shield aggressiveness level (matches Brave Shields: Off / Standard / Aggressive).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub enum ShieldsMode {
    Off,
    #[default]
    Standard,
    Aggressive,
}

impl ShieldsMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Standard => "standard",
            Self::Aggressive => "aggressive",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "disabled" => Self::Off,
            "aggressive" | "strict" => Self::Aggressive,
            _ => Self::Standard,
        }
    }
}

/// Result returned for each intercepted network request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockerResult {
    pub matched: bool,
    pub important: bool,
    pub exception: Option<String>,
    pub matched_rule: Option<String>,
    pub redirect: Option<String>,
    pub category: &'static str,
}

impl BlockerResult {
    fn allow() -> Self {
        Self {
            matched: false,
            important: false,
            exception: None,
            matched_rule: None,
            redirect: None,
            category: "allowed",
        }
    }
}

#[derive(Clone, Debug)]
struct NetworkRule {
    raw: String,
    pattern: String,
    domain_anchor: Option<String>,
    is_exception: bool,
    important: bool,
    third_party: Option<bool>,
    type_mask: u16,
    type_negated: bool,
    include_domains: Vec<String>,
    exclude_domains: Vec<String>,
    redirect: Option<String>,
}

impl NetworkRule {
    fn matches_options(&self, source_host: &str, url_host: &str, rtype: ResourceType) -> bool {
        if self.type_mask != 0 {
            let has = (self.type_mask & rtype.bit()) != 0;
            if (!self.type_negated && !has) || (self.type_negated && has) {
                return false;
            }
        }
        if let Some(want_third_party) = self.third_party {
            let is_tp = is_third_party(source_host, url_host);
            if is_tp != want_third_party {
                return false;
            }
        }
        if !self.include_domains.is_empty()
            && !self
                .include_domains
                .iter()
                .any(|d| host_matches(source_host, d))
        {
            return false;
        }
        if self
            .exclude_domains
            .iter()
            .any(|d| host_matches(source_host, d))
        {
            return false;
        }
        true
    }

    fn matches_url(&self, lower_url: &str, url_host: &str) -> bool {
        if let Some(ref anchor) = self.domain_anchor {
            if !host_matches(url_host, anchor) {
                return false;
            }
            if self.pattern.is_empty() {
                return true;
            }
        }
        wildcard_sep_match(&self.pattern, lower_url)
    }
}

/// Live telemetry counters for blocked ads, trackers, bytes, and estimated load time.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ShieldsStats {
    pub ads_blocked: u64,
    pub trackers_blocked: u64,
    pub miners_blocked: u64,
    pub cookies_blocked: u64,
    pub bytes_saved: u64,
    pub estimated_ms_saved: u64,
    pub requests_checked: u64,
}

impl ShieldsStats {
    pub fn total_blocked(&self) -> u64 {
        self.ads_blocked + self.trackers_blocked + self.miners_blocked + self.cookies_blocked
    }

    pub fn to_json(&self) -> String {
        format!(
            "{{\"totalBlocked\":{},\"adsBlocked\":{},\"trackersBlocked\":{},\"minersBlocked\":{},\"cookiesBlocked\":{},\"bytesSaved\":{},\"estimatedMsSaved\":{},\"requestsChecked\":{}}}",
            self.total_blocked(),
            self.ads_blocked,
            self.trackers_blocked,
            self.miners_blocked,
            self.cookies_blocked,
            self.bytes_saved,
            self.estimated_ms_saved,
            self.requests_checked
        )
    }
}

/// Main Brave Core–compatible ad & tracker blocking engine.
pub struct ShieldsEngine {
    /// Exact pure-domain block rules (`||foo.com^` with no extra path/options) for O(labels) lookup.
    fast_domain_blocks: HashMap<String, String>,
    /// Exact pure-domain exception rules (`@@||foo.com^`).
    fast_domain_allows: HashMap<String, String>,
    /// General block rules indexed by domain anchor when present.
    anchored_blocks: HashMap<String, Vec<NetworkRule>>,
    /// General allow rules indexed by domain anchor when present.
    anchored_allows: HashMap<String, Vec<NetworkRule>>,
    /// Generic pattern block rules (no domain anchor).
    generic_blocks: Vec<NetworkRule>,
    /// Generic pattern exception rules.
    generic_allows: Vec<NetworkRule>,
    /// Rules disabled via `$badfilter`.
    badfilters: HashSet<String>,
    /// Global cosmetic selectors (`##.selector`).
    generic_cosmetic: Vec<String>,
    /// Site-specific cosmetic selectors (`host##.selector`).
    specific_cosmetic: HashMap<String, Vec<String>>,
    /// Site-specific cosmetic exceptions (`host#@#.selector`).
    cosmetic_exceptions: HashMap<String, HashSet<String>>,
    /// Domains where Shields are temporarily paused by the user.
    paused_sites: HashSet<String>,
    /// Total active network rules.
    network_rule_count: usize,
    /// Global mode (Off / Standard / Aggressive).
    pub mode: ShieldsMode,
    /// Block fingerprinting scripts & APIs.
    pub block_fingerprinting: bool,
    /// Live telemetry stats.
    pub stats: ShieldsStats,
}

impl Default for ShieldsEngine {
    fn default() -> Self {
        Self::with_default_lists()
    }
}

impl ShieldsEngine {
    pub fn empty() -> Self {
        Self {
            fast_domain_blocks: HashMap::new(),
            fast_domain_allows: HashMap::new(),
            anchored_blocks: HashMap::new(),
            anchored_allows: HashMap::new(),
            generic_blocks: Vec::new(),
            generic_allows: Vec::new(),
            badfilters: HashSet::new(),
            generic_cosmetic: Vec::new(),
            specific_cosmetic: HashMap::new(),
            cosmetic_exceptions: HashMap::new(),
            paused_sites: HashSet::new(),
            network_rule_count: 0,
            mode: ShieldsMode::Standard,
            block_fingerprinting: true,
            stats: ShieldsStats::default(),
        }
    }

    pub fn with_default_lists() -> Self {
        let mut engine = Self::empty();
        engine.add_filter_list(default_lists::DEFAULT_FILTER_LIST);
        engine
    }

    pub fn rule_count(&self) -> usize {
        self.network_rule_count
    }

    pub fn cosmetic_rule_count(&self) -> usize {
        let spec: usize = self.specific_cosmetic.values().map(Vec::len).sum();
        self.generic_cosmetic.len() + spec
    }

    pub fn set_site_paused(&mut self, host: &str, paused: bool) {
        let h = host.trim().to_ascii_lowercase();
        if paused {
            self.paused_sites.insert(h);
        } else {
            self.paused_sites.remove(&h);
        }
    }

    pub fn is_site_paused(&self, host: &str) -> bool {
        let lower = host.to_ascii_lowercase();
        self.paused_sites.iter().any(|p| host_matches(&lower, p))
    }

    /// Parse and insert an EasyList / EasyPrivacy / uBlock Origin / hosts filter list.
    pub fn add_filter_list(&mut self, content: &str) -> usize {
        let mut added = 0usize;
        let mut pending_rules = Vec::new();

        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('!') || line.starts_with('[') {
                continue;
            }
            // Cosmetic exception (`domain#@#selector`)
            if let Some((domains, selector)) = line.split_once("#@#") {
                let sel = selector.trim();
                if !sel.is_empty() {
                    for d in domains.split(',').map(str::trim).filter(|d| !d.is_empty()) {
                        self.cosmetic_exceptions
                            .entry(d.to_ascii_lowercase())
                            .or_default()
                            .insert(sel.to_string());
                        added += 1;
                    }
                }
                continue;
            }
            // Cosmetic element hiding (`##selector` or `domain##selector`)
            if let Some((domains, selector)) = line.split_once("##") {
                let sel = selector.trim();
                if sel.is_empty() || sel.starts_with("+js(") {
                    continue;
                }
                if domains.trim().is_empty() {
                    self.generic_cosmetic.push(sel.to_string());
                    added += 1;
                } else {
                    for d in domains.split(',').map(str::trim).filter(|d| !d.is_empty()) {
                        self.specific_cosmetic
                            .entry(d.to_ascii_lowercase())
                            .or_default()
                            .push(sel.to_string());
                        added += 1;
                    }
                }
                continue;
            }
            // Hosts file format (`0.0.0.0 ad.example.com`)
            if let Some(host) = parse_hosts_line(line) {
                self.fast_domain_blocks
                    .insert(host.clone(), format!("||{host}^"));
                self.network_rule_count += 1;
                added += 1;
                continue;
            }
            if let Some((rule, is_badfilter)) = parse_network_rule(line) {
                if is_badfilter {
                    self.badfilters.insert(normalize_badfilter_key(line));
                } else {
                    pending_rules.push(rule);
                }
            }
        }

        for rule in pending_rules {
            if self.badfilters.contains(&rule.raw) {
                continue;
            }
            self.insert_network_rule(rule);
            added += 1;
        }
        added
    }

    /// Add a single user custom rule (returns true if accepted).
    pub fn add_custom_rule(&mut self, rule: &str) -> bool {
        self.add_filter_list(rule) > 0
    }

    fn insert_network_rule(&mut self, rule: NetworkRule) {
        self.network_rule_count += 1;
        let is_pure_domain = rule.domain_anchor.is_some()
            && rule.pattern.is_empty()
            && !rule.important
            && rule.third_party.is_none()
            && rule.type_mask == 0
            && rule.include_domains.is_empty()
            && rule.exclude_domains.is_empty()
            && rule.redirect.is_none();

        if is_pure_domain {
            let anchor = rule.domain_anchor.unwrap();
            if rule.is_exception {
                self.fast_domain_allows.insert(anchor, rule.raw);
            } else {
                self.fast_domain_blocks.insert(anchor, rule.raw);
            }
            return;
        }

        if let Some(ref anchor) = rule.domain_anchor {
            let table = if rule.is_exception {
                &mut self.anchored_allows
            } else {
                &mut self.anchored_blocks
            };
            table.entry(anchor.clone()).or_default().push(rule);
        } else if rule.is_exception {
            self.generic_allows.push(rule);
        } else {
            self.generic_blocks.push(rule);
        }
    }

    /// Check whether a network request should be blocked (pure query without mutating stats).
    pub fn check_network_request(
        &self,
        url: &str,
        source_url: &str,
        resource_type: ResourceType,
    ) -> BlockerResult {
        if self.mode == ShieldsMode::Off {
            return BlockerResult::allow();
        }
        let source_host = extract_host(source_url);
        if !source_host.is_empty() && self.is_site_paused(&source_host) {
            return BlockerResult::allow();
        }
        let url_host = extract_host(url);
        if url_host.is_empty() {
            return BlockerResult::allow();
        }
        let lower_url = url.to_ascii_lowercase();

        // 1. Check `$important` block rules first (ABP/Brave precedence).
        if let Some(r) = self.find_match(&lower_url, &url_host, &source_host, resource_type, false, true) {
            return BlockerResult {
                matched: true,
                important: true,
                exception: None,
                category: classify_rule(&r.raw, &url_host),
                redirect: r.redirect.clone(),
                matched_rule: Some(r.raw.clone()),
            };
        }

        // 2. Check fast O(labels) domain allowlist.
        if let Some(exc) = lookup_domain_map(&self.fast_domain_allows, &url_host) {
            return BlockerResult {
                matched: false,
                important: false,
                exception: Some(exc.to_string()),
                matched_rule: None,
                redirect: None,
                category: "exception",
            };
        }

        // 3. Check general exception rules.
        if let Some(r) = self.find_match(&lower_url, &url_host, &source_host, resource_type, true, false) {
            return BlockerResult {
                matched: false,
                important: false,
                exception: Some(r.raw.clone()),
                matched_rule: None,
                redirect: None,
                category: "exception",
            };
        }

        // 4. Fast O(labels) domain block lookup.
        if let Some(rule_raw) = lookup_domain_map(&self.fast_domain_blocks, &url_host) {
            return BlockerResult {
                matched: true,
                important: false,
                exception: None,
                category: classify_rule(rule_raw, &url_host),
                redirect: None,
                matched_rule: Some(rule_raw.to_string()),
            };
        }

        // 5. General anchored & generic block rules.
        if let Some(r) = self.find_match(&lower_url, &url_host, &source_host, resource_type, false, false) {
            return BlockerResult {
                matched: true,
                important: false,
                exception: None,
                category: classify_rule(&r.raw, &url_host),
                redirect: r.redirect.clone(),
                matched_rule: Some(r.raw.clone()),
            };
        }

        // 6. Aggressive mode: block third-party tracking scripts/beacons heuristically.
        if self.mode == ShieldsMode::Aggressive
            && is_third_party(&source_host, &url_host)
            && matches!(resource_type, ResourceType::Script | ResourceType::Xhr)
            && is_heuristic_tracker(&lower_url)
        {
            return BlockerResult {
                matched: true,
                important: false,
                exception: None,
                matched_rule: Some("pluto:aggressive-tracker-heuristic".to_string()),
                redirect: None,
                category: "tracker",
            };
        }

        BlockerResult::allow()
    }

    /// Check request AND update live Shields telemetry counters.
    pub fn intercept_request(
        &mut self,
        url: &str,
        source_url: &str,
        resource_type: ResourceType,
    ) -> BlockerResult {
        self.stats.requests_checked += 1;
        let result = self.check_network_request(url, source_url, resource_type);
        if result.matched {
            match result.category {
                "tracker" => self.stats.trackers_blocked += 1,
                "miner" => self.stats.miners_blocked += 1,
                "cookie" => self.stats.cookies_blocked += 1,
                _ => self.stats.ads_blocked += 1,
            }
            self.stats.bytes_saved += resource_type.estimated_bytes();
            self.stats.estimated_ms_saved += match resource_type {
                ResourceType::Script | ResourceType::Subdocument => 42,
                ResourceType::Media => 65,
                _ => 24,
            };
        }
        result
    }

    /// Build a compact cosmetic CSS stylesheet hiding ad slots & cookie overlays for `url`.
    pub fn cosmetic_css_for_url(&self, url: &str) -> String {
        if self.mode == ShieldsMode::Off {
            return String::new();
        }
        let host = extract_host(url);
        if !host.is_empty() && self.is_site_paused(&host) {
            return String::new();
        }
        let mut exceptions: HashSet<&str> = HashSet::new();
        for (domain, sels) in &self.cosmetic_exceptions {
            if host_matches(&host, domain) {
                for s in sels {
                    exceptions.insert(s.as_str());
                }
            }
        }
        let mut selectors: Vec<&str> = self
            .generic_cosmetic
            .iter()
            .map(String::as_str)
            .filter(|s| !exceptions.contains(*s))
            .collect();
        for (domain, sels) in &self.specific_cosmetic {
            if host_matches(&host, domain) {
                for s in sels {
                    if !exceptions.contains(s.as_str()) {
                        selectors.push(s.as_str());
                    }
                }
            }
        }
        if selectors.is_empty() {
            return String::new();
        }
        format!(
            "{}{{display:none!important;visibility:hidden!important;height:0!important;}}",
            selectors.join(",")
        )
    }

    fn find_match(
        &self,
        lower_url: &str,
        url_host: &str,
        source_host: &str,
        rtype: ResourceType,
        exceptions: bool,
        only_important: bool,
    ) -> Option<&NetworkRule> {
        let anchored = if exceptions {
            &self.anchored_allows
        } else {
            &self.anchored_blocks
        };
        // Walk domain suffixes from full host up to eTLD+1 (`a.b.c.com` -> `b.c.com` -> `c.com`).
        let mut cursor = url_host;
        loop {
            if let Some(rules) = anchored.get(cursor) {
                for r in rules {
                    if only_important && !r.important {
                        continue;
                    }
                    if r.matches_options(source_host, url_host, rtype)
                        && r.matches_url(lower_url, url_host)
                    {
                        return Some(r);
                    }
                }
            }
            match cursor.find('.') {
                Some(idx) => cursor = &cursor[idx + 1..],
                None => break,
            }
        }

        let generic = if exceptions {
            &self.generic_allows
        } else {
            &self.generic_blocks
        };
        for r in generic {
            if only_important && !r.important {
                continue;
            }
            if r.matches_options(source_host, url_host, rtype)
                && r.matches_url(lower_url, url_host)
            {
                return Some(r);
            }
        }
        None
    }
}

fn parse_hosts_line(line: &str) -> Option<String> {
    let mut parts = line.split_whitespace();
    let ip = parts.next()?;
    if ip != "0.0.0.0" && ip != "127.0.0.1" {
        return None;
    }
    let host = parts.next()?.to_ascii_lowercase();
    if host == "localhost" || host == "localhost.localdomain" || !host.contains('.') {
        return None;
    }
    Some(host)
}

fn parse_network_rule(raw: &str) -> Option<(NetworkRule, bool)> {
    let (is_exception, body) = if let Some(rest) = raw.strip_prefix("@@") {
        (true, rest)
    } else {
        (false, raw)
    };
    let (pattern_part, opts_part) = match body.rsplit_once('$') {
        Some((p, o)) if !o.contains('/') && !o.contains('?') => (p, Some(o)),
        _ => (body, None),
    };

    let mut important = false;
    let mut is_badfilter = false;
    let mut third_party = None;
    let mut type_mask = 0u16;
    let mut type_negated = false;
    let mut include_domains = Vec::new();
    let mut exclude_domains = Vec::new();
    let mut redirect = None;

    if let Some(opts) = opts_part {
        for opt in opts.split(',').map(str::trim).filter(|o| !o.is_empty()) {
            let lower = opt.to_ascii_lowercase();
            match lower.as_str() {
                "important" => important = true,
                "badfilter" => is_badfilter = true,
                "third-party" | "3p" => third_party = Some(true),
                "~third-party" | "first-party" | "1p" => third_party = Some(false),
                _ if lower.starts_with("domain=") => {
                    for d in lower["domain=".len()..].split('|') {
                        if let Some(exc) = d.strip_prefix('~') {
                            exclude_domains.push(exc.to_string());
                        } else if !d.is_empty() {
                            include_domains.push(d.to_string());
                        }
                    }
                }
                _ if lower.starts_with("redirect=") || lower.starts_with("redirect-rule=") => {
                    let val = opt.split_once('=').map(|(_, v)| v.to_string());
                    redirect = val;
                }
                _ => {
                    if let Some(neg) = lower.strip_prefix('~') {
                        if let Some(rt) = ResourceType::parse(neg) {
                            type_mask |= rt.bit();
                            type_negated = true;
                        }
                    } else if let Some(rt) = ResourceType::parse(&lower) {
                        type_mask |= rt.bit();
                    }
                }
            }
        }
    }

    let (domain_anchor, remaining_pattern) = if let Some(rest) = pattern_part.strip_prefix("||") {
        let end = rest
            .find(['/', '^', '?', '*'])
            .unwrap_or(rest.len());
        let host = rest[..end].to_ascii_lowercase();
        let tail = rest[end..].trim_start_matches('^').to_ascii_lowercase();
        if host.is_empty() {
            (None, rest.to_ascii_lowercase())
        } else {
            (Some(host), tail)
        }
    } else {
        (None, pattern_part.to_ascii_lowercase())
    };

    Some((
        NetworkRule {
            raw: raw.to_string(),
            pattern: remaining_pattern,
            domain_anchor,
            is_exception,
            important,
            third_party,
            type_mask,
            type_negated,
            include_domains,
            exclude_domains,
            redirect,
        },
        is_badfilter,
    ))
}

fn normalize_badfilter_key(raw: &str) -> String {
    raw.replace(",badfilter", "")
        .replace("badfilter,", "")
        .replace("$badfilter", "")
}

/// Extract lowercase hostname without scheme, port, or path.
pub fn extract_host(url: &str) -> String {
    let trimmed = url.trim();
    let without_scheme = if let Some(idx) = trimmed.find("://") {
        &trimmed[idx + 3..]
    } else {
        trimmed
    };
    let authority = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, hp)| hp)
        .unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port
            .split(']')
            .next()
            .unwrap_or(host_port)
            .trim_start_matches('[')
    } else {
        host_port.split(':').next().unwrap_or(host_port)
    };
    host.trim_end_matches('.').to_ascii_lowercase()
}

pub fn host_matches(host: &str, rule_domain: &str) -> bool {
    if host == rule_domain {
        return true;
    }
    host.len() > rule_domain.len()
        && host.ends_with(rule_domain)
        && host.as_bytes()[host.len() - rule_domain.len() - 1] == b'.'
}

fn lookup_domain_map<'a>(map: &'a HashMap<String, String>, host: &str) -> Option<&'a str> {
    let mut cursor = host;
    loop {
        if let Some(val) = map.get(cursor) {
            return Some(val.as_str());
        }
        match cursor.find('.') {
            Some(idx) => cursor = &cursor[idx + 1..],
            None => return None,
        }
    }
}

/// Minimal eTLD+1 approximation for third-party check (handles multi-part ccSLDs like `.co.uk`, `.co.in`).
pub fn base_domain(host: &str) -> &str {
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() <= 2 {
        return host;
    }
    let last = labels[labels.len() - 1];
    let second = labels[labels.len() - 2];
    let keep = if last.len() == 2 && matches!(second, "co" | "org" | "net" | "gov" | "ac" | "edu") {
        3.min(labels.len())
    } else {
        2
    };
    let mut start = host.len();
    for part in labels.iter().rev().take(keep) {
        start -= part.len();
        if start > 0 {
            start -= 1;
        }
    }
    if host.as_bytes().get(start) == Some(&b'.') {
        &host[start + 1..]
    } else {
        host
    }
}

pub fn is_third_party(source_host: &str, url_host: &str) -> bool {
    if source_host.is_empty() || url_host.is_empty() {
        return false;
    }
    base_domain(source_host) != base_domain(url_host)
}

/// ABP wildcard (`*`) and separator (`^`) substring matcher without regex backtracking.
fn wildcard_sep_match(pattern: &str, text: &str) -> bool {
    if pattern.is_empty() {
        return true;
    }
    let mut offset = 0usize;
    let parts: Vec<&str> = pattern.split('*').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return true;
    }
    for part in parts {
        match find_with_sep(part, &text[offset..]) {
            Some(pos) => offset += pos + part.len(),
            None => return false,
        }
    }
    true
}

fn is_separator(b: u8) -> bool {
    !(b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'%'))
}

fn find_with_sep(needle: &str, haystack: &str) -> Option<usize> {
    if !needle.contains('^') {
        return haystack.find(needle);
    }
    let nb = needle.as_bytes();
    let hb = haystack.as_bytes();
    if nb.len() > hb.len() {
        return None;
    }
    for start in 0..=(hb.len() - nb.len()) {
        let mut ok = true;
        for i in 0..nb.len() {
            if nb[i] == b'^' {
                if !is_separator(hb[start + i]) {
                    ok = false;
                    break;
                }
            } else if nb[i] != hb[start + i] {
                ok = false;
                break;
            }
        }
        if ok {
            return Some(start);
        }
    }
    None
}

fn classify_rule(raw: &str, host: &str) -> &'static str {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("coin") || lower.contains("mine") || lower.contains("jsecoin") {
        "miner"
    } else if lower.contains("cookie") || lower.contains("consent") || lower.contains("privacy-mgmt") || lower.contains("trustarc") {
        "cookie"
    } else if lower.contains("analytics")
        || lower.contains("pixel")
        || lower.contains("telemetry")
        || lower.contains("hotjar")
        || lower.contains("segment")
        || lower.contains("mixpanel")
        || lower.contains("amplitude")
        || lower.contains("fullstory")
        || lower.contains("clarity.ms")
        || lower.contains("scorecard")
        || lower.contains("quantserve")
        || lower.contains("yandex")
        || host.contains("track")
        || host.contains("metric")
        || host.contains("beacon")
    {
        "tracker"
    } else {
        "ad"
    }
}

fn is_heuristic_tracker(lower_url: &str) -> bool {
    const TOKENS: &[&str] = &[
        "/pixel", "/beacon", "/telemetry", "/collect?", "/analytics.js", "/track.js", "/fingerprinting",
        "fingerprint", "/event?", "/metrics?",
    ];
    TOKENS.iter().any(|t| lower_url.contains(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_ads_trackers_miners_and_respects_exceptions() {
        let mut engine = ShieldsEngine::with_default_lists();
        assert!(engine.rule_count() > 80);

        let ad = engine.intercept_request(
            "https://securepubads.g.doubleclick.net/tag/js/gpt.js",
            "https://news.example.com/article",
            ResourceType::Script,
        );
        assert!(ad.matched);
        assert_eq!(ad.category, "ad");

        let tracker = engine.intercept_request(
            "https://www.google-analytics.com/analytics.js",
            "https://news.example.com/",
            ResourceType::Script,
        );
        assert!(tracker.matched);
        assert_eq!(tracker.category, "tracker");

        let miner = engine.intercept_request(
            "https://coinhive.com/lib/coinhive.min.js",
            "https://sketchy.example.com/",
            ResourceType::Script,
        );
        assert!(miner.matched);
        assert_eq!(miner.category, "miner");

        let allowed = engine.intercept_request(
            "https://accounts.google.com/o/oauth2/auth",
            "https://example.com/login",
            ResourceType::Document,
        );
        assert!(!allowed.matched);
        assert_eq!(engine.stats.total_blocked(), 3);
        assert!(engine.stats.bytes_saved > 100_000);
    }

    #[test]
    fn third_party_and_domain_options_work() {
        let mut engine = ShieldsEngine::empty();
        engine.add_filter_list(
            "||cdn.tracker.io^$script,third-party\n/promo/*$domain=shop.test|~safe.shop.test\n",
        );

        // Third-party script blocked
        assert!(
            engine
                .check_network_request(
                    "https://cdn.tracker.io/t.js",
                    "https://blog.example.com/",
                    ResourceType::Script,
                )
                .matched
        );
        // Same-site script allowed
        assert!(
            !engine
                .check_network_request(
                    "https://cdn.tracker.io/t.js",
                    "https://tracker.io/app",
                    ResourceType::Script,
                )
                .matched
        );
        // Domain scoping
        assert!(
            engine
                .check_network_request(
                    "https://shop.test/promo/banner.png",
                    "https://shop.test/",
                    ResourceType::Image,
                )
                .matched
        );
        assert!(
            !engine
                .check_network_request(
                    "https://shop.test/promo/banner.png",
                    "https://safe.shop.test/",
                    ResourceType::Image,
                )
                .matched
        );
    }

    #[test]
    fn cosmetic_css_and_site_pause_work() {
        let mut engine = ShieldsEngine::with_default_lists();
        engine.add_filter_list("example.com##.custom-ad\nexample.com#@#.adsbygoogle\n");
        let css = engine.cosmetic_css_for_url("https://example.com/page");
        let selectors: Vec<&str> = css
            .split('{')
            .next()
            .unwrap_or("")
            .split(',')
            .collect();
        assert!(selectors.contains(&".custom-ad"));
        assert!(!selectors.contains(&".adsbygoogle"));

        engine.set_site_paused("example.com", true);
        assert!(engine.cosmetic_css_for_url("https://example.com/page").is_empty());
        assert!(
            !engine
                .check_network_request(
                    "https://doubleclick.net/ad.js",
                    "https://example.com/",
                    ResourceType::Script,
                )
                .matched
        );
    }
}
