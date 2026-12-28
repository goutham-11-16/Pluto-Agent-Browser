//! Pluto Map — Versioned, ultra-fast in-memory Internet Map & Knowledge Index.
//!
//! Zero external dependencies (pure Rust 2024 `std`). Designed so AI agents and humans
//! can map public web records (Reddit threads, GitHub repos, Stack Overflow Q&A, Docs,
//! Common Crawl CDX lines, RSS/sitemaps, NDJSON dumps), commit immutable versioned deltas
//! after every scan, time-travel between map versions, and retrieve the best code/solution
//! records in microseconds.
//!
//! Includes three selectable indexing/search engines so performance gains are measurable:
//! - [`ScanMode::NaiveLinear`] — Baseline linear scan with per-query lowercasing.
//! - [`ScanMode::InvertedIndex`] — Single-threaded FNV-1a `HashMap<u64, Vec<u32>>` postings.
//! - [`ScanMode::CompactParallel`] — Multi-core `std::thread::scope` sharded ingestion,
//!   flat CSR posting arena (`offsets` + contiguous `doc_ids`), zero-alloc ASCII tokenizer,
//!   rarest-first posting intersection, partial top-K selection, and binary delta commits.

pub mod importers;
pub mod index;
pub mod store;

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub use importers::{
    auto_ingest_file, generate_public_web_corpus, generate_wave_delta, ingest_cdx_file,
    ingest_cdx_str, ingest_ndjson_file, ingest_ndjson_str, ingest_reddit_json,
    ingest_sitemap_or_rss_xml,
};
pub use index::{IndexStats, MapIndex};
pub use store::{MapStore, MapVersion, VersionDiff, VerifyReport};

/// Deterministic 64-bit FNV-1a hash (used for canonical URL hashes, content hashes, and tokens).
#[inline]
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Deterministic 64-bit FNV-1a hash over ASCII-lowercased bytes (zero allocation).
#[inline]
pub fn fnv1a64_ascii_lower(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        let lb = b.to_ascii_lowercase();
        h ^= u64::from(lb);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Fast non-cryptographic hasher for `HashMap<u64, _>` keys that are already FNV-1a hashed.
#[derive(Clone, Copy, Default)]
pub struct FastMixBuildHasher {
    seed: u64,
}

impl FastMixBuildHasher {
    pub fn with_seed(seed: u64) -> Self {
        Self { seed }
    }

    pub fn from_runtime_seed() -> Self {
        use std::collections::hash_map::RandomState;
        let rs = RandomState::new();
        let mut h = rs.build_hasher();
        h.write_u64(0x9e37_79b9_7f4a_7c15);
        Self { seed: h.finish() }
    }
}

pub struct FastMixHasher {
    state: u64,
}

impl Hasher for FastMixHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.state ^= u64::from(b);
            self.state = self.state.wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        let mut x = i ^ self.state;
        x = x.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        x ^= x >> 32;
        self.state = x;
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.write_u64(u64::from(i));
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.write_u64(i as u64);
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.state
    }
}

impl BuildHasher for FastMixBuildHasher {
    type Hasher = FastMixHasher;

    #[inline]
    fn build_hasher(&self) -> Self::Hasher {
        FastMixHasher { state: self.seed }
    }
}

pub type FastMap<K, V> = HashMap<K, V, FastMixBuildHasher>;

pub fn new_fast_map<K, V>(capacity: usize) -> FastMap<K, V> {
    FastMap::with_capacity_and_hasher(capacity, FastMixBuildHasher::from_runtime_seed())
}

/// Source classification used to rank community-verified code & solutions (e.g. Reddit, SO, GitHub).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
#[repr(u8)]
pub enum SourceKind {
    Web = 0,
    Reddit = 1,
    GitHub = 2,
    StackOverflow = 3,
    Docs = 4,
    News = 5,
    Paper = 6,
    Other = 7,
}

