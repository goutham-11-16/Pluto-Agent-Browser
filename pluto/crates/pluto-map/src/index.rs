//! Multi-generation fast-memory search & indexing engines for Pluto Internet Map.
//!
//! - [`ScanMode::NaiveLinear`] (v1): linear substring scan with per-query lowercasing.
//! - [`ScanMode::InvertedIndex`] (v2): single-threaded `HashMap<u64, Vec<u32>>` postings.
//! - [`ScanMode::CompactParallel`] (v3): parallel `std::thread::scope` full-rebuild CSR arena.
//! - [`ScanMode::IncrementalLsm`] (v4 flagship): incremental delta CSR segments (zero full rebuild
//!   on scan waves!), 8-byte SoA `DocMeta` (`score`, `source`, `has_code`, `latest_seg`) for
//!   L1-cache-friendly scoring, single-pass slot scatter, rarest-first galloping intersection,
//!   and zero-allocation inline top-K selection.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::thread;

use crate::{
    FastMap, MapRecord, ScanMode, SearchHit, SearchQuery, SourceKind, new_fast_map,
    tokenize_hashes_into,
};

/// Memory and structural telemetry for the active search index.
#[derive(Clone, Copy, Debug, Default)]
pub struct IndexStats {
    pub unique_tokens: usize,
    pub total_postings: usize,
    pub est_memory_bytes: usize,
}

/// Packed 8-byte document metadata (`8 docs / cache line`) avoiding cold `MapRecord` jumps during scoring.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct DocMeta {
    score: u32,
    /// Bits `0..=6` = `SourceKind`, bit `7` = `has_code`.
    source_code: u8,
    _pad: u8,
    /// Latest segment index holding the live version of this `doc_id` (tombstones older versions in O(1)!).
    latest_seg: u16,
}

impl DocMeta {
    #[inline]
    fn from_record(rec: &MapRecord, seg_id: u16) -> Self {
        Self {
            score: rec.score,
            source_code: (rec.source as u8) | (u8::from(rec.has_code) << 7),
            _pad: 0,
            latest_seg: seg_id,
        }
    }

    #[inline]
    fn source(self) -> SourceKind {
        SourceKind::from_u8(self.source_code & 0x7f)
    }

    #[inline]
    fn has_code(self) -> bool {
        (self.source_code & 0x80) != 0
    }
}

/// Single immutable CSR inverted-index segment.
struct CsrSegment {
    token_to_slot: FastMap<u64, u32>,
    offsets: Vec<u32>,
    flat_postings: Vec<u32>,
}

impl CsrSegment {
    #[inline]
    fn posting_list(&self, tok: u64) -> Option<&[u32]> {
        let &slot = self.token_to_slot.get(&tok)?;
        let start = self.offsets[slot as usize] as usize;
        let end = self.offsets[slot as usize + 1] as usize;
        Some(&self.flat_postings[start..end])
    }

    fn est_bytes(&self) -> usize {
        self.token_to_slot.len() * (8 + 4 + 8)
            + self.offsets.len() * std::mem::size_of::<u32>()
            + self.flat_postings.len() * std::mem::size_of::<u32>()
    }
}

enum IndexBackend {
    Naive,
    Inverted {
        postings: HashMap<u64, Vec<u32>>,
    },
    CompactCsr(CsrSegment),
    IncrementalLsm {
        segments: Vec<CsrSegment>,
        doc_meta: Vec<DocMeta>,
    },
}

/// Unified index handle supporting all four benchmarkable generations.
pub struct MapIndex {
    pub mode: ScanMode,
    backend: IndexBackend,
}

impl MapIndex {
    pub fn new(mode: ScanMode) -> Self {
        let backend = match mode {
            ScanMode::NaiveLinear => IndexBackend::Naive,
            ScanMode::InvertedIndex => IndexBackend::Inverted {
                postings: HashMap::new(),
            },
            ScanMode::CompactParallel => IndexBackend::CompactCsr(CsrSegment {
                token_to_slot: new_fast_map(0),
                offsets: vec![0],
                flat_postings: Vec::new(),
            }),
            ScanMode::IncrementalLsm => IndexBackend::IncrementalLsm {
                segments: Vec::new(),
                doc_meta: Vec::new(),
            },
        };
        Self { mode, backend }
    }

