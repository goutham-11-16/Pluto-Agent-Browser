//! Compact Accessibility-Tree Snapshot with element refs (`@e1`, `@e2`, ...)
//! modeled directly after `vercel-labs/agent-browser` for 10x–20x lower LLM token cost.
//!
//! Automatically tags sensitive inputs (passwords, OTP/2FA, payment cards) and human
//! verification gates (CAPTCHA / anti-bot challenges) so AI agents NEVER read secrets
//! or attempt to solve/bypass bot checks.

use pluto_core::{PlutoEngine, json_escape};
use std::fmt::Write as _;

/// Single semantic node in Pluto's compact accessibility tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A11yNode {
    pub ref_id: Option<String>,
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub selector: String,
    pub interactive: bool,
    pub sensitive: bool,
    pub human_gate: bool,
    pub level: Option<u8>,
}

/// Snapshot of the current browser tab state.
#[derive(Clone, Debug)]
pub struct PageSnapshot {
    pub url: String,
    pub title: String,
    pub nodes: Vec<A11yNode>,
    pub blocked_on_page: u64,
}

impl PageSnapshot {
    /// Render compact token-efficient text snapshot (`vercel-labs/agent-browser` style).
    pub fn to_compact_text(&self, interactive_only: bool) -> String {
        let mut out = String::with_capacity(512);
        let _ = writeln!(out, "url: {}", self.url);
        let _ = writeln!(out, "title: {}", self.title);
        let _ = writeln!(out, "shields_blocked: {}", self.blocked_on_page);
        let _ = writeln!(out, "---");
        for node in &self.nodes {
            if interactive_only && !node.interactive && !node.human_gate {
                continue;
            }
            let _ = write!(out, "- {} \"{}\"", node.role, node.name);
            if let Some(lvl) = node.level {
                let _ = write!(out, " [level={lvl}]");
            }
            if let Some(ref r) = node.ref_id {
                let _ = write!(out, " [ref={r}]");
            }
            if node.sensitive {
                let _ = write!(out, " [sensitive]");
            }
            if node.human_gate {
                let _ = write!(out, " [HUMAN_GATE]");
            }
            if let Some(ref val) = node.value
                && !val.is_empty()
            {
                if node.sensitive {
                    let _ = write!(out, " value=\"[REDACTED]\"");
                } else {
                    let _ = write!(out, " value=\"{val}\"");
                }
            }
            out.push('\n');
        }
        out
    }

    pub fn to_json(&self) -> String {
        let items: Vec<String> = self
            .nodes
            .iter()
            .map(|n| {
                let ref_json = match &n.ref_id {
                    Some(r) => format!("\"{}\"", json_escape(r)),
                    None => "null".to_string(),
                };
                let val_json = match &n.value {
                    Some(_) if n.sensitive => "\"[REDACTED]\"".to_string(),
                    Some(v) => format!("\"{}\"", json_escape(v)),
                    None => "null".to_string(),
                };
                format!(
                    "{{\"ref\":{ref_json},\"role\":\"{}\",\"name\":\"{}\",\"selector\":\"{}\",\"value\":{val_json},\"interactive\":{},\"sensitive\":{},\"humanGate\":{}}}",
                    json_escape(&n.role),
                    json_escape(&n.name),
                    json_escape(&n.selector),
                    n.interactive,
                    n.sensitive,
                    n.human_gate
                )
            })
            .collect();
        format!(
            "{{\"url\":\"{}\",\"title\":\"{}\",\"blockedOnPage\":{},\"nodes\":[{}]}}",
            json_escape(&self.url),
            json_escape(&self.title),
            self.blocked_on_page,
            items.join(",")
        )
    }

    pub fn find_by_ref(&self, raw_ref: &str) -> Option<&A11yNode> {
        let needle = raw_ref.trim().trim_start_matches('@');
        self.nodes
            .iter()
            .find(|n| n.ref_id.as_deref() == Some(needle))
    }
}

/// Detect whether a semantic label/selector marks a secret field (never exposed to AI).
pub fn is_sensitive_label(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const KEYS: &[&str] = &[
        "password", "passcode", "otp", "2fa", "mfa", "cvv", "cvc", "card number",
        "credit card", "debit card", "upi pin", "pin code", "secret", "api key", "token",
    ];
    KEYS.iter().any(|k| lower.contains(k))
}

/// Detect whether a label/selector represents a human-only gate (CAPTCHA / payment confirmation).
pub fn is_human_gate_label(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const GATES: &[&str] = &[
        "captcha", "recaptcha", "hcaptcha", "turnstile", "verify you are human",
        "i am not a robot", "proof of work", "pay now", "confirm payment", "authorize payment",
        "place order", "complete purchase", "enter otp", "one-time password",
    ];
    GATES.iter().any(|g| lower.contains(g))
}

