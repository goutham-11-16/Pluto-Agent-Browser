//! Model Context Protocol (MCP) JSON-RPC 2.0 server (`microsoft/playwright-mcp` style)
//! exposing Pluto's Rust core, `@eN` accessibility snapshots, Shields, and Teach workflows
//! over stdio to Claude, Cursor, Antigravity, VS Code, or any MCP-compatible AI agent.

use pluto_core::{PlutoEngine, ResourceType, json_escape, pluto_protection};

use crate::snapshot::{is_human_gate_label, snapshot_active_tab};
use crate::workflow::{FlowStep, StepKind, TeachRecorder, Workflow, run_workflow};
use std::collections::BTreeMap;

/// Live MCP + Teach session wrapping a shared `PlutoEngine`.
pub struct AgentSession {
    pub recorder: TeachRecorder,
    pub saved_flows: Vec<Workflow>,
    pub agent_active: bool,
}

impl Default for AgentSession {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentSession {
    pub fn new() -> Self {
        // Seed one clean example workflow demonstrating Teach Mode + human handoff.
        let mut demo = Workflow::new("Train Search (Human Handoff Demo)", "https://www.irctc.co.in");
        demo.description = "Automates repetitive search & passenger setup, then pauses cleanly for human login, CAPTCHA, OTP, and payment.".to_string();
        demo.allowed_domains = vec!["irctc.co.in".to_string(), "search.brave.com".to_string()];
        demo.steps = vec![
            FlowStep {
                kind: StepKind::Navigate,
                target: "https://search.brave.com/search?q={{query}}".to_string(),
                value: None,
                label: "Open search page".to_string(),
                sensitive: false,
                pause_reason: None,
                wait_ms: 150,
            },
            FlowStep {
                kind: StepKind::Type,
                target: "#from-station".to_string(),
                value: Some("{{from_station}}".to_string()),
                label: "Departure station".to_string(),
                sensitive: false,
                pause_reason: None,
                wait_ms: 80,
            },
            FlowStep {
                kind: StepKind::PauseForHuman,
                target: "human".to_string(),
                value: None,
                label: "Complete CAPTCHA / OTP / Payment manually".to_string(),
                sensitive: false,
                pause_reason: Some("captcha_otp_payment".to_string()),
                wait_ms: 0,
            },
        ];
        Self {
            recorder: TeachRecorder::default(),
            saved_flows: vec![demo],
            agent_active: false,
        }
    }
}

/// Handle a single JSON-RPC 2.0 line for MCP over stdio.
pub fn handle_mcp_line(line: &str, engine: &mut PlutoEngine, session: &mut AgentSession) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let id = extract_json_id(trimmed);
    let method = extract_json_str(trimmed, "method").unwrap_or_default();

    // Notifications require no reply.
    if method.starts_with("notifications/") {
        return None;
    }

    let reply_body = match method.as_str() {
        "initialize" => {
            "{\"protocolVersion\":\"2024-11-05\",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":\"pluto-ai\",\"version\":\"2.0.0\"}}".to_string()
        }
        "ping" => "{}".to_string(),
        "tools/list" => tools_list_json(),
        "tools/call" => {
            let tool = extract_json_str(trimmed, "name").unwrap_or_default();
            let text = call_tool(&tool, trimmed, engine, session);
            format!(
                "{{\"content\":[{{\"type\":\"text\",\"text\":\"{}\"}}]}}",
                json_escape(&text)
            )
        }
        _ => {
            return Some(format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{{\"code\":-32601,\"message\":\"Method not found: {}\"}}}}",
                json_escape(&method)
            ));
        }
    };

    Some(format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{reply_body}}}"))
}