    pub fn is_empty(&self) -> bool {
        match &self.backend {
            IndexBackend::Naive => true,
            IndexBackend::Inverted { postings } => postings.is_empty(),
            IndexBackend::CompactCsr(seg) => seg.flat_postings.is_empty(),
            IndexBackend::IncrementalLsm { segments, .. } => segments.is_empty(),
        }
    }

    pub fn build(records: &[MapRecord], mode: ScanMode) -> Self {
        let backend = match mode {
            ScanMode::NaiveLinear => IndexBackend::Naive,
            ScanMode::InvertedIndex => build_inverted_v2(records),
            ScanMode::CompactParallel => {
                let ids: Vec<u32> = (0..records.len() as u32).collect();
                IndexBackend::CompactCsr(build_csr_segment(records, &ids, false))
            }
            ScanMode::IncrementalLsm => {
                let mut doc_meta = Vec::with_capacity(records.len());
                for rec in records {
                    doc_meta.push(DocMeta::from_record(rec, 0));
                }
                let seg = build_csr_all_single_pass(records);
                IndexBackend::IncrementalLsm {
                    segments: vec![seg],
                    doc_meta,
                }
            }
        };
        Self { mode, backend }
    }

    /// Incrementally index only the added or updated `changed_ids` as a new CSR segment (v4).
    /// Existing unchanged documents are never re-tokenized!
    pub fn apply_delta(&mut self, records: &[MapRecord], changed_ids: &[u32]) {
        if changed_ids.is_empty() {
            return;
        }
        let IndexBackend::IncrementalLsm { segments, doc_meta } = &mut self.backend else {
            *self = Self::build(records, self.mode);
            return;
        };

        // Compact into one fresh segment if segment count grows too large.
        if segments.len() >= 16 || segments.len() >= (u16::MAX as usize - 1) {
            *self = Self::build(records, ScanMode::IncrementalLsm);
            return;
        }

        let seg_id = segments.len() as u16;
        if doc_meta.len() < records.len() {
            doc_meta.resize(records.len(), DocMeta::default());
        }
        for &doc_id in changed_ids {
            doc_meta[doc_id as usize] = DocMeta::from_record(&records[doc_id as usize], seg_id);
        }

        let mut sorted_ids = changed_ids.to_vec();
        sorted_ids.sort_unstable();
        sorted_ids.dedup();
        let seg = build_csr_segment(records, &sorted_ids, true);
        segments.push(seg);
    }

    pub fn stats(&self, records: &[MapRecord]) -> IndexStats {
        let records_bytes = records
            .iter()
            .map(|r| {
                std::mem::size_of::<MapRecord>()
                    + r.url.len()
                    + r.domain.len()
                    + r.title.len()
                    + r.snippet.len()
                    + r.tags.iter().map(|t| t.len() + 24).sum::<usize>()
            })
            .sum::<usize>();

        match &self.backend {
            IndexBackend::Naive => IndexStats {
                unique_tokens: 0,
                total_postings: 0,
                est_memory_bytes: records_bytes,
            },
            IndexBackend::Inverted { postings } => {
                let total_postings: usize = postings.values().map(Vec::len).sum();
                let idx_bytes =
                    postings.len() * (8 + 24 + 16) + total_postings * std::mem::size_of::<u32>();
                IndexStats {
                    unique_tokens: postings.len(),
                    total_postings,
                    est_memory_bytes: records_bytes + idx_bytes,
                }
            }
            IndexBackend::CompactCsr(seg) => IndexStats {
                unique_tokens: seg.token_to_slot.len(),
                total_postings: seg.flat_postings.len(),
                est_memory_bytes: records_bytes + seg.est_bytes(),
            },
            IndexBackend::IncrementalLsm { segments, doc_meta } => {
                let unique_tokens: usize = segments.iter().map(|s| s.token_to_slot.len()).sum();
                let total_postings: usize = segments.iter().map(|s| s.flat_postings.len()).sum();
                let idx_bytes: usize = segments.iter().map(CsrSegment::est_bytes).sum::<usize>()
                    + doc_meta.len() * std::mem::size_of::<DocMeta>();
                IndexStats {
                    unique_tokens,
                    total_postings,
                    est_memory_bytes: records_bytes + idx_bytes,
                }
            }
        }
    }