/// Build a semantic snapshot for the currently active tab inside `PlutoEngine`.
/// When attached to a live WebView (desktop/Android), real DOM nodes are supplied via
/// `from_external_nodes`; otherwise built-in Pluto pages emit accurate native nodes.
pub fn snapshot_active_tab(engine: &PlutoEngine) -> PageSnapshot {
    let tab = engine
        .tabs
        .iter()
        .find(|t| t.id == engine.active_tab_id)
        .or_else(|| engine.tabs.first());
    let (url, title, blocked) = match tab {
        Some(t) => (t.url.clone(), t.title.clone(), t.blocked_count),
        None => ("pluto://newtab".to_string(), "New Tab".to_string(), 0),
    };

    let mut nodes = Vec::new();
    let mut ref_idx = 1usize;

    match url.as_str() {
        "pluto://newtab" => {
            push_heading(&mut nodes, "Pluto", "h1", 1);
            push_ref(&mut nodes, &mut ref_idx, "textbox", "Search privately or enter a URL", "#omnibox-input", None);
            push_ref(&mut nodes, &mut ref_idx, "button", "Go", "#btn-ntp-go", None);
            for b in &engine.bookmarks {
                push_ref(&mut nodes, &mut ref_idx, "link", &b.title, &format!("a[href=\"{}\"]", b.url), Some(b.url.clone()));
            }
            push_ref(&mut nodes, &mut ref_idx, "button", "Shields & Protection", "#btn-view-protection", None);
            push_ref(&mut nodes, &mut ref_idx, "button", "Password Vault", "#btn-view-vault", None);
            push_ref(&mut nodes, &mut ref_idx, "button", "Teach & AI", "#btn-view-agent", None);
            push_ref(&mut nodes, &mut ref_idx, "button", "Settings", "#btn-view-settings", None);
        }
        "pluto://passwords" => {
            push_heading(&mut nodes, "Pluto Password Vault", "h2", 2);
            push_ref(&mut nodes, &mut ref_idx, "textbox", "Master password", "#vault-master-input", None);
            push_ref(&mut nodes, &mut ref_idx, "button", "Unlock Vault", "#btn-vault-unlock", None);
        }
        "pluto://settings" => {
            push_heading(&mut nodes, "Settings", "h2", 2);
            push_ref(&mut nodes, &mut ref_idx, "button", "Dark Glass", "[data-mode=\"dark\"]", None);
            push_ref(&mut nodes, &mut ref_idx, "button", "Light Glass", "[data-mode=\"light\"]", None);
            push_ref(&mut nodes, &mut ref_idx, "button", "OLED Black", "[data-mode=\"black\"]", None);
            push_ref(&mut nodes, &mut ref_idx, "combobox", "Default Search Engine", "#opt-search", Some(engine.settings.search_engine.as_str().to_string()));
        }
        other => {
            push_heading(&mut nodes, &title, "title", 1);
            push_ref(&mut nodes, &mut ref_idx, "textbox", "Address and search bar", "#omnibox-input", Some(other.to_string()));
            push_ref(&mut nodes, &mut ref_idx, "button", "Navigate Back", "#btn-back", None);
            push_ref(&mut nodes, &mut ref_idx, "button", "Shields Status", "#btn-view-protection", None);
            if is_human_gate_label(other) {
                push_ref(&mut nodes, &mut ref_idx, "region", "Human verification or checkout checkpoint", "[data-human-gate]", None);
            }
        }
    }

    PageSnapshot {
        url,
        title,
        nodes,
        blocked_on_page: blocked,
    }
}

fn push_heading(nodes: &mut Vec<A11yNode>, name: &str, selector: &str, level: u8) {
    nodes.push(A11yNode {
        ref_id: None,
        role: "heading".to_string(),
        name: name.to_string(),
        value: None,
        selector: selector.to_string(),
        interactive: false,
        sensitive: false,
        human_gate: false,
        level: Some(level),
    });
}

fn push_ref(
    nodes: &mut Vec<A11yNode>,
    ref_idx: &mut usize,
    role: &str,
    name: &str,
    selector: &str,
    value: Option<String>,
) {
    let sensitive = is_sensitive_label(name) || is_sensitive_label(selector);
    let human_gate = is_human_gate_label(name) || is_human_gate_label(selector);
    nodes.push(A11yNode {
        ref_id: Some(format!("e{}", *ref_idx)),
        role: role.to_string(),
        name: name.to_string(),
        value,
        selector: selector.to_string(),
        interactive: true,
        sensitive,
        human_gate,
        level: None,
    });
    *ref_idx += 1;
}