impl SourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Reddit => "reddit",
            Self::GitHub => "github",
            Self::StackOverflow => "stackoverflow",
            Self::Docs => "docs",
            Self::News => "news",
            Self::Paper => "paper",
            Self::Other => "other",
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Reddit,
            2 => Self::GitHub,
            3 => Self::StackOverflow,
            4 => Self::Docs,
            5 => Self::News,
            6 => Self::Paper,
            7 => Self::Other,
            _ => Self::Web,
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "reddit" | "r" => Self::Reddit,
            "github" | "gh" => Self::GitHub,
            "stackoverflow" | "so" | "stackexchange" => Self::StackOverflow,
            "docs" | "doc" | "mdn" | "documentation" => Self::Docs,
            "news" | "hn" | "hackernews" => Self::News,
            "paper" | "arxiv" | "research" => Self::Paper,
            "other" => Self::Other,
            _ => Self::Web,
        }
    }

    /// Infer source classification from a domain or URL.
    pub fn from_domain(domain: &str) -> Self {
        let d = domain.to_ascii_lowercase();
        if d.contains("reddit.com") || d.contains("redd.it") {
            Self::Reddit
        } else if d.contains("github.com") || d.contains("raw.githubusercontent.com") {
            Self::GitHub
        } else if d.contains("stackoverflow.com")
            || d.contains("stackexchange.com")
            || d.contains("serverfault.com")
            || d.contains("superuser.com")
        {
            Self::StackOverflow
        } else if d.contains("docs.")
            || d.contains("developer.mozilla.org")
            || d.contains("doc.rust-lang.org")
            || d.contains("kubernetes.io")
            || d.contains("python.org")
        {
            Self::Docs
        } else if d.contains("arxiv.org") || d.contains("acm.org") || d.contains("ieee.org") {
            Self::Paper
        } else if d.contains("news.ycombinator.com") || d.contains("reuters.com") {
            Self::News
        } else {
            Self::Web
        }
    }

    /// Ranking prior rewarding proven code/solution hubs like Reddit, Stack Overflow, GitHub & Docs.
    #[inline]
    pub fn solution_boost(self) -> f32 {
        match self {
            Self::Reddit => 1.45,
            Self::StackOverflow => 1.40,
            Self::GitHub => 1.35,
            Self::Docs => 1.30,
            Self::Paper => 1.15,
            Self::News => 1.05,
            Self::Web | Self::Other => 1.0,
        }
    }
}

/// Indexing & search engine mode (lets Pluto measure v1 -> v2 -> v3 -> v4 speedups honestly).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub enum ScanMode {
    /// v1 baseline: linear scan with per-query string allocation and naive substring search.
    NaiveLinear,
    /// v2: single-threaded HashMap<u64, Vec<u32>> inverted index with sorted postings.
    InvertedIndex,
    /// v3: parallel sharded full-rebuild CSR posting arena with rarest-first intersection.
    CompactParallel,
    /// v4 flagship: incremental LSM-style delta CSR segments + 8-byte SoA DocMeta + zero-clone commits + inline top-K.
    #[default]
    IncrementalLsm,
}

impl ScanMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NaiveLinear => "naive",
            Self::InvertedIndex => "inverted",
            Self::CompactParallel => "compact",
            Self::IncrementalLsm => "lsm",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "naive" | "linear" | "v1" => Self::NaiveLinear,
            "inverted" | "v2" => Self::InvertedIndex,
            "compact" | "v3" => Self::CompactParallel,
            _ => Self::IncrementalLsm,
        }
    }
}

/// A single mapped internet record stored inside Pluto's fast-memory map.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MapRecord {
    pub url_hash: u64,
    pub url: String,
    pub domain: String,
    pub title: String,
    pub snippet: String,
    pub tags: Vec<String>,
    pub source: SourceKind,
    pub score: u32,
    pub has_code: bool,
    pub content_hash: u64,
    pub updated_at: u64,
}

