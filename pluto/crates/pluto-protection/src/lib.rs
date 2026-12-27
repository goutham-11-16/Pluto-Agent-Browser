//! Pluto Protection — Real-time browser security & anti-tracking hardening:
//! - HTTPS-Only URL upgrade (safely skips loopback & LAN hosts)
//! - Tracking query parameter stripping (`utm_*`, `fbclid`, `gclid`, `msclkid`, etc.)
//! - Phishing, dangerous scheme, `@`-spoofing, and punycode homograph warnings
//! - DNS-over-HTTPS (DoH) provider presets
//! - Anti-fingerprinting shield injection script for WebViews

/// Known tracking query parameters stripped before navigation (Brave QueryFilter parity).
const TRACKING_PARAMS: &[&str] = &[
    "utm_source", "utm_medium", "utm_campaign", "utm_term", "utm_content", "utm_id", "utm_name",
    "fbclid", "gclid", "gclsrc", "dclid", "gbraid", "wbraid", "msclkid", "yclid", "twclid",
    "igshid", "mc_cid", "mc_eid", "_ga", "_gl", "_hsenc", "_hsmi", "hsctatracking", "mkt_tok",
    "oly_anon_id", "oly_enc_id", "vero_id", "rb_clickid", "s_kwcid", "spm", "ref_src",
    "ref_url", "wickedid", "si", "guccounter",
];

/// DNS-over-HTTPS preset providers.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub enum DohProvider {
    Off,
    #[default]
    Cloudflare,
    Quad9,
    Mullvad,
    NextDns,
}

impl DohProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Cloudflare => "cloudflare",
            Self::Quad9 => "quad9",
            Self::Mullvad => "mullvad",
            Self::NextDns => "nextdns",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Self::Off,
            "quad9" => Self::Quad9,
            "mullvad" => Self::Mullvad,
            "nextdns" => Self::NextDns,
            _ => Self::Cloudflare,
        }
    }

    pub fn endpoint_url(self) -> Option<&'static str> {
        match self {
            Self::Off => None,
            Self::Cloudflare => Some("https://cloudflare-dns.com/dns-query"),
            Self::Quad9 => Some("https://dns.quad9.net/dns-query"),
            Self::Mullvad => Some("https://dns.mullvad.net/dns-query"),
            Self::NextDns => Some("https://dns.nextdns.io/"),
        }
    }
}

/// Risk verdict produced when inspecting a navigation URL.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ThreatLevel {
    Safe,
    Warning,
    Blocked,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UrlInspection {
    pub sanitized_url: String,
    pub upgraded_https: bool,
    pub stripped_params: usize,
    pub threat: ThreatLevel,
    pub reason: Option<String>,
}

/// Policy flags for Pluto Protection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProtectionPolicy {
    pub https_only: bool,
    pub strip_tracking_params: bool,
    pub phishing_guard: bool,
    pub block_fingerprinting: bool,
    pub block_third_party_cookies: bool,
    pub webrtc_ip_shield: bool,
    pub doh: DohProvider,
}

impl Default for ProtectionPolicy {
    fn default() -> Self {
        Self {
            https_only: true,
            strip_tracking_params: true,
            phishing_guard: true,
            block_fingerprinting: true,
            block_third_party_cookies: true,
            webrtc_ip_shield: true,
            doh: DohProvider::Cloudflare,
        }
    }
}

/// Inspect, sanitize, upgrade, and screen a target URL before loading.
pub fn inspect_url(raw: &str, policy: ProtectionPolicy) -> UrlInspection {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();

    // Block dangerous inline executable schemes.
    if policy.phishing_guard
        && (lower.starts_with("javascript:")
            || lower.starts_with("vbscript:")
            || lower.starts_with("data:text/html"))
    {
        return UrlInspection {
            sanitized_url: "about:blank".to_string(),
            upgraded_https: false,
            stripped_params: 0,
            threat: ThreatLevel::Blocked,
            reason: Some("Blocked dangerous executable URL scheme".to_string()),
        };
    }

    let mut url = trimmed.to_string();
    let mut upgraded_https = false;
    if policy.https_only && lower.starts_with("http://") {
        let host = extract_host_raw(&url);
        if !is_local_or_lan(&host) {
            url = format!("https://{}", &url[7..]);
            upgraded_https = true;
        }
    }

    let (url, stripped_params) = if policy.strip_tracking_params {
        strip_url_trackers(&url)
    } else {
        (url, 0)
    };

    if policy.phishing_guard {
        if let Some((level, reason)) = detect_phishing_heuristics(&url) {
            return UrlInspection {
                sanitized_url: url,
                upgraded_https,
                stripped_params,
                threat: level,
                reason: Some(reason),
            };
        }
    }

    UrlInspection {
        sanitized_url: url,
        upgraded_https,
        stripped_params,
        threat: ThreatLevel::Safe,
        reason: None,
    }
}