    pub fn search(&self, records: &[MapRecord], query: &SearchQuery) -> Vec<SearchHit> {
        let limit = query.limit.clamp(1, 200);
        if records.is_empty() {
            return Vec::new();
        }
        match &self.backend {
            IndexBackend::Naive => search_naive_v1(records, query, limit),
            IndexBackend::Inverted { postings } => {
                search_inverted_v2(records, postings, query, limit)
            }
            IndexBackend::CompactCsr(seg) => search_csr_v3(records, seg, query, limit),
            IndexBackend::IncrementalLsm { segments, doc_meta } => {
                search_lsm_v4(records, segments, doc_meta, query, limit)
            }
        }
    }
}

/// v2: single-threaded standard `HashMap<u64, Vec<u32>>`.
fn build_inverted_v2(records: &[MapRecord]) -> IndexBackend {
    let mut postings: HashMap<u64, Vec<u32>> = HashMap::with_capacity((records.len() / 2).max(64));
    let mut tokens = Vec::with_capacity(32);

    for (doc_id, rec) in records.iter().enumerate() {
        tokens.clear();
        tokenize_record(rec, &mut tokens);
        tokens.sort_unstable();
        tokens.dedup();
        let id = doc_id as u32;
        for &tok in &tokens {
            postings.entry(tok).or_default().push(id);
        }
    }
    IndexBackend::Inverted { postings }
}

/// Fast path for building a full CSR segment across contiguous `0..records.len()` using single-pass slot overwrite.
fn build_csr_all_single_pass(records: &[MapRecord]) -> CsrSegment {
    if records.is_empty() {
        return CsrSegment {
            token_to_slot: new_fast_map(0),
            offsets: vec![0],
            flat_postings: Vec::new(),
        };
    }

    let num_threads = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min((records.len() / 2_048).max(1))
        .min(16);

    let chunk_size = records.len().div_ceil(num_threads);
    let mut shard_pairs: Vec<Vec<(u64, u32)>> = if num_threads <= 1 {
        vec![tokenize_slice_shard(records, 0)]
    } else {
        thread::scope(|s| {
            let mut handles = Vec::with_capacity(num_threads);
            for (shard_idx, chunk) in records.chunks(chunk_size).enumerate() {
                let base_id = (shard_idx * chunk_size) as u32;
                handles.push(s.spawn(move || tokenize_slice_shard(chunk, base_id)));
            }
            handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
        })
    };

    assemble_csr_single_pass(&mut shard_pairs)
}

/// Build a CSR segment over an arbitrary sorted list of `doc_ids`.
fn build_csr_segment(records: &[MapRecord], sorted_doc_ids: &[u32], single_pass_slot: bool) -> CsrSegment {
    if sorted_doc_ids.is_empty() {
        return CsrSegment {
            token_to_slot: new_fast_map(0),
            offsets: vec![0],
            flat_postings: Vec::new(),
        };
    }

    let num_threads = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min((sorted_doc_ids.len() / 2_048).max(1))
        .min(16);

    let chunk_size = sorted_doc_ids.len().div_ceil(num_threads);
    let mut shard_pairs: Vec<Vec<(u64, u32)>> = if num_threads <= 1 {
        vec![tokenize_ids_shard(records, sorted_doc_ids)]
    } else {
        thread::scope(|s| {
            let mut handles = Vec::with_capacity(num_threads);
            for chunk in sorted_doc_ids.chunks(chunk_size) {
                handles.push(s.spawn(move || tokenize_ids_shard(records, chunk)));
            }
            handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
        })
    };

    if single_pass_slot {
        assemble_csr_single_pass(&mut shard_pairs)
    } else {
        assemble_csr_v3(&shard_pairs)
    }
}

