//! Public-record format importers & deterministic high-scale benchmark corpus generator.
//!
//! Supported real public-internet formats (zero external dependencies):
//! - Reddit public `.json` listings (subreddits, threads, code snippets, scores)
//! - NDJSON / JSONL (Pushshift, GitHub Archive metadata, custom crawls)
//! - Common Crawl CDX index lines (`urlkey timestamp {json}`)
//! - XML Sitemaps (`<urlset>`) and RSS feeds (`<item>`, e.g. Reddit `.rss`)
//!
//! Plus deterministic synthetic corpus generators modeling public web records with
//! Reddit/Stack Overflow/GitHub/Docs code solutions and realistic churn across scan waves.

use std::fs;
use std::io;
use std::path::Path;

use crate::{MapRecord, SourceKind, now_unix_secs};

/// Auto-detect public record format from file extension / content and parse records.
pub fn auto_ingest_file(path: &Path) -> io::Result<Vec<MapRecord>> {
    let content = fs::read_to_string(path)?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let trimmed = content.trim_start();
    if ext == "cdx" {
        Ok(ingest_cdx_str(&content))
    } else if ext == "xml" || ext == "rss" || trimmed.starts_with('<') {
        Ok(ingest_sitemap_or_rss_xml(&content))
    } else if trimmed.contains("\"children\"") && trimmed.contains("\"permalink\"") {
        Ok(ingest_reddit_json(&content))
    } else if ext == "ndjson" || ext == "jsonl" || trimmed.lines().count() > 1 {
        Ok(ingest_ndjson_str(&content))
    } else {
        Ok(ingest_ndjson_str(&content))
    }
}

/// Parse NDJSON / JSONL records (`{"url","title","snippet","source","score","tags"}`).
pub fn ingest_ndjson_file(path: &Path) -> io::Result<Vec<MapRecord>> {
    let content = fs::read_to_string(path)?;
    Ok(ingest_ndjson_str(&content))
}