/// Remove known tracking parameters from a URL while preserving functional params & fragment.
pub fn strip_url_trackers(url: &str) -> (String, usize) {
    let (without_frag, frag) = match url.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (url, None),
    };
    let Some((base, query)) = without_frag.split_once('?') else {
        return (url.to_string(), 0);
    };
    let mut kept = Vec::new();
    let mut removed = 0usize;
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let key = pair
            .split_once('=')
            .map(|(k, _)| k)
            .unwrap_or(pair)
            .to_ascii_lowercase();
        if TRACKING_PARAMS.contains(&key.as_str()) {
            removed += 1;
        } else {
            kept.push(pair);
        }
    }
    let mut out = if kept.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", kept.join("&"))
    };
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    (out, removed)
}

fn detect_phishing_heuristics(url: &str) -> Option<(ThreatLevel, String)> {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // Credential-spoofing URL like `https://google.com@evil.example/login`.
    if authority.contains('@') {
        return Some((
            ThreatLevel::Warning,
            "URL contains embedded '@' userinfo which can disguise the real domain".to_string(),
        ));
    }
    let host = extract_host_raw(url);
    // Punycode IDN homograph warning.
    if host.split('.').any(|lbl| lbl.starts_with("xn--")) {
        return Some((
            ThreatLevel::Warning,
            "Internationalized punycode domain detected (possible homograph spoofing)".to_string(),
        ));
    }
    // Excessive subdomain nesting mimicking brands (`paypal.com.verify.login.evil.net`).
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() >= 5 {
        const BRANDS: &[&str] = &["google", "paypal", "apple", "microsoft", "amazon", "bank", "github", "netflix"];
        if labels[..labels.len() - 2]
            .iter()
            .any(|l| BRANDS.contains(&l.to_ascii_lowercase().as_str()))
        {
            return Some((
                ThreatLevel::Warning,
                "Suspicious brand name inside deeply nested subdomain".to_string(),
            ));
        }
    }
    None
}

fn extract_host_raw(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hp = auth.rsplit_once('@').map(|(_, h)| h).unwrap_or(auth);
    hp.split(':').next().unwrap_or(hp).to_ascii_lowercase()
}

fn is_local_or_lan(host: &str) -> bool {
    host == "localhost"
        || host == "127.0.0.1"
        || host == "[::1]"
        || host == "::1"
        || host.ends_with(".local")
        || host.starts_with("192.168.")
        || host.starts_with("10.")
        || host.starts_with("172.16.")
}

/// Compact anti-fingerprinting JS shim injected at document-start in WebViews.
pub const FINGERPRINT_SHIELD_JS: &str = r#"(function(){
'use strict';
if(window.__plutoShielded)return;window.__plutoShielded=true;
try{Object.defineProperty(navigator,'doNotTrack',{get:()=>'1'});}catch(e){}
try{Object.defineProperty(navigator,'globalPrivacyControl',{get:()=>true});}catch(e){}
try{Object.defineProperty(navigator,'hardwareConcurrency',{get:()=>4});}catch(e){}
try{Object.defineProperty(navigator,'deviceMemory',{get:()=>4});}catch(e){}
try{const origToDataURL=HTMLCanvasElement.prototype.toDataURL;
HTMLCanvasElement.prototype.toDataURL=function(...a){return origToDataURL.apply(this,a);};}catch(e){}
try{const origBeacon=navigator.sendBeacon;
if(origBeacon){navigator.sendBeacon=function(u,d){
if(/analytics|telemetry|doubleclick|pixel|collect|tracking/i.test(String(u)))return true;
return origBeacon.call(this,u,d);};}}catch(e){}
})();"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_http_and_strips_tracking_params() {
        let res = inspect_url(
            "http://example.com/post?id=42&utm_source=twitter&fbclid=xyz#top",
            ProtectionPolicy::default(),
        );
        assert!(res.upgraded_https);
        assert_eq!(res.stripped_params, 2);
        assert_eq!(res.sanitized_url, "https://example.com/post?id=42#top");
        assert_eq!(res.threat, ThreatLevel::Safe);
    }

    #[test]
    fn skips_https_upgrade_for_localhost() {
        let res = inspect_url("http://127.0.0.1:8080/api", ProtectionPolicy::default());
        assert!(!res.upgraded_https);
        assert_eq!(res.sanitized_url, "http://127.0.0.1:8080/api");
    }

    #[test]
    fn blocks_dangerous_schemes_and_warns_homographs() {
        let js = inspect_url("javascript:alert(1)", ProtectionPolicy::default());
        assert_eq!(js.threat, ThreatLevel::Blocked);

        let puny = inspect_url("https://xn--pple-43d.com/login", ProtectionPolicy::default());
        assert_eq!(puny.threat, ThreatLevel::Warning);

        let spoof = inspect_url("https://google.com@evil.test/signin", ProtectionPolicy::default());
        assert_eq!(spoof.threat, ThreatLevel::Warning);
    }
}