/// v3 assembly (retains the extra lookup pass so v3 vs v4 speedup is measured fairly).
fn assemble_csr_v3(shard_pairs: &[Vec<(u64, u32)>]) -> CsrSegment {
    let total_pairs: usize = shard_pairs.iter().map(Vec::len).sum();
    let est_unique = (total_pairs / 6).max(64);
    let mut token_to_slot: FastMap<u64, u32> = new_fast_map(est_unique);
    let mut counts: Vec<u32> = Vec::with_capacity(est_unique);

    for shard in shard_pairs {
        for &(tok, _doc_id) in shard {
            if let Some(&slot) = token_to_slot.get(&tok) {
                counts[slot as usize] += 1;
            } else {
                let slot = counts.len() as u32;
                token_to_slot.insert(tok, slot);
                counts.push(1);
            }
        }
    }

    let mut offsets = Vec::with_capacity(counts.len() + 1);
    offsets.push(0u32);
    let mut running = 0u32;
    for &c in &counts {
        running = running.saturating_add(c);
        offsets.push(running);
    }

    let mut cursor = offsets[..counts.len()].to_vec();
    let mut flat_postings = vec![0u32; running as usize];
    for shard in shard_pairs {
        for &(tok, doc_id) in shard {
            let slot = token_to_slot[&tok] as usize;
            let pos = cursor[slot] as usize;
            if pos < flat_postings.len() {
                flat_postings[pos] = doc_id;
                cursor[slot] += 1;
            }
        }
    }

    CsrSegment {
        token_to_slot,
        offsets,
        flat_postings,
    }
}

/// v4 assembly: overwrites `pair.0` in-place with the assigned `slot` ID during counting,
/// eliminating the second HashMap lookup for every single posting!
fn assemble_csr_single_pass(shard_pairs: &mut [Vec<(u64, u32)>]) -> CsrSegment {
    let total_pairs: usize = shard_pairs.iter().map(Vec::len).sum();
    let est_unique = (total_pairs / 8).max(64);
    let mut token_to_slot: FastMap<u64, u32> = new_fast_map(est_unique);
    let mut counts: Vec<u32> = Vec::with_capacity(est_unique);

    for shard in shard_pairs.iter_mut() {
        for pair in shard.iter_mut() {
            let slot = if let Some(&s) = token_to_slot.get(&pair.0) {
                counts[s as usize] += 1;
                s
            } else {
                let s = counts.len() as u32;
                token_to_slot.insert(pair.0, s);
                counts.push(1);
                s
            };
            pair.0 = u64::from(slot);
        }
    }

    let mut offsets = Vec::with_capacity(counts.len() + 1);
    offsets.push(0u32);
    let mut running = 0u32;
    for &c in &counts {
        running = running.saturating_add(c);
        offsets.push(running);
    }

    let mut cursor = offsets[..counts.len()].to_vec();
    let mut flat_postings = vec![0u32; running as usize];
    for shard in shard_pairs.iter() {
        for &(slot, doc_id) in shard {
            let s = slot as usize;
            let pos = cursor[s] as usize;
            if pos < flat_postings.len() {
                flat_postings[pos] = doc_id;
                cursor[s] += 1;
            }
        }
    }

    CsrSegment {
        token_to_slot,
        offsets,
        flat_postings,
    }
}

fn tokenize_slice_shard(chunk: &[MapRecord], base_doc_id: u32) -> Vec<(u64, u32)> {
    let mut pairs = Vec::with_capacity(chunk.len() * 14);
    let mut tokens = Vec::with_capacity(32);
    for (local_idx, rec) in chunk.iter().enumerate() {
        tokens.clear();
        tokenize_record(rec, &mut tokens);
        tokens.sort_unstable();
        tokens.dedup();
        let doc_id = base_doc_id + local_idx as u32;
        for &tok in &tokens {
            pairs.push((tok, doc_id));
        }
    }
    pairs
}

fn tokenize_ids_shard(records: &[MapRecord], ids: &[u32]) -> Vec<(u64, u32)> {
    let mut pairs = Vec::with_capacity(ids.len() * 14);
    let mut tokens = Vec::with_capacity(32);
    for &doc_id in ids {
        tokens.clear();
        tokenize_record(&records[doc_id as usize], &mut tokens);
        tokens.sort_unstable();
        tokens.dedup();
        for &tok in &tokens {
            pairs.push((tok, doc_id));
        }
    }
    pairs
}

#[inline]
fn tokenize_record(rec: &MapRecord, out: &mut Vec<u64>) {
    tokenize_hashes_into(&rec.title, out);
    tokenize_hashes_into(&rec.snippet, out);
    tokenize_hashes_into(&rec.domain, out);
    for tag in &rec.tags {
        tokenize_hashes_into(tag, out);
    }
}

