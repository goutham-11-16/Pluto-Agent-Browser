//! Pluto Desktop — Ultra-lightweight native Rust browser core & loopback shell.
//!
//! Run modes:
//!   pluto [--port <N>] [--open]       Start authenticated loopback control server + UI
//!   pluto --bench                     Run cold-start, adblock latency, and RSS memory benchmarks
//!   pluto --export-preview <path>     Emit self-contained Rustyfiles glass UI preview HTML

mod json;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use pluto_agent::{AgentSession, FlowStep, StepKind, handle_mcp_line, run_workflow, snapshot_active_tab};
use pluto_core::{
    DohProvider, GeneratorOptions, GlassMaterial, GlassPreset, PLUTO_NAME, PLUTO_VERSION,
    PasswordVault, PlutoEngine, ResourceType, SearchEngine, ShieldsMode, ThemeMode,
    default_data_dir, json_escape, pluto_protection, pluto_vault,
};
use std::collections::BTreeMap;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("{PLUTO_NAME} {PLUTO_VERSION} (Rust Core)");
        return;
    }
    if args.iter().any(|a| a == "--bench") {
        run_benchmark();
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--export-preview") {
        let out_path = args
            .get(pos + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("pluto-preview.html"));
        let engine = PlutoEngine::new(None);
        let html = pluto_ui::render_shell_html(&engine.state_json(), "", true);
        fs::write(&out_path, html).expect("failed to write preview HTML");
        println!("Exported self-contained Pluto glass UI preview to {}", out_path.display());
        return;
    }

    let port: u16 = args
        .iter()
        .position(|a| a == "--port")
        .and_then(|p| args.get(p + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let should_open = args.iter().any(|a| a == "--open");

    let mut token_bytes = [0u8; 16];
    pluto_vault::crypto::os_random_bytes(&mut token_bytes).expect("OS CSPRNG unavailable");
    let token = pluto_vault::crypto::hex_encode(&token_bytes);

    let data_dir = default_data_dir();
    let engine = Arc::new(Mutex::new(PlutoEngine::new(Some(data_dir))));
    let session = Arc::new(Mutex::new(AgentSession::new()));
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("failed to bind loopback socket");
    let local_addr = listener.local_addr().unwrap();
    let url = format!("http://127.0.0.1:{}/", local_addr.port());

    println!("Pluto {PLUTO_VERSION} running on {url}");
    if should_open {
        open_in_system(&url);
    }

    for stream in listener.incoming().flatten() {
        let engine = Arc::clone(&engine);
        let session = Arc::clone(&session);
        let token = token.clone();
        thread::spawn(move || {
            let _ = handle_connection(stream, &engine, &session, &token);
        });
    }
}

fn run_benchmark() {
    let t0 = Instant::now();
    let engine = PlutoEngine::new(None);
    let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let samples = [
        "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js",
        "https://www.google-analytics.com/analytics.js",
        "https://coinhive.com/lib/coinhive.min.js",
        "https://www.rust-lang.org/learn",
        "https://github.com/goutham-11-16/Pluto-Agent-Browser",
        "https://securepubads.g.doubleclick.net/tag/js/gpt.js",
        "https://accounts.google.com/o/oauth2/v2/auth",
        "https://cdn.cookielaw.org/scripttemplates/otSDKStub.js",
        "https://en.wikipedia.org/wiki/Pluto",
        "https://pixel.facebook.com/tr/?id=123",
    ];
    let iterations = 10_000usize;
    let t1 = Instant::now();
    let mut blocked = 0usize;
    for i in 0..iterations {
        let res = engine
            .shields
            .check_network_request(samples[i % samples.len()], "https://news.example.com/", ResourceType::Script);
        if res.matched {
            blocked += 1;
        }
    }
    let elapsed_ns = t1.elapsed().as_nanos() as f64;
    let ns_per_req = elapsed_ns / iterations as f64;
    let rss_kb = read_linux_rss_kb().unwrap_or(0);
    let ui_bytes = pluto_ui::INDEX_HTML.len() + pluto_ui::STYLES_CSS.len() + pluto_ui::APP_JS.len();

    println!("=== Pluto {PLUTO_VERSION} Rust Core Benchmark ===");
    println!("Cold boot (core + default Brave-compatible lists): {cold_ms:.2} ms");
    println!("Shields network rules loaded: {}", engine.shields.rule_count());
    println!("Shields cosmetic rules loaded: {}", engine.shields.cosmetic_rule_count());
    println!("Shields latency ({iterations} checks): {ns_per_req:.1} ns/request ({blocked} blocked)");
    println!("Embedded UI payload (HTML+CSS+JS): {ui_bytes} bytes ({:.1} KB)", ui_bytes as f64 / 1024.0);
    if rss_kb > 0 {
        println!("Process RSS memory: {rss_kb} KB ({:.2} MB)", rss_kb as f64 / 1024.0);
    }
    // Verify URL sanitizer
    let insp = pluto_protection::inspect_url(
        "http://example.com/?utm_source=bench&fbclid=123",
        engine.settings.protection,
    );
    assert!(insp.upgraded_https && insp.stripped_params == 2);
}

#[cfg(target_os = "linux")]
fn read_linux_rss_kb() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
fn read_linux_rss_kb() -> Option<u64> {
    None
}

fn handle_connection(
    mut stream: TcpStream,
    engine: &Arc<Mutex<PlutoEngine>>,
    session: &Arc<Mutex<AgentSession>>,
    token: &str,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    let mut content_len = 0usize;
    let mut req_token = String::new();
    let mut cookie_token = String::new();
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if key == "content-length" {
                content_len = val.parse().unwrap_or(0).min(1_048_576);
            } else if key == "x-pluto-token" {
                req_token = val.to_string();
            } else if key == "cookie" {
                for part in val.split(';') {
                    if let Some((ck, cv)) = part.trim().split_once('=')
                        && ck.trim() == "pluto_session"
                    {
                        cookie_token = cv.trim().to_string();
                    }
                }
            }
        }
    }

    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body)?;
    }
    let body_str = String::from_utf8_lossy(&body);

    if method == "GET" && path == "/" {
        let state = engine.lock().unwrap_or_else(|e| e.into_inner()).state_json();
        let html = pluto_ui::render_shell_html(&state, token, false);
        let extra = format!("Set-Cookie: pluto_session={token}; Path=/; HttpOnly; SameSite=Strict\r\n");
        return send_response_with_headers(&mut stream, "200 OK", "text/html; charset=utf-8", &extra, html.as_bytes());
    }
    if method == "GET" && (path == "/assets/pluto-logo.svg") {
        return send_response(&mut stream, "200 OK", "image/svg+xml", pluto_ui::PLUTO_LOGO_SVG.as_bytes());
    }
    if method == "GET" && (path == "/assets/pluto-mark.svg" || path == "/favicon.ico") {
        return send_response(&mut stream, "200 OK", "image/svg+xml", pluto_ui::PLUTO_MARK_SVG.as_bytes());
    }
    if method == "GET" && path == "/health" {
        return send_response(&mut stream, "200 OK", "application/json", b"{\"ok\":true,\"name\":\"Pluto\"}");
    }

    if path.starts_with("/api/") {
        let presented = if !req_token.is_empty() {
            req_token.as_bytes()
        } else {
            cookie_token.as_bytes()
        };
        if !pluto_vault::crypto::ct_eq(presented, token.as_bytes()) {
            return send_response(&mut stream, "403 Forbidden", "application/json", b"{\"error\":\"invalid session token\"}");
        }
        let (status, resp) = route_api(method, path, &body_str, engine, session);
        return send_response(&mut stream, status, "application/json", resp.as_bytes());
    }

    send_response(&mut stream, "404 Not Found", "text/plain", b"Not Found")
}

