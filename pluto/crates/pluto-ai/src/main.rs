//! `pluto-ai` — Tiny headless AI-only browser runtime (NO GUI, NO window, NO bundled Chromium).
//!
//! Designed specifically for LLMs, coding agents, and automated MCP workflows:
//!   pluto-ai --mcp             Start MCP JSON-RPC 2.0 server on stdio (playwright-mcp style)
//!   pluto-ai open <url>        Navigate & print compact @eN snapshot (agent-browser style)
//!   pluto-ai snapshot [-i]     Print compact accessibility tree with @e1/@e2 refs
//!   pluto-ai check <url>       Inspect URL against Brave-compatible Shields + Protection
//!   pluto-ai flow demo         Run sample Teach workflow with automatic human-gate handoff
//!   pluto-ai --bench           Measure cold boot, snapshot latency, MCP roundtrip & RSS

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::time::Instant;

use pluto_agent::{AgentSession, handle_mcp_line, run_workflow, snapshot_active_tab};
use pluto_core::{PLUTO_VERSION, PlutoEngine, ResourceType, default_data_dir, pluto_protection};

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
            println!(
                "# navigated -> {} (https_upgrade={}, stripped_params={}, threat={:?})",
                insp.sanitized_url, insp.upgraded_https, insp.stripped_params, insp.threat
            );
            print!("{}", snapshot_active_tab(&engine).to_compact_text(true));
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
        "pluto-ai {PLUTO_VERSION} — Tiny headless browser runtime exclusively for AI agents\n\
         Usage:\n  pluto-ai --mcp           Start MCP JSON-RPC 2.0 stdio server\n  \
         pluto-ai open <url>      Navigate & print compact @eN snapshot\n  \
         pluto-ai snapshot [-i]   Print current tab accessibility tree\n  \
         pluto-ai check <url>     Inspect URL via Shields + Protection\n  \
         pluto-ai flow demo       Run sample Teach Mode flow with human handoff\n  \
         pluto-ai --bench         Benchmark startup, snapshot, MCP & RSS"
    );
}
