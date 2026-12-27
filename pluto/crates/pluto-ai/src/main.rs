//! `pluto-ai` — Tiny stateful headless AI-only browser runtime (NO GUI, NO bundled Chromium).
//!
//! Full Chrome-like persistent session (`session.tsv`) + `agent-browser` CLI + `playwright-mcp` stdio:
//!   pluto-ai --mcp                     Start MCP JSON-RPC 2.0 server on stdio
//!   pluto-ai open <url>                Navigate & persist session, print compact @eN snapshot
//!   pluto-ai snapshot [-i]             Print current tab accessibility tree
//!   pluto-ai click <@eN>               Click element ref (auto-pauses on human gates)
//!   pluto-ai type <@eN> <text>         Type text (redacts sensitive fields)
//!   pluto-ai back | forward | reload   Navigate tab history like Chrome
//!   pluto-ai tabs                      List open tabs
//!   pluto-ai newtab [url]              Open a new tab
//!   pluto-ai tab <id>                  Switch active tab
//!   pluto-ai close <id>                Close tab (saved for reopen)
//!   pluto-ai reopen                    Reopen most recently closed tab
//!   pluto-ai bookmarks | bookmark      List or toggle bookmark on current tab
//!   pluto-ai history | clear-history   Inspect or clear browsing history
//!   pluto-ai get url|title             Print current URL or title
//!   pluto-ai parse-html <url> <file>   Parse real HTML file into compact @eN snapshot
//!   pluto-ai check <url>               Inspect URL via Shields + Protection
//!   pluto-ai flow demo                 Run sample Teach Mode flow with human handoff
//!   pluto-ai --bench                   Measure cold boot, snapshot, MCP & RSS

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, Write};
use std::time::Instant;

use pluto_agent::{AgentSession, handle_mcp_line, parse_html_snapshot, run_workflow, snapshot_active_tab};
use pluto_core::{PLUTO_VERSION, PlutoEngine, ResourceType, default_data_dir, json_escape, pluto_protection};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--help" || args[0] == "-h" {
        print_help();
        return;
    }

    match args[0].as_str() {
        "--version" | "-V" => println!("pluto-ai {PLUTO_VERSION} (headless AI runtime)"),
        "--mcp" => run_mcp_stdio(),
        "--bench" => run_bench(),
        "snapshot" => {
            let interactive = args.iter().any(|a| a == "-i" || a == "--interactive");
            let engine = PlutoEngine::new(Some(default_data_dir()));
            print!("{}", snapshot_active_tab(&engine).to_compact_text(interactive));
        }
        "open" => {
            let target = args.get(1).map(String::as_str).unwrap_or("pluto://newtab");
            let mut engine = PlutoEngine::new(Some(default_data_dir()));
            let insp = engine.navigate_tab(engine.active_tab_id, target);
            let _ = engine.save_session();
            println!(
                "# navigated -> {} (https_upgrade={}, stripped_params={}, threat={:?})",
                insp.sanitized_url, insp.upgraded_https, insp.stripped_params, insp.threat
            );
            print!("{}", snapshot_active_tab(&engine).to_compact_text(true));
        }
        "click" => {
            let r = args.get(1).map(String::as_str).unwrap_or("");
            run_one_mcp("browser_click", &format!("{{\"ref\":\"{}\"}}", json_escape(r)));
        }
        "type" => {
            let r = args.get(1).map(String::as_str).unwrap_or("");
            let text = args.get(2..).map(|s| s.join(" ")).unwrap_or_default();
            run_one_mcp(
                "browser_type",
                &format!("{{\"ref\":\"{}\",\"text\":\"{}\"}}", json_escape(r), json_escape(&text)),
            );
        }
        "back" => run_one_mcp("browser_navigate_back", "{}"),
        "forward" => run_one_mcp("browser_navigate_forward", "{}"),
        "reload" => run_one_mcp("browser_reload", "{}"),
        "tabs" => run_one_mcp("browser_tabs", "{\"action\":\"list\"}"),
        "newtab" => {
            let u = args.get(1).map(String::as_str).unwrap_or("pluto://newtab");
            run_one_mcp("browser_tabs", &format!("{{\"action\":\"open\",\"url\":\"{}\"}}", json_escape(u)));
        }
        "tab" => {
            let id: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
            run_one_mcp("browser_tabs", &format!("{{\"action\":\"switch\",\"id\":{id}}}"));
        }
        "close" => {
            let id: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
            run_one_mcp("browser_tabs", &format!("{{\"action\":\"close\",\"id\":{id}}}"));
        }
        "reopen" => run_one_mcp("browser_tabs", "{\"action\":\"reopen\"}"),
        "bookmarks" => run_one_mcp("browser_bookmarks", "{\"action\":\"list\"}"),
        "bookmark" => run_one_mcp("browser_bookmarks", "{\"action\":\"toggle\"}"),
        "history" => run_one_mcp("browser_history", "{\"action\":\"list\"}"),
        "clear-history" => run_one_mcp("browser_history", "{\"action\":\"clear\"}"),
        "get" => {
            let engine = PlutoEngine::new(Some(default_data_dir()));
            let tab = engine.tabs.iter().find(|t| t.id == engine.active_tab_id);
            match args.get(1).map(String::as_str).unwrap_or("url") {
                "title" => println!("{}", tab.map_or("New Tab", |t| t.title.as_str())),
                _ => println!("{}", tab.map_or("pluto://newtab", |t| t.url.as_str())),
            }
        }
        "parse-html" => {
            let url = args.get(1).map(String::as_str).unwrap_or("https://example.com");
            let path = args.get(2).map(String::as_str).unwrap_or("");
            let html = fs::read_to_string(path).unwrap_or_else(|e| {
                eprintln!("Failed to read HTML file '{path}': {e}");
                std::process::exit(1);
            });
            print!("{}", parse_html_snapshot(url, &html, 0).to_compact_text(true));
        }
        "check" => {
            let target = args.get(1).map(String::as_str).unwrap_or("");
            let engine = PlutoEngine::new(None);
            let shield = engine.shields.check_network_request(target, "https://example.com", ResourceType::Script);
            let prot = pluto_protection::inspect_url(target, engine.settings.protection);
            println!(
                "{{\"blocked\":{},\"category\":\"{}\",\"sanitizedUrl\":\"{}\",\"upgradedHttps\":{},\"strippedParams\":{},\"threat\":\"{:?}\"}}",
                shield.matched,
                shield.category,
                prot.sanitized_url,
                prot.upgraded_https,
                prot.stripped_params,
                prot.threat
            );
        }
        "flow" if args.get(1).map(String::as_str) == Some("demo") => {
            let mut engine = PlutoEngine::new(None);
            let session = AgentSession::new();
            let mut vars = BTreeMap::new();
            vars.insert("query".to_string(), "pluto rust browser".to_string());
            vars.insert("from_station".to_string(), "SC".to_string());
            let report = run_workflow(&mut engine, &session.saved_flows[0], &vars, 0);
            println!("{}", report.to_json());
        }
        _ => {
            eprintln!("Unknown subcommand: {}", args[0]);
            print_help();
            std::process::exit(2);
        }
    }
}

