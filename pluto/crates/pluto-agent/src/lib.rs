//! Pluto Agent — Unified Dual-Mode Human + AI Engine.
//!
//! Combines the strongest open patterns from:
//! - `vercel-labs/agent-browser`: compact `@e1`/`@e2` accessibility-tree snapshots
//! - `microsoft/playwright-mcp`: MCP JSON-RPC 2.0 stdio tool interface
//! - `browser-use/browser-use`: `ActionResult`, domain allowlists, secret redaction & step caps
//!
//! Plus **Teach / Learn Mode** (`.pluto-flow.json`) where humans demonstrate repeatable workflows
//! once and Pluto replays them fast while pausing cleanly at login, OTP, CAPTCHA, or payment steps.

pub mod html_parser;
pub mod mcp;
pub mod snapshot;
pub mod workflow;

pub use html_parser::{extract_readable_text, parse_html_snapshot};
pub use mcp::{AgentSession, handle_mcp_line};
pub use pluto_map;
pub use snapshot::{A11yNode, PageSnapshot, is_human_gate_label, is_sensitive_label, snapshot_active_tab};
pub use workflow::{ActionResult, FlowStep, RunReport, StepKind, TeachRecorder, Workflow, run_workflow};

#[cfg(test)]
mod tests {
    use super::*;
    use pluto_core::PlutoEngine;
    use std::collections::BTreeMap;

    #[test]
    fn snapshot_emits_compact_agent_browser_refs_and_redacts_secrets() {
        let mut engine = PlutoEngine::new(None);
        let snap = snapshot_active_tab(&engine);
        let text = snap.to_compact_text(true);
        assert!(text.contains("[ref=e1]"));
        assert!(text.contains("Search privately or enter a URL"));

        engine.navigate_tab(engine.active_tab_id, "pluto://passwords");
        let pw_snap = snapshot_active_tab(&engine);
        assert!(pw_snap.to_compact_text(true).contains("[sensitive]"));
    }

    #[test]
    fn teach_mode_masks_secrets_and_pauses_at_captcha_and_payment() {
        let mut rec = TeachRecorder::default();
        rec.start("Ticket Helper", "https://example.com", vec!["example.com".into()]);
        rec.record(FlowStep {
            kind: StepKind::Type,
            target: "#login-password".into(),
            value: Some("SuperSecret!123".into()),
            label: "Account Password".into(),
            sensitive: false,
            pause_reason: None,
            wait_ms: 50,
        })
        .unwrap();
        rec.record(FlowStep {
            kind: StepKind::Click,
            target: "#pay-btn".into(),
            value: None,
            label: "Pay Now".into(),
            sensitive: false,
            pause_reason: None,
            wait_ms: 50,
        })
        .unwrap();
        let wf = rec.stop().unwrap();
        let serialized = wf.to_json();
        assert!(!serialized.contains("SuperSecret!123"), "raw secret must never be stored");
        assert!(serialized.contains("pause_for_human"));

        let mut engine = PlutoEngine::new(None);
        let report = run_workflow(&mut engine, &wf, &BTreeMap::new(), 0);
        assert_eq!(report.status, "paused_for_human");
    }