fn tools_list_json() -> String {
    r#"{"tools":[
{"name":"browser_navigate","description":"Navigate active tab to a URL (HTTPS-Only + tracking params stripped)","inputSchema":{"type":"object","properties":{"url":{"type":"string"}},"required":["url"]}},
{"name":"browser_navigate_back","description":"Go back in active tab history","inputSchema":{"type":"object","properties":{}}},
{"name":"browser_snapshot","description":"Return compact accessibility-tree snapshot with @e1/@e2 refs (agent-browser style, sensitive fields redacted)","inputSchema":{"type":"object","properties":{"interactiveOnly":{"type":"boolean"}}}},
{"name":"browser_click","description":"Click an element by @eN ref from latest snapshot (auto-pauses on CAPTCHA/payment human gates)","inputSchema":{"type":"object","properties":{"ref":{"type":"string"}},"required":["ref"]}},
{"name":"browser_type","description":"Type text into an element ref (redacts sensitive fields, pauses on CAPTCHA/OTP)","inputSchema":{"type":"object","properties":{"ref":{"type":"string"},"text":{"type":"string"}},"required":["ref","text"]}},
{"name":"browser_tabs","description":"List, open, or close browser tabs","inputSchema":{"type":"object","properties":{"action":{"type":"string"},"url":{"type":"string"},"id":{"type":"integer"}}}},
{"name":"browser_shields_stats","description":"Return Brave Core-compatible ad & tracker blocking telemetry","inputSchema":{"type":"object","properties":{}}},
{"name":"browser_inspect_url","description":"Run URL through Shields + HTTPS-Only + phishing/homograph checks","inputSchema":{"type":"object","properties":{"url":{"type":"string"}},"required":["url"]}},
{"name":"pluto_teach_start","description":"Start Teach/Learn Mode recording user workflow steps into a secret-safe .pluto-flow.json","inputSchema":{"type":"object","properties":{"name":{"type":"string"},"startUrl":{"type":"string"}}}},
{"name":"pluto_teach_stop","description":"Stop Teach Mode and save the recorded workflow","inputSchema":{"type":"object","properties":{}}},
{"name":"pluto_flow_run","description":"Replay a taught workflow deterministically and pause cleanly at CAPTCHA/OTP/payment checkpoints","inputSchema":{"type":"object","properties":{"index":{"type":"integer"}}}},
{"name":"browser_close","description":"Close the active Pluto AI session","inputSchema":{"type":"object","properties":{}}}
]}"#.to_string()
}