pub fn ingest_ndjson_str(content: &str) -> Vec<MapRecord> {
    let ts = now_unix_secs();
    let mut out = Vec::new();
    for line in content.lines() {
        let t = line.trim();
        if !t.starts_with('{') {
            continue;
        }
        let Some(url) = json_str(t, "url") else {
            continue;
        };
        let title = json_str(t, "title").unwrap_or_else(|| url.clone());
        let snippet = json_str(t, "snippet")
            .or_else(|| json_str(t, "selftext"))
            .or_else(|| json_str(t, "body"))
            .unwrap_or_default();
        let src_hint = json_str(t, "source").map(|s| SourceKind::parse(&s));
        let score = json_u64(t, "score").unwrap_or(0) as u32;
        let tags = json_str(t, "tags")
            .map(|s| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
            .unwrap_or_default();
        out.push(MapRecord::new(url, title, snippet, tags, src_hint, score, ts));
    }
    out
}

/// Parse Common Crawl CDX index lines (`urlkey timestamp {"url": ..., "mime": ..., "status": ...}`).
pub fn ingest_cdx_file(path: &Path) -> io::Result<Vec<MapRecord>> {
    let content = fs::read_to_string(path)?;
    Ok(ingest_cdx_str(&content))
}

pub fn ingest_cdx_str(content: &str) -> Vec<MapRecord> {
    let ts = now_unix_secs();
    let mut out = Vec::new();
    for line in content.lines() {
        let Some(pos) = line.find('{') else {
            continue;
        };
        let json = &line[pos..];
        let Some(url) = json_str(json, "url") else {
            continue;
        };
        let mime = json_str(json, "mime").unwrap_or_default();
        let status = json_str(json, "status").unwrap_or_else(|| "200".to_string());
        if status.starts_with('4') || status.starts_with('5') {
            continue;
        }
        let title = json_str(json, "title").unwrap_or_else(|| url.clone());
        let snippet = format!("cdx status={status} mime={mime}");
        out.push(MapRecord::new(url, title, snippet, vec!["cdx".into()], None, 10, ts));
    }
    out
}

/// Parse Reddit public `.json` listing payloads (`data.children[].data`).
pub fn ingest_reddit_json(json: &str) -> Vec<MapRecord> {
    let ts = now_unix_secs();
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = json[cursor..].find("\"permalink\"") {
        let start = cursor + rel;
        let obj_start = json[..start].rfind('{').unwrap_or(start);
        let obj_end = find_matching_brace(json, obj_start).unwrap_or(json.len());
        let obj = &json[obj_start..obj_end];
        if let Some(permalink) = json_str(obj, "permalink") {
            let url = if permalink.starts_with("http") {
                permalink
            } else {
                format!("https://www.reddit.com{permalink}")
            };
            let title = json_str(obj, "title").unwrap_or_else(|| "Reddit Thread".to_string());
            let selftext = json_str(obj, "selftext").unwrap_or_default();
            let sub = json_str(obj, "subreddit").unwrap_or_default();
            let score = json_u64(obj, "score").unwrap_or(0) as u32;
            let mut tags = vec!["reddit".to_string()];
            if !sub.is_empty() {
                tags.push(format!("r/{sub}"));
            }
            out.push(MapRecord::new(
                url,
                title,
                selftext,
                tags,
                Some(SourceKind::Reddit),
                score,
                ts,
            ));
        }
        cursor = obj_end.max(start + 11);
    }
    out
}

/// Parse XML Sitemap `<url><loc>...</loc></url>` or RSS `<item><title>...</title><link>...</link></item>`.
pub fn ingest_sitemap_or_rss_xml(xml: &str) -> Vec<MapRecord> {
    let ts = now_unix_secs();
    let mut out = Vec::new();
    // RSS `<item>` blocks
    let mut pos = 0usize;
    while let Some(rel) = xml[pos..].find("<item") {
        let s = pos + rel;
        let Some(end_rel) = xml[s..].find("</item>") else {
            break;
        };
        let block = &xml[s..s + end_rel + 7];
        if let Some(url) = extract_xml_tag(block, "link") {
            let title = extract_xml_tag(block, "title").unwrap_or_else(|| url.clone());
            let desc = extract_xml_tag(block, "description").unwrap_or_default();
            out.push(MapRecord::new(
                decode_xml_entities(&url),
                decode_xml_entities(&title),
                decode_xml_entities(&desc),
                vec!["rss".into()],
                None,
                25,
                ts,
            ));
        }
        pos = s + end_rel + 7;
    }
    if !out.is_empty() {
        return out;
    }

    // Sitemap `<url><loc>...</loc></url>` blocks
    pos = 0;
    while let Some(rel) = xml[pos..].find("<loc>") {
        let s = pos + rel + 5;
        let Some(end_rel) = xml[s..].find("</loc>") else {
            break;
        };
        let url = decode_xml_entities(xml[s..s + end_rel].trim());
        if url.starts_with("http") {
            out.push(MapRecord::new(url.clone(), url, String::new(), vec!["sitemap".into()], None, 10, ts));
        }
        pos = s + end_rel + 6;
    }
    out
}

/// Deterministic PRNG (xorshift64*) for repeatable high-scale benchmarks.
#[derive(Clone, Copy)]
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn pick<'a>(&mut self, items: &'a [&'a str]) -> &'a str {
        items[(self.next_u64() as usize) % items.len()]
    }
}

const TOPICS: &[&str] = &[
    "rust", "python", "typescript", "golang", "linux", "kubernetes", "postgres", "sqlite",
    "docker", "async", "tokio", "wasm", "webgl", "http3", "tls", "compiler", "parser", "cache",
    "index", "search", "neural", "kernel", "simd", "allocator", "borrow-checker", "concurrency",
    "websocket", "grpc", "graphql", "security", "crypto", "browser", "webview", "android", "css",
];

const PROBLEMS: &[&str] = &[
    "zero-copy slice parsing without heap allocation",
    "fastest inverted index posting intersection",
    "fixing borrow checker lifetime error E0502",
    "memory leak diagnosis in long-running server",
    "lock-free ring buffer throughput optimization",
    "streaming large JSON dumps with constant RAM",
    "low-latency HTTP/3 TLS handshake configuration",
    "compact binary serialization with checksums",
    "SQLite WAL tuning for concurrent reads",
    "parallel sharded map-reduce in std::thread",
    "fixing deadlock in async mutex task",
    "SIMD-free ASCII tokenizer speedup tips",
    "Docker multi-stage minimal static binary build",
    "Android NDK JNI crash troubleshooting guide",
    "CSS glassmorphism backdrop blur performance fix",
];

const SNIPPETS: &[&str] = &[
    "fn intersect(a: &[u32], b: &[u32]) -> Vec<u32> { /* two-pointer */ Vec::new() }",
    "std::thread::scope(|s| { s.spawn(|| process_chunk(slice)); });",
    "let mut buf = BufWriter::with_capacity(256 * 1024, file); buf.write_all(&data)?;",
    "SELECT url, score FROM pages WHERE has_code = 1 ORDER BY score DESC LIMIT 20;",
    "impl Drop for Guard { fn drop(&mut self) { self.zeroize(); } }",
    "async fn fetch_batch(urls: &[&str]) -> Result<Vec<Bytes>, Error> { Ok(vec![]) }",
    "cargo build --release --target x86_64-unknown-linux-gnu",
    "Overview of caching strategies, CDN headers, and index compaction tradeoffs.",
    "Benchmark notes comparing latency percentiles across SSD and RAM workloads.",
    "Community discussion summarizing production incidents and practical fixes.",
];

const SUBREDDITS: &[&str] = &[
    "rust", "programming", "sysadmin", "linux", "webdev", "learnpython", "database", "cpp",
];

/// Generate deterministic synthetic public-web-style benchmark records modeling Reddit,
/// Stack Overflow, GitHub, Docs, arXiv, News, and general Web pages.
pub fn generate_public_web_corpus(count: usize, seed: u64) -> Vec<MapRecord> {
    let mut rng = Rng(seed.max(1));
    let base_ts = 1_760_000_000u64;
    let mut out = Vec::with_capacity(count);

    for i in 0..count {
        let bucket = (rng.next_u64() % 100) as usize;
        let topic_a = rng.pick(TOPICS);
        let topic_b = rng.pick(TOPICS);
        let problem = rng.pick(PROBLEMS);
        let snippet = rng.pick(SNIPPETS);
        let score = (rng.next_u64() % 4_500) as u32;
        let (url, source, mut tags) = if bucket < 28 {
            let sub = rng.pick(SUBREDDITS);
            (
                format!("https://www.reddit.com/r/{sub}/comments/{i:x}/{topic_a}_{topic_b}/"),
                SourceKind::Reddit,
                vec!["reddit".to_string(), format!("r/{sub}"), topic_a.to_string()],
            )
        } else if bucket < 48 {
            (
                format!("https://stackoverflow.com/questions/{}/{}", 70_000_000 + i, topic_a),
                SourceKind::StackOverflow,
                vec!["so".to_string(), topic_a.to_string(), "fix".to_string()],
            )
        } else if bucket < 68 {
            (
                format!("https://github.com/org-{}/{topic_a}-{i}", i % 500),
                SourceKind::GitHub,
                vec!["github".to_string(), topic_a.to_string(), "code".to_string()],
            )
        } else if bucket < 80 {
            (
                format!("https://docs.example.org/{topic_a}/{topic_b}/{i}"),
                SourceKind::Docs,
                vec!["docs".to_string(), topic_a.to_string()],
            )
        } else if bucket < 88 {
            (
                format!("https://arxiv.org/abs/2612.{:05}", i % 99_999),
                SourceKind::Paper,
                vec!["paper".to_string(), topic_a.to_string()],
            )
        } else if bucket < 94 {
            (
                format!("https://news.ycombinator.com/item?id={}", 40_000_000 + i),
                SourceKind::News,
                vec!["hn".to_string(), topic_a.to_string()],
            )
        } else {
            (
                format!("https://site-{}.example.com/{topic_a}/{topic_b}/{i}", i % 2_000),
                SourceKind::Web,
                vec!["web".to_string(), topic_a.to_string()],
            )
        };
        if !tags.iter().any(|t| t == topic_b) {
            tags.push(topic_b.to_string());
        }
        let title = format!("{topic_a} {topic_b}: {problem}");
        out.push(MapRecord::new(
            url,
            title,
            snippet,
            tags,
            Some(source),
            score,
            base_ts + (i as u64 % 86_400),
        ));
    }
    out
}

/// Generate a realistic incremental scan wave with `new_count` fresh records, `updated_count`
/// modified records from `existing`, and unchanged carry-overs to verify versioned delta commits.
pub fn generate_wave_delta(
    existing: &[MapRecord],
    new_count: usize,
    updated_count: usize,
    wave_seed: u64,
) -> Vec<MapRecord> {
    let mut wave = generate_public_web_corpus(new_count, wave_seed.wrapping_mul(131) + 17);
    let offset = existing.len();
    for (idx, rec) in wave.iter_mut().enumerate() {
        rec.url = format!("{}/w{wave_seed}/{}", rec.url.trim_end_matches('/'), offset + idx);
        rec.recompute_hash();
    }

    let step = (existing.len() / updated_count.max(1)).max(1);
    let mut added_updates = 0usize;
    for i in (0..existing.len()).step_by(step) {
        if added_updates >= updated_count {
            break;
        }
        let mut modified = existing[i].clone();
        modified.score = modified.score.saturating_add(17 + (wave_seed as u32 % 50));
        modified.snippet = format!("{} [rev-{wave_seed}]", modified.snippet);
        modified.updated_at = modified.updated_at.saturating_add(wave_seed * 60);
        modified.recompute_hash();
        wave.push(modified);
        added_updates += 1;
    }

    wave
}

fn find_matching_brace(s: &str, open_idx: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;
    for (off, ch) in s[open_idx..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_str {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_str = !in_str;
            continue;
        }
        if !in_str {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth -= 1;
                if depth == 0 {
                    return Some(open_idx + off + 1);
                }
            }
        }
    }
    None
}

fn extract_xml_tag(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let s = block.find(&open)? + open.len();
    let e = block[s..].find(&close)?;
    let raw = block[s..s + e].trim();
    let inner = raw
        .strip_prefix("<![CDATA[")
        .and_then(|x| x.strip_suffix("]]>"))
        .unwrap_or(raw);
    Some(inner.to_string())
}

fn decode_xml_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn json_str(src: &str, key: &str) -> Option<String> {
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

fn json_u64(src: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let pos = src.find(&needle)?;
    let rest = src[pos + needle.len()..].trim_start().strip_prefix(':')?.trim_start();
    let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    num.parse().ok()
}
