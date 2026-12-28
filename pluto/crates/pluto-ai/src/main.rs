//! `pluto-ai` — Tiny stateful headless AI-only browser runtime (NO GUI, NO bundled Chromium).
//!
//! Full Chrome-like persistent session (`session.tsv`) + `agent-browser` CLI + `playwright-mcp` stdio
//! + **Versioned Fast-Memory Internet Map** (`pluto-ai map ...`):
//!   pluto-ai --mcp                         Start MCP JSON-RPC 2.0 server on stdio
//!   pluto-ai open <url>                    Navigate & persist session, print compact @eN snapshot
//!   pluto-ai snapshot [-i]                 Print current tab accessibility tree
//!   pluto-ai click <@eN>                   Click element ref (auto-pauses on human gates)
//!   pluto-ai type <@eN> <text>             Type text (redacts sensitive fields)
//!   pluto-ai back | forward | reload       Navigate tab history like Chrome
//!   pluto-ai tabs | newtab [url]           List or open tabs
//!   pluto-ai tab <id> | close <id>         Switch or close tab
//!   pluto-ai reopen                        Reopen most recently closed tab
//!   pluto-ai bookmarks | bookmark          List or toggle bookmark on current tab
//!   pluto-ai history | clear-history       Inspect or clear browsing history
//!   pluto-ai get url|title                 Print current URL or title
//!   pluto-ai parse-html <url> <file>       Parse real HTML file into compact @eN snapshot
//!   pluto-ai check <url>                   Inspect URL via Shields + Protection
//!   pluto-ai flow demo                     Run sample Teach Mode flow with human handoff
//!   pluto-ai map bench [--records N] [--waves W] [--dir P]
//!   pluto-ai map scan [--count N] [--mode naive|inverted|compact] [--label L] [--dir P]
//!   pluto-ai map ingest <file> [--dir P]
//!   pluto-ai map search <query> [--limit K] [--dir P]
//!   pluto-ai map versions | stats | verify [--dir P]
//!   pluto-ai map diff <v1> <v2> [--dir P]
//!   pluto-ai map checkout <version> [--dir P]
//!   pluto-ai --bench                       Measure cold boot, snapshot, MCP & RSS

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use pluto_agent::{AgentSession, handle_mcp_line, parse_html_snapshot, run_workflow, snapshot_active_tab};
use pluto_core::{PLUTO_VERSION, PlutoEngine, ResourceType, default_data_dir, json_escape, pluto_protection};
use pluto_map::{
    InternetMap, ScanMode, SearchQuery, generate_public_web_corpus, generate_wave_delta,
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--help" || args[0] == "-h" {
        print_help();
        return;
    }

    match args[0].as_str() {
        "--version" | "-V" => println!("pluto-ai {PLUTO_VERSION} (headless AI runtime + Internet Map)"),
        "--mcp" => run_mcp_stdio(),
        "--bench" => run_bench(),
        "map" => run_map_cli(&args[1..]),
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

fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn run_map_cli(args: &[String]) {
    let sub = args.first().map(String::as_str).unwrap_or("stats");
    let map_dir = flag_value(args, "--dir")
        .map(PathBuf::from)
        .unwrap_or_else(InternetMap::default_dir);

    match sub {
        "bench" => {
            let records: usize = flag_value(args, "--records")
                .and_then(|s| s.parse().ok())
                .unwrap_or(50_000);
            let waves: usize = flag_value(args, "--waves")
                .and_then(|s| s.parse().ok())
                .unwrap_or(5);
            let keep_dir = flag_value(args, "--dir").map(PathBuf::from);
            run_map_benchmark(records, waves, keep_dir);
        }
        "scan" => {
            let count: usize = flag_value(args, "--count")
                .and_then(|s| s.parse().ok())
                .unwrap_or(10_000);
            let mode = flag_value(args, "--mode")
                .map(ScanMode::parse)
                .unwrap_or(ScanMode::IncrementalLsm);
            let label = flag_value(args, "--label").unwrap_or("scan-wave");
            let mut map = InternetMap::open(Some(map_dir), mode).unwrap_or_else(|e| {
                eprintln!("Failed to open map: {e}");
                std::process::exit(1);
            });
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
            match map.scan_and_commit(incoming, label) {
                Ok(report) => println!("{}", report.to_json()),
                Err(e) => {
                    eprintln!("Scan failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "ingest" => {
            let Some(file) = args.get(1) else {
                eprintln!("Usage: pluto-ai map ingest <file> [--dir <path>]");
                std::process::exit(2);
            };
            let mut map = InternetMap::open(Some(map_dir), ScanMode::IncrementalLsm).unwrap_or_else(|e| {
                eprintln!("Failed to open map: {e}");
                std::process::exit(1);
            });
            match map.ingest_file(Path::new(file), flag_value(args, "--label")) {
                Ok(report) => println!("{}", report.to_json()),
                Err(e) => {
                    eprintln!("Ingest failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "search" => {
            let mut q_parts = Vec::new();
            let mut skip_next = false;
            for a in args.iter().skip(1) {
                if skip_next {
                    skip_next = false;
                    continue;
                }
                if a == "--dir" || a == "--limit" {
                    skip_next = true;
                    continue;
                }
                q_parts.push(a.as_str());
            }
            let raw = q_parts.join(" ");
            let limit: usize = flag_value(args, "--limit")
                .and_then(|s| s.parse().ok())
                .unwrap_or(10);
            let map = InternetMap::open(Some(map_dir), ScanMode::IncrementalLsm).unwrap_or_else(|e| {
                eprintln!("Failed to open map: {e}");
                std::process::exit(1);
            });
            let t0 = Instant::now();
            let q = SearchQuery::parse(&raw, limit);
            let hits = map.search(&q);
            let us = t0.elapsed().as_secs_f64() * 1_000_000.0;
            println!(
                "# v{} search '{}' -> {} hits in {:.1} µs ({} total records)",
                map.current_version,
                raw,
                hits.len(),
                us,
                map.records.len()
            );
            for (i, h) in hits.iter().enumerate() {
                println!(
                    "{}. [{}|score={}|code={}] {} — {} (rel={:.2})",
                    i + 1,
                    h.source.as_str(),
                    h.score,
                    h.has_code,
                    h.title,
                    h.url,
                    h.relevance
                );
            }
        }
        "versions" => {
            let map = InternetMap::open(Some(map_dir), ScanMode::IncrementalLsm).unwrap_or_else(|e| {
                eprintln!("Failed to open map: {e}");
                std::process::exit(1);
            });
            for v in map.store.versions() {
                println!("{}", v.to_json());
            }
        }
        "diff" => {
            let from_v: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
            let to_v: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(2);
            let map = InternetMap::open(Some(map_dir), ScanMode::IncrementalLsm).unwrap_or_else(|e| {
                eprintln!("Failed to open map: {e}");
                std::process::exit(1);
            });
            match map.store.diff_versions(from_v, to_v) {
                Ok(d) => println!("{}", d.to_json()),
                Err(e) => {
                    eprintln!("Diff failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "checkout" => {
            let ver: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
            let mut map = InternetMap::open(Some(map_dir), ScanMode::IncrementalLsm).unwrap_or_else(|e| {
                eprintln!("Failed to open map: {e}");
                std::process::exit(1);
            });
            match map.checkout_version(ver) {
                Ok(n) => println!("Checked out map v{ver} ({n} records loaded into fast memory)"),
                Err(e) => {
                    eprintln!("Checkout failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "verify" => {
            let map = InternetMap::open(Some(map_dir), ScanMode::IncrementalLsm).unwrap_or_else(|e| {
                eprintln!("Failed to open map: {e}");
                std::process::exit(1);
            });
            let r = map.store.verify_integrity();
            println!(
                "{{\"ok\":{},\"versionsChecked\":{},\"error\":{}}}",
                r.ok,
                r.versions_checked,
                r.error
                    .map(|e| format!("\"{}\"", json_escape(&e)))
                    .unwrap_or_else(|| "null".to_string())
            );
            if !r.ok {
                std::process::exit(1);
            }
        }
        "stats" => {
            let map = InternetMap::open(Some(map_dir), ScanMode::IncrementalLsm).unwrap_or_else(|e| {
                eprintln!("Failed to open map: {e}");
                std::process::exit(1);
            });
            println!("{}", map.stats_json());
        }
        other => {
            eprintln!("Unknown map subcommand: {other}");
            std::process::exit(2);
        }
    }
}

fn run_map_benchmark(records: usize, waves: usize, keep_dir: Option<PathBuf>) {
    let base_dir = keep_dir.unwrap_or_else(|| {
        std::env::temp_dir().join(format!("pluto_map_bench_{}", std::process::id()))
    });
    let _ = fs::remove_dir_all(&base_dir);
    let _ = fs::create_dir_all(&base_dir);

    println!("=== Pluto {PLUTO_VERSION} Internet Map — Iterative Optimization Benchmark ===");
    println!(
        "Corpus: {records} base synthetic public-web records (Reddit/SO/GitHub/Docs/arXiv/Web), {waves} versioned scan waves"
    );
    println!("Note: synthetic benchmark records model public-web structure; live whole-internet crawling is out of reach on one VM.");
    println!();

    let queries = [
        SearchQuery::parse("rust zero-copy slice source:reddit code:true", 10),
        SearchQuery::parse("borrow checker lifetime error source:stackoverflow", 10),
        SearchQuery::parse("async mutex deadlock tokio source:github code:true", 10),
        SearchQuery::parse("sqlite wal concurrent reads", 10),
        SearchQuery::parse("inverted index posting intersection", 10),
    ];

    let base_corpus = generate_public_web_corpus(records, 42);
    let delta_new = (records / 10).max(500);
    let delta_upd = (records / 20).max(250);
    let wave_payloads: Vec<Vec<_>> = (1..waves)
        .map(|w| generate_wave_delta(&base_corpus, delta_new, delta_upd, w as u64))
        .collect();

    let mut best_throughput = 0.0f64;
    let mut best_search_us = 0.0f64;
    let mut best_total_records = 0usize;

    for (label, mode) in [
        ("v1-NaiveLinear (linear scan + TSV full snapshots)", ScanMode::NaiveLinear),
        ("v2-InvertedIndex (HashMap postings + PLTMAP01 deltas)", ScanMode::InvertedIndex),
        ("v3-CompactParallel (full-rebuild CSR arena + PLTMAP01)", ScanMode::CompactParallel),
        ("v4-IncrementalLsm (delta CSR segments + 8B DocMeta + inline top-K)", ScanMode::IncrementalLsm),
    ] {
        let mode_dir = base_dir.join(mode.as_str());
        let mut map = InternetMap::open(Some(mode_dir.clone()), mode).expect("open bench map");

        let mut total_scan_ms = 0.0f64;
        let mut total_commit_ms = 0.0f64;
        let mut total_bytes = 0u64;
        let mut processed = 0usize;

        let r0 = map.scan_and_commit(base_corpus.clone(), "wave-1-base").expect("wave 1");
        total_scan_ms += r0.scan_and_merge_ms + r0.index_build_ms;
        total_commit_ms += r0.commit_ms;
        total_bytes += r0.version.bytes_written;
        processed += r0.records_in_wave;

        // NaiveLinear gets fewer waves if records are huge so bench completes briskly and accurately.
        let run_waves = if mode == ScanMode::NaiveLinear && records > 50_000 {
            1
        } else {
            waves
        };
        for (i, payload) in wave_payloads.iter().take(run_waves - 1).enumerate() {
            let r = map
                .scan_and_commit(payload.clone(), format!("wave-{}-delta", i + 2))
                .expect("delta wave");
            total_scan_ms += r.scan_and_merge_ms + r.index_build_ms;
            total_commit_ms += r.commit_ms;
            total_bytes += r.version.bytes_written;
            processed += r.records_in_wave;
        }

        // Query latency benchmark
        let q_iters = if mode == ScanMode::NaiveLinear { 25 } else { 500 };
        let qt0 = Instant::now();
        let mut total_hits = 0usize;
        for i in 0..q_iters {
            total_hits += map.search(&queries[i % queries.len()]).len();
        }
        let avg_q_us = (qt0.elapsed().as_nanos() as f64 / q_iters as f64) / 1_000.0;
        let verify = map.store.verify_integrity();
        let total_ms = total_scan_ms + total_commit_ms;
        let rec_per_sec = processed as f64 / (total_ms / 1000.0);
        let mem_mb = map.index.stats(&map.records).est_memory_bytes as f64 / (1024.0 * 1024.0);

        println!("[{label}]");
        println!(
            "  waves_committed={} | integrity_ok={} | final_records={} | bytes_written={:.2} MB",
            map.store.versions().len(),
            verify.ok,
            map.records.len(),
            total_bytes as f64 / (1024.0 * 1024.0)
        );
        println!(
            "  scan+index={:.1} ms | commit={:.1} ms | total={:.1} ms | throughput={:.0} rec/s",
            total_scan_ms, total_commit_ms, total_ms, rec_per_sec
        );
        println!(
            "  search_avg={:.1} µs/query (hits_sum={}) | est_ram={:.2} MB | budget_5min={}",
            avg_q_us,
            total_hits,
            mem_mb,
            if total_ms <= 300_000.0 { "PASS" } else { "OVER" }
        );
        println!();

        if mode == ScanMode::IncrementalLsm {
            best_throughput = rec_per_sec;
            best_search_us = avg_q_us;
            best_total_records = map.records.len();
        }
    }

    // Honest single-machine vs cluster extrapolation for the 5-minute (300 s) target.
    if best_throughput > 0.0 {
        let cap_5min = (best_throughput * 300.0) as u64;
        println!("--- 5-Minute (300 s) Scan Capacity Projection (v4 IncrementalLsm, CPU-only ingest) ---");
        println!("Measured local throughput (includes index + binary delta commit): {best_throughput:.0} records/sec");
        println!("Single-node 5-min local index+commit capacity: ~{:.2}M records (avg search {:.1} µs on {best_total_records} docs)", cap_5min as f64 / 1_000_000.0, best_search_us);
        for (scale_name, scale_docs) in [
            ("1M records (curated Reddit/SO/Docs pack)", 1_000_000f64),
            ("100M records (large vertical corpus)", 100_000_000f64),
            ("1B records (partial web index)", 1_000_000_000f64),
            ("50B records (full public web scale)", 50_000_000_000f64),
        ] {
            let secs = scale_docs / best_throughput;
            let nodes_for_5m = (secs / 300.0).ceil().max(1.0);
            println!(
                "  {scale_name}: single-node={:.1}s (~{:.1} min) | nodes_for_5min≈{nodes_for_5m:.0}",
                secs,
                secs / 60.0
            );
        }
    }
    let _ = fs::remove_dir_all(&base_dir);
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
        "pluto-ai {PLUTO_VERSION} — Stateful headless browser runtime & Internet Map for AI agents\n\
         Usage:\n  pluto-ai --mcp                         Start MCP JSON-RPC 2.0 stdio server\n  \
         pluto-ai open <url>                    Navigate & print compact @eN snapshot (persists session)\n  \
         pluto-ai snapshot [-i]                 Print current tab accessibility tree\n  \
         pluto-ai click <@eN>                   Click element ref from snapshot\n  \
         pluto-ai type <@eN> <text>             Enter text into element ref\n  \
         pluto-ai back | forward | reload       Navigate tab history\n  \
         pluto-ai tabs | newtab [url]           List or open tabs\n  \
         pluto-ai tab <id> | close <id>         Switch or close tab\n  \
         pluto-ai reopen                        Reopen last closed tab\n  \
         pluto-ai bookmarks | bookmark          List or toggle bookmark\n  \
         pluto-ai history | clear-history       Inspect or clear history\n  \
         pluto-ai get url|title                 Print active tab URL or title\n  \
         pluto-ai parse-html <url> <file>       Parse HTML file into @eN snapshot\n  \
         pluto-ai check <url>                   Inspect URL via Shields + Protection\n  \
         pluto-ai flow demo                     Run sample Teach Mode flow with human handoff\n  \
         pluto-ai map bench [--records N] [--waves W]\n  \
         pluto-ai map scan [--count N] [--mode naive|inverted|compact] [--label L]\n  \
         pluto-ai map ingest <file>             Ingest Reddit JSON / NDJSON / CDX / RSS / Sitemap\n  \
         pluto-ai map search <query>            Fast-memory search (supports source:reddit code:true)\n  \
         pluto-ai map versions | stats | verify Inspect committed map history & Merkle chain\n  \
         pluto-ai map diff <v1> <v2>            Compare two committed map versions\n  \
         pluto-ai map checkout <version>        Load any historical map version into memory\n  \
         pluto-ai --bench                       Benchmark startup, snapshot, MCP & RSS"
    );
}
