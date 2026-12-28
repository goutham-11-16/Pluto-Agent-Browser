//! Model Context Protocol (MCP) JSON-RPC 2.0 server (`microsoft/playwright-mcp` style)
//! exposing Pluto's Rust core, real HTML `@eN` snapshots, Chrome tab/nav/history/bookmarks,
//! Shields, and Teach workflows over stdio to Claude, Cursor, Antigravity, or VS Code.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use pluto_core::{PlutoEngine, ResourceType, json_escape, pluto_protection};
use pluto_map::{
    InternetMap, ScanMode, SearchQuery, SourceKind, generate_public_web_corpus, generate_wave_delta,
};

use crate::html_parser::parse_html_snapshot;
use crate::snapshot::{PageSnapshot, is_human_gate_label, snapshot_active_tab};
use crate::workflow::{FlowStep, StepKind, TeachRecorder, Workflow, run_workflow};

/// Live MCP + Teach + Internet Map session wrapping a shared `PlutoEngine`.
pub struct AgentSession {
    pub recorder: TeachRecorder,
    pub saved_flows: Vec<Workflow>,
    pub loaded_html: BTreeMap<u64, String>,
    pub agent_active: bool,
    pub map_dir: Option<PathBuf>,
    pub internet_map: Option<InternetMap>,
}

impl Default for AgentSession {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentSession {
    pub fn new() -> Self {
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
            loaded_html: BTreeMap::new(),
            agent_active: false,
            map_dir: Some(InternetMap::default_dir()),
            internet_map: None,
        }
    }

    /// Lazily open the versioned fast-memory Internet Map (avoids disk I/O during normal boot).
    pub fn ensure_map(&mut self) -> Result<&mut InternetMap, String> {
        if self.internet_map.is_none() {
            let map = InternetMap::open(self.map_dir.clone(), ScanMode::IncrementalLsm)
                .map_err(|e| format!("Failed to open Internet Map: {e}"))?;
            self.internet_map = Some(map);
        }
        Ok(self.internet_map.as_mut().expect("map initialized"))
    }

    /// Snapshot the active tab using parsed real HTML when loaded, else built-in Pluto nodes.
    pub fn snapshot_for_active(&self, engine: &PlutoEngine) -> PageSnapshot {
        if let Some(tab) = engine.tabs.iter().find(|t| t.id == engine.active_tab_id)
            && let Some(html) = self.loaded_html.get(&tab.id)
        {
            return parse_html_snapshot(&tab.url, html, tab.blocked_count);
        }
        snapshot_active_tab(engine)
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
            let args_slice = trimmed
                .find("\"arguments\"")
                .map(|p| &trimmed[p..])
                .unwrap_or(trimmed);
            let text = call_tool(&tool, args_slice, engine, session);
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
{"name":"browser_navigate_forward","description":"Go forward in active tab history","inputSchema":{"type":"object","properties":{}}},
{"name":"browser_reload","description":"Reload active tab","inputSchema":{"type":"object","properties":{}}},
{"name":"browser_snapshot","description":"Return compact accessibility-tree snapshot with @e1/@e2 refs (agent-browser style, sensitive fields redacted)","inputSchema":{"type":"object","properties":{"interactiveOnly":{"type":"boolean"}}}},
{"name":"browser_load_html","description":"Parse real HTML into active tab @eN accessibility tree","inputSchema":{"type":"object","properties":{"url":{"type":"string"},"html":{"type":"string"}},"required":["html"]}},
{"name":"browser_click","description":"Click an element by @eN ref from latest snapshot (auto-pauses on CAPTCHA/payment human gates)","inputSchema":{"type":"object","properties":{"ref":{"type":"string"}},"required":["ref"]}},
{"name":"browser_type","description":"Type text into an element ref (redacts sensitive fields, pauses on CAPTCHA/OTP)","inputSchema":{"type":"object","properties":{"ref":{"type":"string"},"text":{"type":"string"}},"required":["ref","text"]}},
{"name":"browser_tabs","description":"Manage tabs: list, open, switch, close, reopen, or pin","inputSchema":{"type":"object","properties":{"action":{"type":"string"},"url":{"type":"string"},"id":{"type":"integer"}}}},
{"name":"browser_bookmarks","description":"List or toggle bookmark for current or specified URL","inputSchema":{"type":"object","properties":{"action":{"type":"string"},"title":{"type":"string"},"url":{"type":"string"}}}},
{"name":"browser_history","description":"List or clear browsing history","inputSchema":{"type":"object","properties":{"action":{"type":"string"}}}},
{"name":"browser_shields_stats","description":"Return Brave Core-compatible ad & tracker blocking telemetry","inputSchema":{"type":"object","properties":{}}},
{"name":"browser_inspect_url","description":"Run URL through Shields + HTTPS-Only + phishing/homograph checks","inputSchema":{"type":"object","properties":{"url":{"type":"string"}},"required":["url"]}},
{"name":"pluto_teach_start","description":"Start Teach/Learn Mode recording user workflow steps into a secret-safe .pluto-flow.json","inputSchema":{"type":"object","properties":{"name":{"type":"string"},"startUrl":{"type":"string"}}}},
{"name":"pluto_teach_stop","description":"Stop Teach Mode and save the recorded workflow","inputSchema":{"type":"object","properties":{}}},
{"name":"pluto_flow_run","description":"Replay a taught workflow deterministically and pause cleanly at CAPTCHA/OTP/payment checkpoints","inputSchema":{"type":"object","properties":{"index":{"type":"integer"}}}},
{"name":"pluto_map_scan","description":"Scan a public-record file (Reddit JSON/NDJSON/CDX/RSS/Sitemap) or synthetic benchmark wave into the versioned fast-memory Internet Map and commit an immutable version","inputSchema":{"type":"object","properties":{"file":{"type":"string"},"records":{"type":"integer"},"mode":{"type":"string"},"label":{"type":"string"}}}},
{"name":"pluto_map_search","description":"Search the fast-memory Internet Map (CSR inverted index) with Reddit/StackOverflow/GitHub best-code ranking","inputSchema":{"type":"object","properties":{"query":{"type":"string"},"source":{"type":"string"},"codeOnly":{"type":"boolean"},"limit":{"type":"integer"}},"required":["query"]}},
{"name":"pluto_map_versions","description":"List all committed immutable Internet Map versions with delta counts and Merkle hashes","inputSchema":{"type":"object","properties":{}}},
{"name":"pluto_map_diff","description":"Diff two committed Internet Map versions (added/updated/unchanged)","inputSchema":{"type":"object","properties":{"from":{"type":"integer"},"to":{"type":"integer"}},"required":["from","to"]}},
{"name":"pluto_map_stats","description":"Return Internet Map memory footprint, tokens, postings, and Reddit/GitHub/StackOverflow/code counts","inputSchema":{"type":"object","properties":{}}},
{"name":"browser_close","description":"Close the active Pluto AI session","inputSchema":{"type":"object","properties":{}}}
]}"#.to_string()
}