fn route_api(
    method: &str,
    path: &str,
    body: &str,
    engine: &Arc<Mutex<PlutoEngine>>,
    session: &Arc<Mutex<AgentSession>>,
) -> (&'static str, String) {
    let mut eng = engine.lock().unwrap_or_else(|e| e.into_inner());
    let mut ag = session.lock().unwrap_or_else(|e| e.into_inner());
    match (method, path) {
        ("GET", "/api/agent/snapshot") => {
            let snap = snapshot_active_tab(&eng);
            let txt = snap.to_compact_text(true);
            (
                "200 OK",
                format!("{{\"text\":\"{}\",\"snapshot\":{}}}", json_escape(&txt), snap.to_json()),
            )
        }
        ("POST", "/api/agent/mcp") => {
            let reply = handle_mcp_line(body, &mut eng, &mut ag)
                .unwrap_or_else(|| "{\"ok\":true}".to_string());
            ("200 OK", reply)
        }
        ("GET", "/api/teach/status") => {
            let flows: Vec<String> = ag.saved_flows.iter().map(|f| f.to_json()).collect();
            let draft = ag
                .recorder
                .draft
                .as_ref()
                .map(|d| d.to_json())
                .unwrap_or_else(|| "null".to_string());
            (
                "200 OK",
                format!(
                    "{{\"active\":{},\"draft\":{draft},\"flows\":[{}]}}",
                    ag.recorder.active,
                    flows.join(",")
                ),
            )
        }
        ("POST", "/api/teach/start") => {
            let obj = json::parse_object(body);
            let name = obj.get("name").and_then(json::JsonVal::as_str).unwrap_or("My Pluto Flow");
            let start = obj.get("startUrl").and_then(json::JsonVal::as_str).unwrap_or("pluto://newtab");
            ag.recorder.start(name, start, Vec::new());
            ag.agent_active = true;
            ("200 OK", "{\"active\":true}".to_string())
        }
        ("POST", "/api/teach/record") => {
            let obj = json::parse_object(body);
            let kind = StepKind::parse(obj.get("kind").and_then(json::JsonVal::as_str).unwrap_or("click"));
            let target = obj.get("target").and_then(json::JsonVal::as_str).unwrap_or("").to_string();
            let value = obj.get("value").and_then(json::JsonVal::as_str).map(str::to_string);
            let label = obj.get("label").and_then(json::JsonVal::as_str).unwrap_or("Recorded step").to_string();
            let reason = obj.get("pauseReason").and_then(json::JsonVal::as_str).map(str::to_string);
            let res = ag.recorder.record(FlowStep {
                kind,
                target,
                value,
                label,
                sensitive: false,
                pause_reason: reason,
                wait_ms: 80,
            });
            match res {
                Ok(count) => {
                    let draft = ag.recorder.draft.as_ref().map(|d| d.to_json()).unwrap_or_else(|| "null".to_string());
                    ("200 OK", format!("{{\"count\":{count},\"draft\":{draft}}}"))
                }
                Err(e) => ("400 Bad Request", format!("{{\"error\":\"{}\"}}", json_escape(&e))),
            }
        }
        ("POST", "/api/teach/stop") => {
            ag.agent_active = false;
            match ag.recorder.stop() {
                Some(wf) => {
                    let json = wf.to_json();
                    ag.saved_flows.push(wf);
                    ("200 OK", format!("{{\"saved\":true,\"flow\":{json}}}"))
                }
                None => ("200 OK", "{\"saved\":false}".to_string()),
            }
        }
        ("POST", "/api/flow/run") => {
            let obj = json::parse_object(body);
            let idx = obj.get("index").and_then(json::JsonVal::as_u64).unwrap_or(0) as usize;
            let start = obj.get("startIndex").and_then(json::JsonVal::as_u64).unwrap_or(0) as usize;
            let Some(wf) = ag.saved_flows.get(idx).cloned() else {
                return ("404 Not Found", "{\"error\":\"workflow not found\"}".to_string());
            };
            let mut vars = BTreeMap::new();
            if let Some(q) = obj.get("query").and_then(json::JsonVal::as_str) {
                vars.insert("query".to_string(), q.to_string());
            } else {
                vars.insert("query".to_string(), "pluto rust browser".to_string());
            }
            if let Some(st) = obj.get("fromStation").and_then(json::JsonVal::as_str) {
                vars.insert("from_station".to_string(), st.to_string());
            } else {
                vars.insert("from_station".to_string(), "HYB".to_string());
            }
            let report = run_workflow(&mut eng, &wf, &vars, start);
            ("200 OK", format!("{{\"report\":{},\"state\":{}}}", report.to_json(), eng.state_json()))
        }
        ("GET", "/api/state") => ("200 OK", eng.state_json()),
        ("POST", "/api/tab/open") => {
            let obj = json::parse_object(body);
            let url = obj.get("url").and_then(json::JsonVal::as_str).unwrap_or("pluto://newtab");
            let inc = obj.get("incognito").and_then(json::JsonVal::as_bool).unwrap_or(false);
            eng.open_tab(url, inc);
            let _ = eng.save_session();
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/tab/switch") => {
            let obj = json::parse_object(body);
            if let Some(id) = obj.get("id").and_then(json::JsonVal::as_u64) {
                eng.switch_tab(id);
                let _ = eng.save_session();
            }
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/tab/pin") => {
            let obj = json::parse_object(body);
            let id = obj.get("id").and_then(json::JsonVal::as_u64).unwrap_or(eng.active_tab_id);
            eng.toggle_pin_tab(id);
            let _ = eng.save_session();
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/tab/close") => {
            let obj = json::parse_object(body);
            if let Some(id) = obj.get("id").and_then(json::JsonVal::as_u64) {
                eng.close_tab(id);
                ag.loaded_html.remove(&id);
                let _ = eng.save_session();
            }
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/tab/reopen") => {
            eng.reopen_closed_tab();
            let _ = eng.save_session();
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/tab/back") => {
            let obj = json::parse_object(body);
            let id = obj.get("id").and_then(json::JsonVal::as_u64).unwrap_or(eng.active_tab_id);
            eng.back_tab(id);
            let _ = eng.save_session();
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/tab/forward") => {
            let obj = json::parse_object(body);
            let id = obj.get("id").and_then(json::JsonVal::as_u64).unwrap_or(eng.active_tab_id);
            eng.forward_tab(id);
            let _ = eng.save_session();
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/tab/reload") => {
            let obj = json::parse_object(body);
            let id = obj.get("id").and_then(json::JsonVal::as_u64).unwrap_or(eng.active_tab_id);
            eng.reload_tab(id);
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/bookmark/toggle") => {
            let obj = json::parse_object(body);
            let active = eng
                .tabs
                .iter()
                .find(|t| t.id == eng.active_tab_id)
                .map(|t| (t.title.clone(), t.url.clone()))
                .unwrap_or_default();
            let url = obj.get("url").and_then(json::JsonVal::as_str).unwrap_or(&active.1).to_string();
            let title = obj.get("title").and_then(json::JsonVal::as_str).unwrap_or(&active.0).to_string();
            eng.toggle_bookmark(&title, &url);
            let _ = eng.save_session();
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/history/clear") => {
            eng.clear_history();
            let _ = eng.save_session();
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/tab/navigate") => {
            let obj = json::parse_object(body);
            let id = obj.get("id").and_then(json::JsonVal::as_u64).unwrap_or(eng.active_tab_id);
            let url = obj.get("url").and_then(json::JsonVal::as_str).unwrap_or("pluto://newtab");
            ag.loaded_html.remove(&id);
            let insp = eng.navigate_tab(id, url);
            let _ = eng.save_session();
            let resp = format!(
                "{{\"inspection\":{{\"url\":\"{}\",\"upgradedHttps\":{},\"strippedParams\":{},\"threat\":\"{:?}\",\"reason\":\"{}\"}},\"state\":{}}}",
                json_escape(&insp.sanitized_url),
                insp.upgraded_https,
                insp.stripped_params,
                insp.threat,
                json_escape(insp.reason.as_deref().unwrap_or("")),
                eng.state_json()
            );
            ("200 OK", resp)
        }
        ("POST", "/api/settings") => {
            let obj = json::parse_object(body);
            if let Some(v) = obj.get("onboardingCompleted").and_then(json::JsonVal::as_bool) {
                eng.settings.onboarding_completed = v;
            }
            if let Some(v) = obj.get("themeMode").and_then(json::JsonVal::as_str) {
                eng.settings.theme.mode = ThemeMode::parse(v);
            }
            if let Some(v) = obj.get("material").and_then(json::JsonVal::as_str) {
                eng.settings.theme.material = GlassMaterial::parse(v);
            }
            if let Some(v) = obj.get("preset").and_then(json::JsonVal::as_str) {
                eng.settings.theme.preset = GlassPreset::parse(v);
            }
            if let Some(v) = obj.get("surfaceOpacity").and_then(json::JsonVal::as_f64) {
                eng.settings.theme.surface_opacity = (v as f32).clamp(0.05, 0.95);
            }
            if let Some(v) = obj.get("customThemeToml").and_then(json::JsonVal::as_str) {
                eng.settings.theme.custom_theme_toml = if v.trim().is_empty() { None } else { Some(v.to_string()) };
            }
            if let Some(v) = obj.get("shieldsMode").and_then(json::JsonVal::as_str) {
                eng.set_shields_mode(ShieldsMode::parse(v));
            }
            if let Some(v) = obj.get("httpsOnly").and_then(json::JsonVal::as_bool) {
                eng.settings.protection.https_only = v;
            }
            if let Some(v) = obj.get("stripParams").and_then(json::JsonVal::as_bool) {
                eng.settings.protection.strip_tracking_params = v;
            }
            if let Some(v) = obj.get("phishingGuard").and_then(json::JsonVal::as_bool) {
                eng.settings.protection.phishing_guard = v;
            }
            if let Some(v) = obj.get("fingerprintShield").and_then(json::JsonVal::as_bool) {
                eng.settings.protection.block_fingerprinting = v;
                eng.shields.block_fingerprinting = v;
            }
            if let Some(v) = obj.get("blockThirdPartyCookies").and_then(json::JsonVal::as_bool) {
                eng.settings.protection.block_third_party_cookies = v;
            }
            if let Some(v) = obj.get("doh").and_then(json::JsonVal::as_str) {
                eng.settings.protection.doh = DohProvider::parse(v);
            }
            if let Some(v) = obj.get("searchEngine").and_then(json::JsonVal::as_str) {
                eng.settings.search_engine = SearchEngine::parse(v);
            }
            if let Some(v) = obj.get("memorySaver").and_then(json::JsonVal::as_bool) {
                eng.settings.memory_saver_enabled = v;
            }
            if let Some(v) = obj.get("tvMode").and_then(json::JsonVal::as_bool) {
                eng.settings.tv_mode = v;
            }
            let _ = eng.save_settings();
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/shields/rule") => {
            let obj = json::parse_object(body);
            if let Some(rule) = obj.get("rule").and_then(json::JsonVal::as_str) {
                eng.shields.add_custom_rule(rule);
            }
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/shields/check") => {
            let obj = json::parse_object(body);
            let url = obj.get("url").and_then(json::JsonVal::as_str).unwrap_or("");
            let src = obj.get("sourceUrl").and_then(json::JsonVal::as_str).unwrap_or("");
            let rt = ResourceType::parse(obj.get("resourceType").and_then(json::JsonVal::as_str).unwrap_or("script"))
                .unwrap_or(ResourceType::Script);
            let shield = eng.shields.intercept_request(url, src, rt);
            let prot = pluto_protection::inspect_url(url, eng.settings.protection);
            if prot.upgraded_https {
                eng.https_upgrades += 1;
            }
            eng.params_stripped += prot.stripped_params as u64;
            let resp = format!(
                "{{\"result\":{{\"blocked\":{},\"category\":\"{}\",\"rule\":\"{}\",\"sanitizedUrl\":\"{}\",\"upgradedHttps\":{},\"strippedParams\":{},\"threat\":\"{:?}\",\"reason\":\"{}\"}},\"state\":{}}}",
                shield.matched,
                shield.category,
                json_escape(shield.matched_rule.as_deref().unwrap_or("")),
                json_escape(&prot.sanitized_url),
                prot.upgraded_https,
                prot.stripped_params,
                prot.threat,
                json_escape(prot.reason.as_deref().unwrap_or("")),
                eng.state_json()
            );
            ("200 OK", resp)
        }
        ("POST", "/api/vault/create") => {
            let obj = json::parse_object(body);
            let mp = obj.get("masterPassword").and_then(json::JsonVal::as_str).unwrap_or("");
            match PasswordVault::create(mp, pluto_vault::DEFAULT_PBKDF2_ITERS) {
                Ok(v) => {
                    eng.vault = Some(v);
                    let _ = eng.save_vault();
                    ("200 OK", eng.state_json())
                }
                Err(e) => ("400 Bad Request", format!("{{\"error\":\"{}\"}}", json_escape(&e))),
            }
        }
        ("POST", "/api/vault/unlock") => {
            let obj = json::parse_object(body);
            let mp = obj.get("masterPassword").and_then(json::JsonVal::as_str).unwrap_or("");
            let Some(path) = eng.vault_path() else {
                return ("400 Bad Request", "{\"error\":\"no vault directory configured\"}".to_string());
            };
            match PasswordVault::load_from_file(&path, mp) {
                Ok(v) => {
                    eng.vault = Some(v);
                    ("200 OK", eng.state_json())
                }
                Err(e) => ("403 Forbidden", format!("{{\"error\":\"{}\"}}", json_escape(&e))),
            }
        }
        ("POST", "/api/vault/lock") => {
            if let Some(ref mut v) = eng.vault {
                v.lock();
            }
            eng.vault = None;
            ("200 OK", eng.state_json())
        }
        ("GET", "/api/vault/list") => match &eng.vault {
            Some(v) if v.is_unlocked() => ("200 OK", v.list_masked_json()),
            _ => ("403 Forbidden", "{\"error\":\"vault is locked\"}".to_string()),
        },
        ("POST", "/api/vault/add") => {
            let obj = json::parse_object(body);
            let Some(ref mut v) = eng.vault else {
                return ("403 Forbidden", "{\"error\":\"vault is locked\"}".to_string());
            };
            let title = obj.get("title").and_then(json::JsonVal::as_str).unwrap_or("").to_string();
            let origin = obj.get("origin").and_then(json::JsonVal::as_str).unwrap_or("").to_string();
            let user = obj.get("username").and_then(json::JsonVal::as_str).unwrap_or("").to_string();
            let pass = obj.get("password").and_then(json::JsonVal::as_str).unwrap_or("").to_string();
            let notes = obj.get("notes").and_then(json::JsonVal::as_str).unwrap_or("").to_string();
            if let Err(e) = v.add_credential(title, origin, user, pass, notes) {
                return ("400 Bad Request", format!("{{\"error\":\"{}\"}}", json_escape(&e)));
            }
            let _ = eng.save_vault();
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/vault/reveal") => {
            let obj = json::parse_object(body);
            let id = obj.get("id").and_then(json::JsonVal::as_str).unwrap_or("");
            match eng.vault.as_ref().and_then(|v| v.reveal_password(id).ok().flatten()) {
                Some(pw) => ("200 OK", format!("{{\"password\":\"{}\"}}", json_escape(pw))),
                None => ("404 Not Found", "{\"error\":\"credential not found or vault locked\"}".to_string()),
            }
        }
        ("POST", "/api/vault/delete") => {
            let obj = json::parse_object(body);
            let id = obj.get("id").and_then(json::JsonVal::as_str).unwrap_or("");
            if let Some(ref mut v) = eng.vault {
                let _ = v.remove(id);
                let _ = eng.save_vault();
            }
            ("200 OK", eng.state_json())
        }
        ("POST", "/api/vault/generate") => {
            let obj = json::parse_object(body);
            let length = obj.get("length").and_then(json::JsonVal::as_u64).unwrap_or(20) as usize;
            let pw = pluto_vault::generate_password(GeneratorOptions { length, ..Default::default() })
                .unwrap_or_default();
            ("200 OK", format!("{{\"password\":\"{}\"}}", json_escape(&pw)))
        }
        _ => ("404 Not Found", "{\"error\":\"unknown endpoint\"}".to_string()),
    }
}

fn send_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) -> std::io::Result<()> {
    send_response_with_headers(stream, status, content_type, "", body)
}

fn send_response_with_headers(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    extra_headers: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let headers = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n{extra_headers}X-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(headers.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn open_in_system(url: &str) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}