impl MapRecord {
    /// Build a new record with canonical `url_hash`, extracted `domain`, auto-detected `source`, `has_code`, and `content_hash`.
    pub fn new(
        url: impl Into<String>,
        title: impl Into<String>,
        snippet: impl Into<String>,
        tags: Vec<String>,
        source_hint: Option<SourceKind>,
        score: u32,
        updated_at: u64,
    ) -> Self {
        let url = url.into();
        let title = title.into();
        let snippet = snippet.into();
        let domain = extract_domain(&url);
        let source = source_hint.unwrap_or_else(|| SourceKind::from_domain(&domain));
        let has_code = detect_code_snippet(&title, &snippet, &tags);
        let url_hash = fnv1a64(url.as_bytes());
        let content_hash = compute_content_hash(&title, &snippet, &tags, source, score, has_code);
        Self {
            url_hash,
            url,
            domain,
            title,
            snippet,
            tags,
            source,
            score,
            has_code,
            content_hash,
            updated_at,
        }
    }

    /// Recompute `content_hash` after mutation.
    pub fn recompute_hash(&mut self) {
        self.url_hash = fnv1a64(self.url.as_bytes());
        self.content_hash =
            compute_content_hash(&self.title, &self.snippet, &self.tags, self.source, self.score, self.has_code);
    }
}

#[inline]
fn compute_content_hash(
    title: &str,
    snippet: &str,
    tags: &[String],
    source: SourceKind,
    score: u32,
    has_code: bool,
) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in title.bytes().chain([0u8]).chain(snippet.bytes()).chain([0u8]) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for t in tags {
        for b in t.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h ^= u64::from(source as u8);
    h = h.wrapping_mul(0x0000_0100_0000_01b3);
    h ^= u64::from(score);
    h = h.wrapping_mul(0x0000_0100_0000_01b3);
    h ^= u64::from(u8::from(has_code));
    h.wrapping_mul(0x0000_0100_0000_01b3)
}

/// Extract host/domain from a URL without heap regexes.
pub fn extract_domain(url: &str) -> String {
    let rest = url
        .split_once("://")
        .map_or(url, |(_, after)| after);
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    host.strip_prefix("www.")
        .unwrap_or(host)
        .to_ascii_lowercase()
}

/// Fast heuristic detecting whether a record likely contains code/commands/solutions.
pub fn detect_code_snippet(title: &str, snippet: &str, tags: &[String]) -> bool {
    if tags.iter().any(|t| {
        matches!(
            t.to_ascii_lowercase().as_str(),
            "code" | "rust" | "python" | "js" | "ts" | "go" | "cpp" | "c" | "java" | "sql" | "bash" | "fix" | "patch"
        )
    }) {
        return true;
    }
    let bytes = snippet.as_bytes();
    let has_syntax = bytes.windows(2).any(|w| {
        matches!(
            w,
            b"::" | b"->" | b"=>" | b"```" | b"fn" | b"==" | b"!=" | b"()" | b"{}"
        )
    }) || snippet.contains("def ")
        || snippet.contains("async ")
        || snippet.contains("impl ")
        || snippet.contains("struct ")
        || snippet.contains("SELECT ")
        || snippet.contains("curl ")
        || snippet.contains("cargo ")
        || snippet.contains("git ");
    has_syntax || title.contains("fix") || title.contains("code") || title.contains("error")
}

/// Search query with optional filters (`source`, `domain`, `code_only`).
#[derive(Clone, Debug, Default)]
pub struct SearchQuery {
    pub text: String,
    pub source: Option<SourceKind>,
    pub domain: Option<String>,
    pub code_only: bool,
    pub limit: usize,
}

impl SearchQuery {
    pub fn parse(raw: &str, default_limit: usize) -> Self {
        let mut q = Self {
            limit: default_limit.clamp(1, 200),
            ..Default::default()
        };
        let mut terms = Vec::new();
        for part in raw.split_whitespace() {
            if let Some(s) = part.strip_prefix("source:") {
                if !s.eq_ignore_ascii_case("all") {
                    q.source = Some(SourceKind::parse(s));
                }
            } else if let Some(d) = part.strip_prefix("site:").or_else(|| part.strip_prefix("domain:")) {
                if !d.is_empty() {
                    q.domain = Some(d.to_ascii_lowercase());
                }
            } else if part.eq_ignore_ascii_case("code:true") || part.eq_ignore_ascii_case("has:code") {
                q.code_only = true;
            } else {
                terms.push(part);
            }
        }
        q.text = terms.join(" ");
        q
    }
}