/// v1 naive linear scan over every record with per-query lowercasing.
fn search_naive_v1(records: &[MapRecord], query: &SearchQuery, limit: usize) -> Vec<SearchHit> {
    let terms: Vec<String> = query
        .text
        .split_whitespace()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let mut scored: Vec<(f32, u32)> = Vec::new();

    for (idx, rec) in records.iter().enumerate() {
        if !passes_filters(rec, query) {
            continue;
        }
        if !terms.is_empty() {
            let hay = format!(
                "{} {} {} {}",
                rec.title.to_ascii_lowercase(),
                rec.snippet.to_ascii_lowercase(),
                rec.domain.to_ascii_lowercase(),
                rec.tags.join(" ").to_ascii_lowercase()
            );
            if !terms.iter().all(|t| hay.contains(t.as_str())) {
                continue;
            }
        }
        let rel = rank_score_raw(rec.source, rec.has_code, rec.score, terms.len() as f32, 1.0);
        scored.push((rel, idx as u32));
    }

    finalize_top_k(records, scored, limit)
}

/// v2 single-threaded inverted index intersection.
fn search_inverted_v2(
    records: &[MapRecord],
    postings: &HashMap<u64, Vec<u32>>,
    query: &SearchQuery,
    limit: usize,
) -> Vec<SearchHit> {
    let q_tokens = tokenize_query(&query.text);
    if q_tokens.is_empty() {
        return filter_only_top_k(records, query, limit);
    }
    let mut lists: Vec<&[u32]> = Vec::with_capacity(q_tokens.len());
    for tok in &q_tokens {
        let Some(list) = postings.get(tok) else {
            return Vec::new();
        };
        lists.push(list.as_slice());
    }
    intersect_and_rank(records, &mut lists, query, limit)
}

/// v3 single-segment CSR lookup.
fn search_csr_v3(
    records: &[MapRecord],
    seg: &CsrSegment,
    query: &SearchQuery,
    limit: usize,
) -> Vec<SearchHit> {
    let q_tokens = tokenize_query(&query.text);
    if q_tokens.is_empty() {
        return filter_only_top_k(records, query, limit);
    }
    let mut lists: Vec<&[u32]> = Vec::with_capacity(q_tokens.len());
    for &tok in &q_tokens {
        let Some(list) = seg.posting_list(tok) else {
            return Vec::new();
        };
        lists.push(list);
    }
    intersect_and_rank(records, &mut lists, query, limit)
}