fn call_tool(name: &str, raw_req: &str, engine: &mut PlutoEngine, session: &mut AgentSession) -> String {
    session.agent_active = name != "browser_close";
    match name {
        "browser_navigate" => {
            let url = extract_json_str(raw_req, "url").unwrap_or_else(|| "pluto://newtab".to_string());
            let insp = engine.navigate_tab(engine.active_tab_id, &url);
            format!(
                "Navigated to {} (upgraded_https={}, stripped_params={}, threat={:?})",
                insp.sanitized_url, insp.upgraded_https, insp.stripped_params, insp.threat
            )
        }
        "browser_navigate_back" => {
            if let Some(tab) = engine.tabs.iter_mut().find(|t| t.id == engine.active_tab_id)
                && let Some(prev) = tab.back_stack.pop()
            {
                tab.forward_stack.push(tab.url.clone());
                tab.url = prev.clone();
                format!("Back -> {prev}")
            } else {
                "No previous history entry".to_string()
            }
        }
        "browser_snapshot" => {
            let interactive_only = raw_req.contains("\"interactiveOnly\":true") || raw_req.contains("\"interactiveOnly\": true");
            snapshot_active_tab(engine).to_compact_text(interactive_only)
        }
        "browser_click" => {
            let r = extract_json_str(raw_req, "ref").unwrap_or_default();
            let snap = snapshot_active_tab(engine);
            let Some(node) = snap.find_by_ref(&r) else {
                return format!("Element ref '{r}' not found in current snapshot. Call browser_snapshot first.");
            };
            if node.human_gate || is_human_gate_label(&node.name) {
                return format!("PAUSED_FOR_HUMAN: '{}' requires manual user completion (CAPTCHA/OTP/payment). Pluto never bypasses human checks.", node.name);
            }
            match node.selector.as_str() {
                "#btn-view-protection" => {
                    engine.navigate_tab(engine.active_tab_id, "pluto://protection");
                    "Opened Pluto Shields & Protection".to_string()
                }
                "#btn-view-vault" => {
                    engine.navigate_tab(engine.active_tab_id, "pluto://passwords");
                    "Opened Pluto Password Vault (locked for AI safety)".to_string()
                }
                "#btn-view-settings" => {
                    engine.navigate_tab(engine.active_tab_id, "pluto://settings");
                    "Opened Pluto Settings".to_string()
                }
                _ => {
                    if let Some(ref href) = node.value
                        && href.starts_with("http")
                    {
                        let insp = engine.navigate_tab(engine.active_tab_id, href);
                        return format!("Clicked '{}' -> {}", node.name, insp.sanitized_url);
                    }
                    format!("Clicked {} '{}' ({})", node.role, node.name, node.selector)
                }
            }
        }
        "browser_type" => {
            let r = extract_json_str(raw_req, "ref").unwrap_or_default();
            let text = extract_json_str(raw_req, "text").unwrap_or_default();
            let snap = snapshot_active_tab(engine);
            let Some(node) = snap.find_by_ref(&r) else {
                return format!("Element ref '{r}' not found.");
            };
            if node.sensitive || node.human_gate {
                return format!("PAUSED_FOR_HUMAN: refusing to fill sensitive/gated field '{}'. Ask the human to enter it directly.", node.name);
            }
            if node.selector == "#omnibox-input" {
                let insp = engine.navigate_tab(engine.active_tab_id, &text);
                return format!("Entered query in omnibox -> {}", insp.sanitized_url);
            }
            format!("Typed into {} '{}' ({} chars)", node.role, node.name, text.len())
        }
        "browser_tabs" => {
            let action = extract_json_str(raw_req, "action").unwrap_or_else(|| "list".to_string());
            match action.as_str() {
                "open" => {
                    let u = extract_json_str(raw_req, "url").unwrap_or_else(|| "pluto://newtab".to_string());
                    let id = engine.open_tab(&u, false);
                    format!("Opened tab {id}")
                }
                _ => engine
                    .tabs
                    .iter()
                    .map(|t| format!("{}[{}] {} — {}", if t.id == engine.active_tab_id { "*" } else { " " }, t.id, t.title, t.url))
                    .collect::<Vec<_>>()
                    .join("\n"),
            }
        }
        "browser_shields_stats" => engine.shields.stats.to_json(),
        "browser_inspect_url" => {
            let url = extract_json_str(raw_req, "url").unwrap_or_default();
            let shield = engine.shields.check_network_request(&url, "https://example.com", ResourceType::Script);
            let prot = pluto_protection::inspect_url(&url, engine.settings.protection);
            format!(
                "{{\"blocked\":{},\"category\":\"{}\",\"sanitizedUrl\":\"{}\",\"upgradedHttps\":{},\"strippedParams\":{},\"threat\":\"{:?}\"}}",
                shield.matched,
                shield.category,
                json_escape(&prot.sanitized_url),
                prot.upgraded_https,
                prot.stripped_params,
                prot.threat
            )
        }
        "pluto_teach_start" => {
            let wf_name = extract_json_str(raw_req, "name").unwrap_or_else(|| "Taught Workflow".to_string());
            let start = extract_json_str(raw_req, "startUrl").unwrap_or_else(|| "pluto://newtab".to_string());
            session.recorder.start(&wf_name, &start, Vec::new());
            format!("Teach Mode started for '{wf_name}'. Sensitive inputs & CAPTCHA/OTP/payment steps automatically pause for human handoff.")
        }
        "pluto_teach_stop" => match session.recorder.stop() {
            Some(wf) => {
                let json = wf.to_json();
                session.saved_flows.push(wf);
                json
            }
            None => "Teach Mode was not active.".to_string(),
        },
        "pluto_flow_run" => {
            let idx = extract_json_num(raw_req, "index").unwrap_or(0) as usize;
            let Some(wf) = session.saved_flows.get(idx).cloned() else {
                return "Workflow index not found.".to_string();
            };
            let mut vars = BTreeMap::new();
            vars.insert("query".to_string(), "rust browser".to_string());
            vars.insert("from_station".to_string(), "HYB".to_string());
            run_workflow(engine, &wf, &vars, 0).to_json()
        }
        "browser_close" => "Pluto AI session closed cleanly.".to_string(),
        other => format!("Unknown tool: {other}"),
    }
}

fn extract_json_id(src: &str) -> String {
    if let Some(pos) = src.find("\"id\"") {
        let rest = src[pos + 4..].trim_start().trim_start_matches(':').trim_start();
        if let Some(after_q) = rest.strip_prefix('"') {
            if let Some(end) = after_q.find('"') {
                return format!("\"{}\"", &after_q[..end]);
            }
        } else {
            let num: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
            if !num.is_empty() {
                return num;
            }
        }
    }
    "null".to_string()
}

fn extract_json_str(src: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let pos = src.find(&needle)?;
    let rest = src[pos + needle.len()..].trim_start().strip_prefix(':')?.trim_start();
    let after_q = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = after_q.chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            return Some(out);
        }
        if c == '\\' {
            match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => out.push(other),
            }
        } else {
            out.push(c);
        }
    }
    None
}

fn extract_json_num(src: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let pos = src.find(&needle)?;
    let rest = src[pos + needle.len()..].trim_start().strip_prefix(':')?.trim_start();
    let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    num.parse().ok()
}