/// Ranked hit returned from fast-memory map search.
#[derive(Clone, Debug)]
pub struct SearchHit {
    pub doc_id: u32,
    pub relevance: f32,
    pub url: String,
    pub domain: String,
    pub title: String,
    pub snippet: String,
    pub source: SourceKind,
    pub score: u32,
    pub has_code: bool,
}

/// High-level summary of a single scan + commit cycle.
#[derive(Clone, Debug)]
pub struct ScanReport {
    pub mode: ScanMode,
    pub version: MapVersion,
    pub records_in_wave: usize,
    pub scan_and_merge_ms: f64,
    pub index_build_ms: f64,
    pub commit_ms: f64,
    pub total_ms: f64,
    pub throughput_rec_per_sec: f64,
    pub index_stats: IndexStats,
}

impl ScanReport {
    pub fn to_json(&self) -> String {
        format!(
            concat!(
                "{{\"mode\":\"{}\",\"version\":{},\"parent\":{},\"label\":\"{}\",",
                "\"recordsInWave\":{},\"totalRecords\":{},\"added\":{},\"updated\":{},\"unchanged\":{},",
                "\"scanMergeMs\":{:.3},\"indexBuildMs\":{:.3},\"commitMs\":{:.3},\"totalMs\":{:.3},",
                "\"throughputRecPerSec\":{:.1},\"bytesWritten\":{},\"merkleHash\":\"{:016x}\",",
                "\"uniqueTokens\":{},\"totalPostings\":{},\"estMemoryBytes\":{}}}"
            ),
            self.mode.as_str(),
            self.version.version,
            self.version.parent_version,
            json_escape(&self.version.label),
            self.records_in_wave,
            self.version.total_records,
            self.version.added,
            self.version.updated,
            self.version.unchanged,
            self.scan_and_merge_ms,
            self.index_build_ms,
            self.commit_ms,
            self.total_ms,
            self.throughput_rec_per_sec,
            self.version.bytes_written,
            self.version.merkle_hash,
            self.index_stats.unique_tokens,
            self.index_stats.total_postings,
            self.index_stats.est_memory_bytes,
        )
    }
}

/// Zero-allocation ASCII tokenizer emitting deduplicated FNV-1a token hashes.
/// Preserves programming tokens like `c++`, `c#`, `e0382`, `utf-8`, `async`, `tokio`.
pub fn tokenize_hashes_into(text: &str, out: &mut Vec<u64>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && !is_token_byte(bytes[i]) {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && is_token_byte(bytes[i]) {
            i += 1;
        }
        let raw = &bytes[start..i];
        // Trim leading/trailing punctuation-only chars like '+' or '-' unless part of c++/c#
        let trimmed = trim_token(raw);
        if trimmed.len() < 2 {
            continue;
        }
        if is_stopword(trimmed) {
            continue;
        }
        let norm = normalize_ascii_plural(trimmed);
        out.push(fnv1a64_ascii_lower(norm));
    }
}

/// Conservative ASCII plural stripping so queries like "slice" match "slices" without mangling "redis"/"class"/"docs".
#[inline]
fn normalize_ascii_plural(tok: &[u8]) -> &[u8] {
    if tok.len() >= 5 && tok[tok.len() - 1].eq_ignore_ascii_case(&b's') {
        let prev = tok[tok.len() - 2].to_ascii_lowercase();
        if !matches!(prev, b's' | b'u' | b'i' | b'o') {
            return &tok[..tok.len() - 1];
        }
    }
    tok
}

#[inline]
fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'+' || b == b'#' || b == b'-'
}