/// v4 LSM multi-segment search using 8-byte SoA `DocMeta` and zero-alloc inline top-K buffer!
fn search_lsm_v4(
    records: &[MapRecord],
    segments: &[CsrSegment],
    doc_meta: &[DocMeta],
    query: &SearchQuery,
    limit: usize,
) -> Vec<SearchHit> {
    let q_tokens = tokenize_query(&query.text);
    let mut top: Vec<(f32, u32)> = Vec::with_capacity(limit + 1);
    let mut min_top = f32::NEG_INFINITY;
    let total_docs = records.len() as f32;
    let domain_filter = query.domain.as_deref();

    if q_tokens.is_empty() {
        for (idx, &meta) in doc_meta.iter().enumerate() {
            if !passes_meta_filter(meta, query.source, query.code_only) {
                continue;
            }
            if let Some(dom) = domain_filter
                && !records[idx].domain.contains(dom)
            {
                continue;
            }
            let rel = rank_score_raw(meta.source(), meta.has_code(), meta.score, 1.0, 1.0);
            push_top_k(&mut top, &mut min_top, limit, rel, idx as u32);
        }
        return materialize_hits(records, top);
    }

    let mut lists: Vec<&[u32]> = Vec::with_capacity(q_tokens.len());
    let mut inter_buf_a: Vec<u32> = Vec::new();
    let mut inter_buf_b: Vec<u32> = Vec::new();

    for (seg_idx, seg) in segments.iter().enumerate() {
        lists.clear();
        let mut missing = false;
        for &tok in &q_tokens {
            if let Some(list) = seg.posting_list(tok) {
                lists.push(list);
            } else {
                missing = true;
                break;
            }
        }
        if missing || lists.is_empty() {
            continue;
        }
        lists.sort_unstable_by_key(|l| l.len());
        let idf_bonus: f32 = lists
            .iter()
            .map(|l| ((total_docs + 1.0) / (l.len() as f32 + 1.0)).ln().max(0.1))
            .sum();
        let term_count = lists.len() as f32;
        let seg_u16 = seg_idx as u16;

        // Avoid copying `lists[0]` when only 1 term or intersecting 2 lists directly into the scorer!
        if lists.len() == 1 {
            for &doc_id in lists[0] {
                score_lsm_candidate(
                    doc_id,
                    seg_u16,
                    doc_meta,
                    records,
                    query.source,
                    query.code_only,
                    domain_filter,
                    term_count,
                    idf_bonus,
                    limit,
                    &mut top,
                    &mut min_top,
                );
            }
        } else if lists.len() == 2 {
            // Zero-allocation direct two-pointer / galloping intersection straight into top-K!
            let small = lists[0];
            let large = lists[1];
            if large.len() > small.len().saturating_mul(8) {
                for &doc_id in small {
                    if large.binary_search(&doc_id).is_ok() {
                        score_lsm_candidate(
                            doc_id, seg_u16, doc_meta, records, query.source, query.code_only,
                            domain_filter, term_count, idf_bonus, limit, &mut top, &mut min_top,
                        );
                    }
                }
            } else {
                let (mut i, mut j) = (0usize, 0usize);
                while i < small.len() && j < large.len() {
                    match small[i].cmp(&large[j]) {
                        Ordering::Equal => {
                            score_lsm_candidate(
                                small[i], seg_u16, doc_meta, records, query.source, query.code_only,
                                domain_filter, term_count, idf_bonus, limit, &mut top, &mut min_top,
                            );
                            i += 1;
                            j += 1;
                        }
                        Ordering::Less => i += 1,
                        Ordering::Greater => j += 1,
                    }
                }
            }
        } else {
            inter_buf_a.clear();
            inter_buf_a.extend_from_slice(lists[0]);
            for list in &lists[1..] {
                inter_buf_b.clear();
                intersect_into(&inter_buf_a, list, &mut inter_buf_b);
                std::mem::swap(&mut inter_buf_a, &mut inter_buf_b);
                if inter_buf_a.is_empty() {
                    break;
                }
            }
            for &doc_id in &inter_buf_a {
                score_lsm_candidate(
                    doc_id, seg_u16, doc_meta, records, query.source, query.code_only,
                    domain_filter, term_count, idf_bonus, limit, &mut top, &mut min_top,
                );
            }
        }
    }

    materialize_hits(records, top)
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn score_lsm_candidate(
    doc_id: u32,
    seg_id: u16,
    doc_meta: &[DocMeta],
    records: &[MapRecord],
    src_filter: Option<SourceKind>,
    code_only: bool,
    domain_filter: Option<&str>,
    term_count: f32,
    idf_bonus: f32,
    limit: usize,
    top: &mut Vec<(f32, u32)>,
    min_top: &mut f32,
) {
    let meta = doc_meta[doc_id as usize];
    if meta.latest_seg != seg_id || !passes_meta_filter(meta, src_filter, code_only) {
        return;
    }
    let rel = rank_score_raw(meta.source(), meta.has_code(), meta.score, term_count, idf_bonus);
    if top.len() >= limit && rel <= *min_top {
        return;
    }
    if let Some(dom) = domain_filter
        && !records[doc_id as usize].domain.contains(dom)
    {
        return;
    }
    push_top_k(top, min_top, limit, rel, doc_id);
}

#[inline]
fn passes_meta_filter(meta: DocMeta, src: Option<SourceKind>, code_only: bool) -> bool {
    if let Some(s) = src
        && meta.source() != s
    {
        return false;
    }
    if code_only && !meta.has_code() {
        return false;
    }
    true
}

#[inline]
fn push_top_k(top: &mut Vec<(f32, u32)>, min_top: &mut f32, limit: usize, rel: f32, doc_id: u32) {
    if top.len() < limit {
        top.push((rel, doc_id));
        if top.len() == limit {
            top.sort_unstable_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal));
            *min_top = top[limit - 1].0;
        }
    } else if rel > *min_top {
        top[limit - 1] = (rel, doc_id);
        let mut i = limit - 1;
        while i > 0 && top[i].0 > top[i - 1].0 {
            top.swap(i, i - 1);
            i -= 1;
        }
        *min_top = top[limit - 1].0;
    }
}

fn tokenize_query(text: &str) -> Vec<u64> {
    let mut q_tokens = Vec::with_capacity(8);
    tokenize_hashes_into(text, &mut q_tokens);
    q_tokens.sort_unstable();
    q_tokens.dedup();
    q_tokens
}