    #[test]
    fn mcp_initialize_list_snapshot_and_human_gate() {
        let mut engine = PlutoEngine::new(None);
        let mut session = AgentSession::new();
        let init = handle_mcp_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#, &mut engine, &mut session).unwrap();
        assert!(init.contains("\"name\":\"pluto-ai\""));

        let tools = handle_mcp_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#, &mut engine, &mut session).unwrap();
        assert!(tools.contains("browser_snapshot"));
        assert!(tools.contains("pluto_teach_start"));

        let snap = handle_mcp_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"browser_snapshot","arguments":{"interactiveOnly":true}}}"#, &mut engine, &mut session).unwrap();
        assert!(snap.contains("ref=e1"));

        let nav = handle_mcp_line(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"browser_navigate","arguments":{"url":"http://example.com/?utm_source=test"}}}"#, &mut engine, &mut session).unwrap();
        assert!(nav.contains("https://example.com/"));

        let run = handle_mcp_line(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"pluto_flow_run","arguments":{"index":0}}}"#, &mut engine, &mut session).unwrap();
        assert!(run.contains("paused_for_human"));
        assert!(run.contains("q=rust+browser"));
    }

    #[test]
    fn html_parser_and_mcp_dogfood_regressions() {
        let html = r#"
            <html><head><title>Login Portal</title><script>alert(1)</script></head>
            <body>
              <h1>Sign In</h1>
              <a href="/docs">Documentation</a>
              <input id="pw" type="password" placeholder="Account Password" value="nope">
              <div class="cf-turnstile" data-sitekey="abc"></div>
              <button id="go">Submit</button>
            </body></html>
        "#;
        let snap = parse_html_snapshot("https://portal.example.com/login", html, 2);
        assert_eq!(snap.title, "Login Portal");
        let txt = snap.to_compact_text(true);
        assert!(txt.contains("https://portal.example.com/docs"));
        assert!(txt.contains("[sensitive]"));
        assert!(!txt.contains("nope"));
        assert!(txt.contains("[HUMAN_GATE]"));

        let mut engine = PlutoEngine::new(None);
        let mut session = AgentSession::new();
        handle_mcp_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"browser_navigate","arguments":{"url":"https://github.com/rust-lang/rust"}}}"#, &mut engine, &mut session);
        let click_tb = handle_mcp_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"browser_click","arguments":{"ref":"@e1"}}}"#, &mut engine, &mut session).unwrap();
        assert!(click_tb.contains("Focused textbox"));

        handle_mcp_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"browser_tabs","arguments":{"action":"open","url":"https://crates.io"}}}"#, &mut engine, &mut session);
        let closed = handle_mcp_line(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"browser_tabs","arguments":{"action":"close","id":2}}}"#, &mut engine, &mut session).unwrap();
        assert!(closed.contains("Closed tab 2"));
        assert_eq!(engine.tabs.len(), 1);

        let back = handle_mcp_line(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"browser_navigate_back","arguments":{}}}"#, &mut engine, &mut session).unwrap();
        assert!(back.contains("Back -> pluto://newtab"));
        assert_eq!(engine.tabs[0].title, "New Tab");
    }

    #[test]
    fn mcp_internet_map_scan_search_versions_and_diff() {
        let mut engine = PlutoEngine::new(None);
        let mut session = AgentSession::new();
        session.map_dir = None;

        let tools = handle_mcp_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#, &mut engine, &mut session).unwrap();
        assert!(tools.contains("pluto_map_scan"));
        assert!(tools.contains("pluto_map_search"));

        let s1 = handle_mcp_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"pluto_map_scan","arguments":{"records":400,"mode":"compact","label":"v1-seed"}}}"#,
            &mut engine,
            &mut session,
        )
        .unwrap();
        assert!(s1.contains(r#"\"version\":1"#));
        assert!(s1.contains(r#"\"added\":400"#));

        let s2 = handle_mcp_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"pluto_map_scan","arguments":{"records":100,"mode":"compact","label":"v2-delta"}}}"#,
            &mut engine,
            &mut session,
        )
        .unwrap();
        assert!(s2.contains(r#"\"version\":2"#));

        let hits = handle_mcp_line(
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"pluto_map_search","arguments":{"query":"rust","source":"reddit","codeOnly":true,"limit":3}}}"#,
            &mut engine,
            &mut session,
        )
        .unwrap();
        assert!(hits.contains("reddit.com"));

        let vers = handle_mcp_line(
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"pluto_map_versions","arguments":{}}}"#,
            &mut engine,
            &mut session,
        )
        .unwrap();
        assert!(vers.contains("v1-seed") && vers.contains("v2-delta"));

        let diff = handle_mcp_line(
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"pluto_map_diff","arguments":{"from":1,"to":2}}}"#,
            &mut engine,
            &mut session,
        )
        .unwrap();
        assert!(diff.contains(r#"\"fromVersion\":1"#));
        assert!(diff.contains(r#"\"toVersion\":2"#));

        let stats = handle_mcp_line(
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"pluto_map_stats","arguments":{}}}"#,
            &mut engine,
            &mut session,
        )
        .unwrap();
        assert!(stats.contains(r#"\"totalVersions\":2"#));
    }
}