fn call_tool(name: &str, raw_req: &str, engine: &mut PlutoEngine, session: &mut AgentSession) -> String {
    session.agent_active = name != "browser_close";
    match name {
        "browser_navigate" => {
            let url = extract_json_str(raw_req, "url").unwrap_or_else(|| "pluto://newtab".to_string());
            session.loaded_html.remove(&engine.active_tab_id);
            let insp = engine.navigate_tab(engine.active_tab_id, &url);
            let _ = engine.save_session();
            format!(
                "Navigated to {} (upgraded_https={}, stripped_params={}, threat={:?})",
                insp.sanitized_url, insp.upgraded_https, insp.stripped_params, insp.threat
            )
        }
        "browser_navigate_back" => match engine.back_tab(engine.active_tab_id) {
            Some(prev) => {
                session.loaded_html.remove(&engine.active_tab_id);
                let _ = engine.save_session();
                format!("Back -> {prev}")
            }
            None => "No previous history entry".to_string(),
        },
        "browser_navigate_forward" => match engine.forward_tab(engine.active_tab_id) {
            Some(next) => {
                session.loaded_html.remove(&engine.active_tab_id);
                let _ = engine.save_session();
                format!("Forward -> {next}")
            }
            None => "No forward history entry".to_string(),
        },
        "browser_reload" => match engine.reload_tab(engine.active_tab_id) {
            Some(url) => format!("Reloaded {url}"),
            None => "No active tab".to_string(),
        },
        "browser_load_html" => {
            let html = extract_json_str(raw_req, "html").unwrap_or_default();
            let url = extract_json_str(raw_req, "url").unwrap_or_else(|| {
                engine
                    .tabs
                    .iter()
                    .find(|t| t.id == engine.active_tab_id)
                    .map(|t| t.url.clone())
                    .unwrap_or_else(|| "https://example.com".to_string())
            });
            engine.navigate_tab(engine.active_tab_id, &url);
            let snap = parse_html_snapshot(&url, &html, 0);
            if !snap.title.is_empty()
                && let Some(t) = engine.tabs.iter_mut().find(|t| t.id == engine.active_tab_id)
            {
                t.title = snap.title.clone();
            }
            session.loaded_html.insert(engine.active_tab_id, html);
            let _ = engine.save_session();
            snap.to_compact_text(true)
        }
        "browser_snapshot" => {
            let interactive_only = raw_req.contains("\"interactiveOnly\":true") || raw_req.contains("\"interactiveOnly\": true");
            session.snapshot_for_active(engine).to_compact_text(interactive_only)
        }
        "browser_click" => {
            let r = extract_json_str(raw_req, "ref").unwrap_or_default();
            let snap = session.snapshot_for_active(engine);
            let Some(node) = snap.find_by_ref(&r) else {
                return format!("Element ref '{r}' not found in current snapshot. Call browser_snapshot first.");
            };
            if node.human_gate || is_human_gate_label(&node.name) {
                return format!("PAUSED_FOR_HUMAN: '{}' requires manual user completion (CAPTCHA/OTP/payment). Pluto never bypasses human checks.", node.name);
            }
            if node.role == "textbox" || node.role == "combobox" {
                return format!("Focused {} '{}' ({}). Use browser_type to enter text.", node.role, node.name, node.selector);
            }
            match node.selector.as_str() {
                "#btn-view-protection" => {
                    engine.navigate_tab(engine.active_tab_id, "pluto://protection");
                    let _ = engine.save_session();
                    "Opened Pluto Shields & Protection".to_string()
                }
                "#btn-view-vault" => {
                    engine.navigate_tab(engine.active_tab_id, "pluto://passwords");
                    let _ = engine.save_session();
                    "Opened Pluto Password Vault (locked for AI safety)".to_string()
                }
                "#btn-view-settings" => {
                    engine.navigate_tab(engine.active_tab_id, "pluto://settings");
                    let _ = engine.save_session();
                    "Opened Pluto Settings".to_string()
                }
                "#btn-back" => match engine.back_tab(engine.active_tab_id) {
                    Some(prev) => {
                        let _ = engine.save_session();
                        format!("Back -> {prev}")
                    }
                    None => "No previous history entry".to_string(),
                },
                _ => {
                    if let Some(ref href) = node.value
                        && (href.starts_with("http") || href.starts_with("pluto://"))
                    {
                        session.loaded_html.remove(&engine.active_tab_id);
                        let insp = engine.navigate_tab(engine.active_tab_id, href);
                        let _ = engine.save_session();
                        return format!("Clicked '{}' -> {}", node.name, insp.sanitized_url);
                    }
                    format!("Clicked {} '{}' ({})", node.role, node.name, node.selector)
                }
            }
        }
        "browser_type" => {
            let r = extract_json_str(raw_req, "ref").unwrap_or_default();
            let text = extract_json_str(raw_req, "text").unwrap_or_default();
            let snap = session.snapshot_for_active(engine);
            let Some(node) = snap.find_by_ref(&r) else {
                return format!("Element ref '{r}' not found.");
            };
            if node.sensitive || node.human_gate {
                return format!("PAUSED_FOR_HUMAN: refusing to fill sensitive/gated field '{}'. Ask the human to enter it directly.", node.name);
            }
            if node.selector == "#omnibox-input" {
                session.loaded_html.remove(&engine.active_tab_id);
                let insp = engine.navigate_tab(engine.active_tab_id, &text);
                let _ = engine.save_session();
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
                    let _ = engine.save_session();
                    format!("Opened tab {id}")
                }
                "switch" => {
                    let id = extract_json_num(raw_req, "id").unwrap_or(engine.active_tab_id);
                    if engine.switch_tab(id) {
                        let _ = engine.save_session();
                        format!("Switched to tab {id}")
                    } else {
                        format!("Tab {id} not found")
                    }
                }
                "close" => {
                    let id = extract_json_num(raw_req, "id").unwrap_or(engine.active_tab_id);
                    if engine.close_tab(id) {
                        session.loaded_html.remove(&id);
                        let _ = engine.save_session();
                        format!("Closed tab {id}")
                    } else {
                        format!("Cannot close tab {id} (last tab or not found)")
                    }
                }
                "reopen" => match engine.reopen_closed_tab() {
                    Some(id) => {
                        let _ = engine.save_session();
                        format!("Reopened closed tab as {id}")
                    }
                    None => "No recently closed tabs".to_string(),
                },
                "pin" => {
                    let id = extract_json_num(raw_req, "id").unwrap_or(engine.active_tab_id);
                    if engine.toggle_pin_tab(id) {
                        let _ = engine.save_session();
                        format!("Toggled pin on tab {id}")
                    } else {
                        format!("Tab {id} not found")
                    }
                }
                _ => engine
                    .tabs
                    .iter()
                    .map(|t| {
                        format!(
                            "{}[{}]{} {} — {}",
                            if t.id == engine.active_tab_id { "*" } else { " " },
                            t.id,
                            if t.pinned { " [pin]" } else { "" },
                            t.title,
                            t.url
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            }
        }
        "browser_bookmarks" => {
            let action = extract_json_str(raw_req, "action").unwrap_or_else(|| "list".to_string());
            if action == "toggle" {
                let active_url = engine
                    .tabs
                    .iter()
                    .find(|t| t.id == engine.active_tab_id)
                    .map(|t| (t.title.clone(), t.url.clone()))
                    .unwrap_or_default();
                let url = extract_json_str(raw_req, "url").unwrap_or(active_url.1);
                let title = extract_json_str(raw_req, "title").unwrap_or(active_url.0);
                let added = engine.toggle_bookmark(&title, &url);
                let _ = engine.save_session();
                return if added {
                    format!("Bookmarked {url}")
                } else {
                    format!("Removed bookmark {url}")
                };
            }
            engine
                .bookmarks
                .iter()
                .map(|b| format!("- {} ({})", b.title, b.url))
                .collect::<Vec<_>>()
                .join("\n")
        }
        "browser_history" => {
            let action = extract_json_str(raw_req, "action").unwrap_or_else(|| "list".to_string());
            if action == "clear" {
                engine.clear_history();
                let _ = engine.save_session();
                return "History cleared".to_string();
            }
            if engine.history.is_empty() {
                return "History is empty".to_string();
            }
            engine
                .history
                .iter()
                .rev()
                .take(25)
                .map(|h| format!("- {} — {}", h.title, h.url))
                .collect::<Vec<_>>()
                .join("\n")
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
        "pluto_map_scan" => {
            let mode = extract_json_str(raw_req, "mode")
                .map(|s| ScanMode::parse(&s))
                .unwrap_or(ScanMode::IncrementalLsm);
            let label = extract_json_str(raw_req, "label").unwrap_or_else(|| "mcp-scan".to_string());
            let file = extract_json_str(raw_req, "file");
            let count = extract_json_num(raw_req, "records").unwrap_or(5_000).clamp(1, 500_000) as usize;
            let map = match session.ensure_map() {
                Ok(m) => m,
                Err(e) => return e,
            };
            if map.mode != mode {
                map.set_mode(mode);
            }
            let result = if let Some(path) = file {
                map.ingest_file(Path::new(&path), Some(&label))
            } else {
                let incoming = if map.records.is_empty() {
                    generate_public_web_corpus(count, 42)
                } else {
                    generate_wave_delta(
                        &map.records,
                        count,
                        (count / 10).min(map.records.len()),
                        map.current_version + 1,
                    )
                };
                map.scan_and_commit(incoming, label)
            };
            match result {
                Ok(report) => report.to_json(),
                Err(e) => format!("Map scan failed: {e}"),
            }
        }
        "pluto_map_search" => {
            let raw_q = extract_json_str(raw_req, "query").unwrap_or_default();
            let src_opt = extract_json_str(raw_req, "source")
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
                .map(|s| SourceKind::parse(&s));
            let code_only = raw_req.contains("\"codeOnly\":true") || raw_req.contains("\"codeOnly\": true");
            let limit = extract_json_num(raw_req, "limit").unwrap_or(8).clamp(1, 50) as usize;
            let map = match session.ensure_map() {
                Ok(m) => m,
                Err(e) => return e,
            };
            let mut q = SearchQuery::parse(&raw_q, limit);
            if src_opt.is_some() {
                q.source = src_opt;
            }
            if code_only {
                q.code_only = true;
            }
            let t0 = std::time::Instant::now();
            let hits = map.search(&q);
            let us = t0.elapsed().as_secs_f64() * 1_000_000.0;
            let items: Vec<String> = hits
                .iter()
                .map(|h| {
                    format!(
                        "{{\"source\":\"{}\",\"score\":{},\"hasCode\":{},\"title\":\"{}\",\"url\":\"{}\",\"relevance\":{:.2}}}",
                        h.source.as_str(),
                        h.score,
                        h.has_code,
                        json_escape(&h.title),
                        json_escape(&h.url),
                        h.relevance
                    )
                })
                .collect();
            format!(
                "{{\"version\":{},\"queryUs\":{:.1},\"totalRecords\":{},\"hits\":[{}]}}",
                map.current_version,
                us,
                map.records.len(),
                items.join(",")
            )
        }
        "pluto_map_versions" => {
            let map = match session.ensure_map() {
                Ok(m) => m,
                Err(e) => return e,
            };
            let list: Vec<String> = map.store.versions().iter().map(|v| v.to_json()).collect();
            format!("{{\"versions\":[{}]}}", list.join(","))
        }
        "pluto_map_diff" => {
            let from_v = extract_json_num(raw_req, "from").unwrap_or(1);
            let to_v = extract_json_num(raw_req, "to").unwrap_or(2);
            let map = match session.ensure_map() {
                Ok(m) => m,
                Err(e) => return e,
            };
            match map.store.diff_versions(from_v, to_v) {
                Ok(d) => d.to_json(),
                Err(e) => format!("Diff failed: {e}"),
            }
        }
        "pluto_map_stats" => {
            let map = match session.ensure_map() {
                Ok(m) => m,
                Err(e) => return e,
            };
            map.stats_json()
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
                'r' => out.push('\r'),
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