fn intersect_into(small: &[u32], large: &[u32], out: &mut Vec<u32>) {
    if large.len() > small.len().saturating_mul(8) {
        for &doc in small {
            if large.binary_search(&doc).is_ok() {
                out.push(doc);
            }
        }
    } else {
        let (mut i, mut j) = (0usize, 0usize);
        while i < small.len() && j < large.len() {
            match small[i].cmp(&large[j]) {
                Ordering::Equal => {
                    out.push(small[i]);
                    i += 1;
                    j += 1;
                }
                Ordering::Less => i += 1,
                Ordering::Greater => j += 1,
            }
        }
    }
}

fn intersect_and_rank(
    records: &[MapRecord],
    lists: &mut [&[u32]],
    query: &SearchQuery,
    limit: usize,
) -> Vec<SearchHit> {
    lists.sort_unstable_by_key(|l| l.len());
    let mut candidates = lists[0].to_vec();
    let mut next_buf = Vec::with_capacity(candidates.len().min(256));

    for list in &lists[1..] {
        next_buf.clear();
        intersect_into(&candidates, list, &mut next_buf);
        std::mem::swap(&mut candidates, &mut next_buf);
        if candidates.is_empty() {
            return Vec::new();
        }
    }

    let idf_bonus: f32 = lists
        .iter()
        .map(|l| ((records.len() as f32 + 1.0) / (l.len() as f32 + 1.0)).ln().max(0.1))
        .sum();
    let term_count = lists.len() as f32;

    let mut scored = Vec::with_capacity(candidates.len().min(1024));
    for doc_id in candidates {
        let rec = &records[doc_id as usize];
        if !passes_filters(rec, query) {
            continue;
        }
        scored.push((
            rank_score_raw(rec.source, rec.has_code, rec.score, term_count, idf_bonus),
            doc_id,
        ));
    }
    finalize_top_k(records, scored, limit)
}

fn filter_only_top_k(records: &[MapRecord], query: &SearchQuery, limit: usize) -> Vec<SearchHit> {
    let mut scored = Vec::new();
    for (idx, rec) in records.iter().enumerate() {
        if passes_filters(rec, query) {
            scored.push((
                rank_score_raw(rec.source, rec.has_code, rec.score, 1.0, 1.0),
                idx as u32,
            ));
        }
    }
    finalize_top_k(records, scored, limit)
}

#[inline]
fn passes_filters(rec: &MapRecord, query: &SearchQuery) -> bool {
    if let Some(src) = query.source
        && rec.source != src
    {
        return false;
    }
    if query.code_only && !rec.has_code {
        return false;
    }
    if let Some(ref dom) = query.domain
        && !rec.domain.contains(dom.as_str())
    {
        return false;
    }
    true
}

/// Community-quality ranking: rewards Reddit, Stack Overflow, GitHub & Docs containing verified code.
#[inline]
fn rank_score_raw(
    source: SourceKind,
    has_code: bool,
    score: u32,
    term_count: f32,
    idf_bonus: f32,
) -> f32 {
    let popularity = (score as f32 + 1.0).ln();
    let code_boost = if has_code { 1.35 } else { 1.0 };
    let source_boost = source.solution_boost();
    let reddit_code_bonus = if source == SourceKind::Reddit && has_code {
        1.15
    } else {
        1.0
    };
    (term_count + idf_bonus + popularity * 0.45) * code_boost * source_boost * reddit_code_bonus
}

fn finalize_top_k(records: &[MapRecord], mut scored: Vec<(f32, u32)>, limit: usize) -> Vec<SearchHit> {
    if scored.len() > limit {
        scored.select_nth_unstable_by(limit, |a, b| {
            b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal)
        });
        scored.truncate(limit);
    }
    materialize_hits(records, scored)
}

fn materialize_hits(records: &[MapRecord], mut scored: Vec<(f32, u32)>) -> Vec<SearchHit> {
    scored.sort_unstable_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal));
    scored
        .into_iter()
        .map(|(relevance, doc_id)| {
            let r = &records[doc_id as usize];
            SearchHit {
                doc_id,
                relevance,
                url: r.url.clone(),
                domain: r.domain.clone(),
                title: r.title.clone(),
                snippet: r.snippet.clone(),
                source: r.source,
                score: r.score,
                has_code: r.has_code,
            }
        })
        .collect()
}