fn run_one_mcp(tool: &str, args_json: &str) {
    let mut engine = PlutoEngine::new(Some(default_data_dir()));
    let mut session = AgentSession::new();
    let req = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{{\"name\":\"{tool}\",\"arguments\":{args_json}}}}}"
    );
    if let Some(reply) = handle_mcp_line(&req, &mut engine, &mut session) {
        if let Some(start) = reply.find("\"text\":\"") {
            let body = &reply[start + 8..];
            if let Some(end) = body.rfind("\"}]}}") {
                let unesc = body[..end]
                    .replace("\\n", "\n")
                    .replace("\\\"", "\"")
                    .replace("\\\\", "\\");
                println!("{unesc}");
                return;
            }
        }
        println!("{reply}");
    }
}

fn run_mcp_stdio() {
    let mut engine = PlutoEngine::new(Some(default_data_dir()));
    let mut session = AgentSession::new();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut writer = io::BufWriter::new(stdout.lock());
    for line in stdin.lock().lines().map_while(Result::ok) {
        if let Some(reply) = handle_mcp_line(&line, &mut engine, &mut session) {
            let _ = writeln!(writer, "{reply}");
            let _ = writer.flush();
        }
    }
}

fn run_bench() {
    let t0 = Instant::now();
    let mut engine = PlutoEngine::new(None);
    let mut session = AgentSession::new();
    let boot_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t1 = Instant::now();
    for _ in 0..1_000 {
        let _ = snapshot_active_tab(&engine).to_compact_text(true);
    }
    let snap_us = (t1.elapsed().as_nanos() as f64 / 1_000.0) / 1_000.0;

    let t2 = Instant::now();
    let req = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"browser_snapshot","arguments":{"interactiveOnly":true}}}"#;
    for _ in 0..1_000 {
        let _ = handle_mcp_line(req, &mut engine, &mut session);
    }
    let mcp_us = (t2.elapsed().as_nanos() as f64 / 1_000.0) / 1_000.0;

    #[cfg(target_os = "linux")]
    let rss_kb = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("VmRSS:"))
                .and_then(|r| r.split_whitespace().next())
                .and_then(|n| n.parse::<u64>().ok())
        })
        .unwrap_or(0);
    #[cfg(not(target_os = "linux"))]
    let rss_kb = 0u64;

    println!("=== pluto-ai {PLUTO_VERSION} Headless AI Runtime Benchmark ===");
    println!("Cold boot: {boot_ms:.2} ms");
    println!("Compact @eN snapshot latency (1000 runs): {snap_us:.2} µs");
    println!("MCP JSON-RPC roundtrip latency (1000 runs): {mcp_us:.2} µs");
    if rss_kb > 0 {
        println!("Process RSS memory: {rss_kb} KB ({:.2} MB)", rss_kb as f64 / 1024.0);
    }
}

fn print_help() {
    println!(
        "pluto-ai {PLUTO_VERSION} — Stateful headless browser runtime for AI agents\n\
         Usage:\n  pluto-ai --mcp                   Start MCP JSON-RPC 2.0 stdio server\n  \
         pluto-ai open <url>              Navigate & print compact @eN snapshot (persists session)\n  \
         pluto-ai snapshot [-i]           Print current tab accessibility tree\n  \
         pluto-ai click <@eN>             Click element ref from snapshot\n  \
         pluto-ai type <@eN> <text>       Enter text into element ref\n  \
         pluto-ai back | forward | reload Navigate tab history\n  \
         pluto-ai tabs | newtab [url]     List or open tabs\n  \
         pluto-ai tab <id> | close <id>   Switch or close tab\n  \
         pluto-ai reopen                  Reopen last closed tab\n  \
         pluto-ai bookmarks | bookmark    List or toggle bookmark\n  \
         pluto-ai history | clear-history Inspect or clear history\n  \
         pluto-ai get url|title           Print active tab URL or title\n  \
         pluto-ai parse-html <url> <file> Parse HTML file into @eN snapshot\n  \
         pluto-ai check <url>             Inspect URL via Shields + Protection\n  \
         pluto-ai flow demo               Run sample Teach Mode flow with human handoff\n  \
         pluto-ai --bench                 Benchmark startup, snapshot, MCP & RSS"
    );
}