#[inline]
fn trim_token(mut s: &[u8]) -> &[u8] {
    while let Some(&first) = s.first() {
        if first == b'-' || first == b'_' {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = s.last() {
        if last == b'-' || last == b'_' {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

#[inline]
fn is_stopword(tok: &[u8]) -> bool {
    match tok.len() {
        2 => matches!(
            (tok[0].to_ascii_lowercase(), tok[1].to_ascii_lowercase()),
            (b'i', b'n')
                | (b'o', b'n')
                | (b't', b'o')
                | (b'o', b'f')
                | (b'i', b's')
                | (b'a', b't')
                | (b'b', b'y')
                | (b'o', b'r')
                | (b'a', b'n')
                | (b'i', b't')
                | (b'b', b'e')
                | (b'a', b's')
        ),
        3 => {
            let a = [
                tok[0].to_ascii_lowercase(),
                tok[1].to_ascii_lowercase(),
                tok[2].to_ascii_lowercase(),
            ];
            matches!(
                &a,
                b"the" | b"and" | b"for" | b"not" | b"are" | b"but" | b"was" | b"has" | b"its" | b"can" | b"use"
            )
        }
        4 => {
            let a = [
                tok[0].to_ascii_lowercase(),
                tok[1].to_ascii_lowercase(),
                tok[2].to_ascii_lowercase(),
                tok[3].to_ascii_lowercase(),
            ];
            matches!(&a, b"with" | b"from" | b"that" | b"this" | b"have" | b"your" | b"into" | b"when")
        }
        _ => false,
    }
}

/// High-level facade uniting records, fast-memory search index, and versioned disk commits.
pub struct InternetMap {
    pub store: MapStore,
    pub records: Vec<MapRecord>,
    pub url_to_doc: FastMap<u64, u32>,
    pub index: MapIndex,
    pub mode: ScanMode,
    pub current_version: u64,
}

impl InternetMap {
    /// Create or open a versioned Internet Map rooted at `dir`.
    /// When `dir` is `None`, operates purely in memory (benchmarks / unit tests).
    pub fn open(dir: Option<PathBuf>, mode: ScanMode) -> std::io::Result<Self> {
        let store = MapStore::new(dir)?;
        let mut map = Self {
            store,
            records: Vec::new(),
            url_to_doc: new_fast_map(0),
            index: MapIndex::new(mode),
            mode,
            current_version: 0,
        };
        if let Some(latest) = map.store.versions().last().map(|v| v.version) {
            let _ = map.checkout_version(latest);
        }
        Ok(map)
    }

    /// Default persistent map directory (`~/.local/share/pluto/map` or `$HOME/.pluto/map`).
    pub fn default_dir() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("pluto").join("map");
            }
        }
        if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
            return PathBuf::from(home).join(".pluto").join("map");
        }
        PathBuf::from(".pluto-map")
    }

    /// Switch the search/index engine mode and rebuild the in-memory index.
    pub fn set_mode(&mut self, mode: ScanMode) {
        self.mode = mode;
        self.index = MapIndex::build(&self.records, mode);
    }

    /// Scan a wave of records into the map, rebuild the optimal index, and commit a new version.
    pub fn scan_and_commit(&mut self, incoming: Vec<MapRecord>, label: impl Into<String>) -> std::io::Result<ScanReport> {
        let label = label.into();
        let total_t0 = Instant::now();
        let records_in_wave = incoming.len();

        // Phase 1: Deduplicate & merge by canonical URL hash (O(1) lookup, zero record clones).
        let merge_t0 = Instant::now();
        let mut added = 0u64;
        let mut updated = 0u64;
        let mut unchanged = 0u64;
        let mut changed_ids: Vec<u32> = Vec::with_capacity(incoming.len());
        self.url_to_doc.reserve(incoming.len());
        self.records.reserve(incoming.len());

        for rec in incoming {
            if let Some(&doc_id) = self.url_to_doc.get(&rec.url_hash) {
                let existing = &mut self.records[doc_id as usize];
                if existing.content_hash != rec.content_hash {
                    *existing = rec;
                    updated += 1;
                    changed_ids.push(doc_id);
                } else {
                    unchanged += 1;
                }
            } else {
                let doc_id = self.records.len() as u32;
                self.url_to_doc.insert(rec.url_hash, doc_id);
                self.records.push(rec);
                changed_ids.push(doc_id);
                added += 1;
            }
        }
        let scan_and_merge_ms = merge_t0.elapsed().as_secs_f64() * 1000.0;

        // Phase 2: Build or incrementally update the fast-memory search index.
        let idx_t0 = Instant::now();
        if self.mode == ScanMode::IncrementalLsm && !self.index.is_empty() {
            self.index.apply_delta(&self.records, &changed_ids);
        } else {
            self.index = MapIndex::build(&self.records, self.mode);
        }
        let index_build_ms = idx_t0.elapsed().as_secs_f64() * 1000.0;

        // Phase 3: Commit immutable versioned delta (or TSV in naive v1 mode).
        let commit_t0 = Instant::now();
        let version = self.store.commit_version(
            self.mode,
            &label,
            &self.records,
            &changed_ids,
            added,
            updated,
            unchanged,
            scan_and_merge_ms + index_build_ms,
        )?;
        let commit_ms = commit_t0.elapsed().as_secs_f64() * 1000.0;
        self.current_version = version.version;

        let total_ms = total_t0.elapsed().as_secs_f64() * 1000.0;
        let throughput = if total_ms > 0.0 {
            (records_in_wave as f64) / (total_ms / 1000.0)
        } else {
            0.0
        };

        Ok(ScanReport {
            mode: self.mode,
            version,
            records_in_wave,
            scan_and_merge_ms,
            index_build_ms,
            commit_ms,
            total_ms,
            throughput_rec_per_sec: throughput,
            index_stats: self.index.stats(&self.records),
        })
    }

    /// Time-travel to any committed map version and rebuild the fast-memory index.
    pub fn checkout_version(&mut self, version: u64) -> std::io::Result<usize> {
        let loaded = self.store.load_version(version)?;
        let mut url_to_doc = new_fast_map(loaded.len());
        for (i, r) in loaded.iter().enumerate() {
            url_to_doc.insert(r.url_hash, i as u32);
        }
        self.records = loaded;
        self.url_to_doc = url_to_doc;
        self.index = MapIndex::build(&self.records, self.mode);
        self.current_version = version;
        Ok(self.records.len())
    }

    /// Fast exact O(1) lookup by URL.
    #[inline]
    pub fn get_by_url(&self, url: &str) -> Option<&MapRecord> {
        let h = fnv1a64(url.as_bytes());
        self.url_to_doc.get(&h).map(|&id| &self.records[id as usize])
    }

    /// Execute an optimal ranked search query across the in-memory Internet Map.
    pub fn search(&self, query: &SearchQuery) -> Vec<SearchHit> {
        self.index.search(&self.records, query)
    }

    /// Ingest a real public-record file (NDJSON, Common Crawl CDX, RSS/Sitemap XML, or Reddit JSON).
    pub fn ingest_file(&mut self, path: &Path, label: Option<&str>) -> std::io::Result<ScanReport> {
        let records = auto_ingest_file(path)?;
        let fallback = format!(
            "ingest:{}",
            path.file_name().and_then(|s| s.to_str()).unwrap_or("file")
        );
        self.scan_and_commit(records, label.unwrap_or(&fallback))
    }

    /// JSON summary of current map memory & version state.
    pub fn stats_json(&self) -> String {
        let st = self.index.stats(&self.records);
        let reddit = self.records.iter().filter(|r| r.source == SourceKind::Reddit).count();
        let github = self.records.iter().filter(|r| r.source == SourceKind::GitHub).count();
        let so = self.records.iter().filter(|r| r.source == SourceKind::StackOverflow).count();
        let code_docs = self.records.iter().filter(|r| r.has_code).count();
        format!(
            concat!(
                "{{\"mode\":\"{}\",\"currentVersion\":{},\"totalVersions\":{},",
                "\"totalRecords\":{},\"redditRecords\":{},\"githubRecords\":{},\"stackOverflowRecords\":{},\"codeRecords\":{},",
                "\"uniqueTokens\":{},\"totalPostings\":{},\"estMemoryBytes\":{}}}"
            ),
            self.mode.as_str(),
            self.current_version,
            self.store.versions().len(),
            self.records.len(),
            reddit,
            github,
            so,
            code_docs,
            st.unique_tokens,
            st.total_postings,
            st.est_memory_bytes,
        )
    }
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Minimal JSON string escaper so `pluto-map` has zero external deps.
pub fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v1_v2_v3_engines_agree_and_rank_reddit_code_first() {
        let mut corpus = generate_public_web_corpus(5_000, 42);
        corpus.push(MapRecord::new(
            "https://www.reddit.com/r/rust/comments/abc123/zero_copy_parser_solution/",
            "Zero-copy parser solution in Rust using slices",
            "fn parse_fast<'a>(buf: &'a [u8]) -> &'a [u8] { buf }",
            vec!["rust".into(), "code".into(), "parser".into()],
            Some(SourceKind::Reddit),
            9800,
            1_760_000_000,
        ));

        let q = SearchQuery::parse("zero-copy parser slice source:reddit code:true", 5);
        for mode in [
            ScanMode::NaiveLinear,
            ScanMode::InvertedIndex,
            ScanMode::CompactParallel,
            ScanMode::IncrementalLsm,
        ] {
            let mut map = InternetMap::open(None, mode).unwrap();
            let report = map.scan_and_commit(corpus.clone(), "test").unwrap();
            assert_eq!(report.version.total_records as usize, corpus.len());
            let hits = map.search(&q);
            assert!(!hits.is_empty(), "mode {mode:?} returned no hits");
            assert!(hits[0].url.contains("reddit.com/r/rust"));
            assert!(hits[0].has_code);
        }
    }

    #[test]
    fn versioned_delta_commits_checkout_diff_and_integrity() {
        let tmp = std::env::temp_dir().join(format!("pluto_map_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let mut map = InternetMap::open(Some(tmp.clone()), ScanMode::CompactParallel).unwrap();

        let wave1 = generate_public_web_corpus(500, 7);
        let r1 = map.scan_and_commit(wave1.clone(), "wave-1").unwrap();
        assert_eq!(r1.version.version, 1);
        assert_eq!(r1.version.added, 500);

        let wave2 = generate_wave_delta(&wave1, 100, 50, 99);
        let r2 = map.scan_and_commit(wave2, "wave-2").unwrap();
        assert_eq!(r2.version.version, 2);
        assert_eq!(r2.version.added, 100);
        assert_eq!(r2.version.updated, 50);
        assert_eq!(r2.version.total_records, 600);

        let diff = map.store.diff_versions(1, 2).unwrap();
        assert_eq!(diff.added, 100);
        assert_eq!(diff.updated, 50);

        let verify = map.store.verify_integrity();
        assert!(verify.ok, "integrity failed: {:?}", verify.error);

        let count_v1 = map.checkout_version(1).unwrap();
        assert_eq!(count_v1, 500);

        let count_v2 = map.checkout_version(2).unwrap();
        assert_eq!(count_v2, 600);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn importers_parse_reddit_ndjson_cdx_and_sitemap() {
        let reddit = r#"{"data":{"children":[{"data":{"title":"Fast async Rust fix","permalink":"/r/rust/comments/xyz/fast_async/","selftext":"tokio::spawn(async move { Ok(()) })","score":420,"subreddit":"rust"}}]}}"#;
        let recs = ingest_reddit_json(reddit);
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].source, SourceKind::Reddit);
        assert!(recs[0].has_code);

        let ndjson = "{\"url\":\"https://stackoverflow.com/q/1\",\"title\":\"Borrow checker fix\",\"snippet\":\"fn main() {}\",\"score\":99}\n";
        let nrecs = ingest_ndjson_str(ndjson);
        assert_eq!(nrecs.len(), 1);
        assert_eq!(nrecs[0].source, SourceKind::StackOverflow);

        let cdx = "org,rust-lang,doc)/book 20261201000000 {\"url\":\"https://doc.rust-lang.org/book/\",\"status\":\"200\",\"mime\":\"text/html\"}\n";
        let crecs = ingest_cdx_str(cdx);
        assert_eq!(crecs.len(), 1);
        assert_eq!(crecs[0].source, SourceKind::Docs);

        let xml = "<rss><channel><item><title>Go concurrency pattern</title><link>https://github.com/org/repo</link><description>select { case x := &lt;-ch: }</description></item></channel></rss>";
        let xrecs = ingest_sitemap_or_rss_xml(xml);
        assert_eq!(xrecs.len(), 1);
        assert_eq!(xrecs[0].source, SourceKind::GitHub);
    }
}
