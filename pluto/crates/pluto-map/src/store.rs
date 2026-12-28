//! Versioned immutable commit store for Pluto Internet Map.
//!
//! Every scan writes an immutable version file and appends a chained commit record to `manifest.tsv`:
//! - In [`ScanMode::CompactParallel`] & [`ScanMode::InvertedIndex`]: writes compact `PLTMAP01`
//!   binary delta files (`v000001.pltmap`, `v000002.pltmap`, ...) containing only added/updated
//!   records, plus atomic temp-file rename and chained FNV-1a Merkle hashes for integrity verification.
//! - In [`ScanMode::NaiveLinear`]: writes full TSV snapshots (`v000001.tsv`) to measure the true
//!   before-vs-after commit speedup.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::PathBuf;

use crate::{FastMap, MapRecord, ScanMode, SourceKind, json_escape, new_fast_map, now_unix_secs};

const MAGIC: &[u8; 8] = b"PLTMAP01";

/// Immutable metadata entry for a single committed map version.
#[derive(Clone, Debug)]
pub struct MapVersion {
    pub version: u64,
    pub parent_version: u64,
    pub timestamp_unix: u64,
    pub mode: ScanMode,
    pub format: String,
    pub filename: String,
    pub label: String,
    pub total_records: u64,
    pub added: u64,
    pub updated: u64,
    pub unchanged: u64,
    pub scan_ms: f64,
    pub bytes_written: u64,
    pub merkle_hash: u64,
}

impl MapVersion {
    pub fn to_json(&self) -> String {
        format!(
            concat!(
                "{{\"version\":{},\"parent\":{},\"timestamp\":{},\"mode\":\"{}\",\"format\":\"{}\",",
                "\"label\":\"{}\",\"totalRecords\":{},\"added\":{},\"updated\":{},\"unchanged\":{},",
                "\"scanMs\":{:.3},\"bytesWritten\":{},\"merkleHash\":\"{:016x}\"}}"
            ),
            self.version,
            self.parent_version,
            self.timestamp_unix,
            self.mode.as_str(),
            self.format,
            json_escape(&self.label),
            self.total_records,
            self.added,
            self.updated,
            self.unchanged,
            self.scan_ms,
            self.bytes_written,
            self.merkle_hash,
        )
    }
}

/// Summary comparing two committed map versions.
#[derive(Clone, Debug)]
pub struct VersionDiff {
    pub from_version: u64,
    pub to_version: u64,
    pub added: u64,
    pub updated: u64,
    pub unchanged: u64,
    pub total_from: u64,
    pub total_to: u64,
}

impl VersionDiff {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"fromVersion\":{},\"toVersion\":{},\"added\":{},\"updated\":{},\"unchanged\":{},\"totalFrom\":{},\"totalTo\":{}}}",
            self.from_version,
            self.to_version,
            self.added,
            self.updated,
            self.unchanged,
            self.total_from,
            self.total_to,
        )
    }
}

/// Result of verifying the version commit chain on disk.
#[derive(Clone, Debug)]
pub struct VerifyReport {
    pub ok: bool,
    pub versions_checked: usize,
    pub error: Option<String>,
}

/// Persistent (or in-memory when `dir` is `None`) versioned map commit store.
pub struct MapStore {
    dir: Option<PathBuf>,
    versions: Vec<MapVersion>,
}

impl MapStore {
    pub fn new(dir: Option<PathBuf>) -> io::Result<Self> {
        let mut versions = Vec::new();
        if let Some(ref root) = dir {
            fs::create_dir_all(root)?;
            let manifest = root.join("manifest.tsv");
            if manifest.exists() {
                let text = fs::read_to_string(&manifest)?;
                for line in text.lines() {
                    if let Some(v) = parse_manifest_line(line) {
                        versions.push(v);
                    }
                }
            }
        }
        Ok(Self { dir, versions })
    }

    pub fn is_persistent(&self) -> bool {
        self.dir.is_some()
    }

    pub fn dir(&self) -> Option<&PathBuf> {
        self.dir.as_ref()
    }

    pub fn versions(&self) -> &[MapVersion] {
        &self.versions
    }

    /// Commit a new immutable version into the store.
    #[allow(clippy::too_many_arguments)]
    pub fn commit_version(
        &mut self,
        mode: ScanMode,
        label: &str,
        all_records: &[MapRecord],
        changed_ids: &[u32],
        added: u64,
        updated: u64,
        unchanged: u64,
        scan_ms: f64,
    ) -> io::Result<MapVersion> {
        let parent = self.versions.last().map_or(0, |v| v.version);
        let prev_hash = self.versions.last().map_or(0xcbf2_9ce4_8422_2325, |v| v.merkle_hash);
        let version = parent + 1;
        let ts = now_unix_secs();

        let (format, filename, bytes_written, payload_hash) = match &self.dir {
            None => (
                "memory".to_string(),
                String::new(),
                0u64,
                compute_records_hash(prev_hash, version, all_records, changed_ids),
            ),
            Some(root) => match mode {
                ScanMode::NaiveLinear => {
                    let fname = format!("v{version:06}.tsv");
                    let path = root.join(&fname);
                    let bytes = write_tsv_snapshot(&path, all_records)?;
                    let h = compute_file_hash(prev_hash, version, &path)?;
                    ("tsv-full".to_string(), fname, bytes, h)
                }
                ScanMode::InvertedIndex | ScanMode::CompactParallel | ScanMode::IncrementalLsm => {
                    let fname = format!("v{version:06}.pltmap");
                    let path = root.join(&fname);
                    let (bytes, h) =
                        write_binary_delta_hashed(&path, prev_hash, version, parent, all_records, changed_ids)?;
                    ("pltmap-delta".to_string(), fname, bytes, h)
                }
            },
        };

        let entry = MapVersion {
            version,
            parent_version: parent,
            timestamp_unix: ts,
            mode,
            format,
            filename,
            label: sanitize_tsv(label),
            total_records: all_records.len() as u64,
            added,
            updated,
            unchanged,
            scan_ms,
            bytes_written,
            merkle_hash: payload_hash,
        };

        if let Some(ref root) = self.dir {
            self.append_manifest(root, &entry)?;
        }
        self.versions.push(entry.clone());
        Ok(entry)
    }

    /// Reconstruct the complete record set at any historical `version`.
    pub fn load_version(&self, target_version: u64) -> io::Result<Vec<MapRecord>> {
        let Some(root) = self.dir.as_ref() else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "in-memory map has no persisted versions",
            ));
        };
        let target_idx = self
            .versions
            .iter()
            .position(|v| v.version == target_version)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("version {target_version} not found")))?;

        // Find the most recent full snapshot at or before `target_version` so we replay the minimum deltas.
        let start_idx = self.versions[..=target_idx]
            .iter()
            .rposition(|v| v.format == "tsv-full")
            .unwrap_or(0);

        let mut records: Vec<MapRecord> = Vec::new();
        let mut by_url: FastMap<u64, usize> = new_fast_map(0);

        for v in &self.versions[start_idx..=target_idx] {
            let path = root.join(&v.filename);
            if v.format == "tsv-full" {
                records = read_tsv_snapshot(&path)?;
                by_url = new_fast_map(records.len());
                for (i, r) in records.iter().enumerate() {
                    by_url.insert(r.url_hash, i);
                }
            } else if v.format == "pltmap-delta" {
                let delta = read_binary_delta(&path)?;
                by_url.reserve(delta.len());
                for rec in delta {
                    if let Some(&idx) = by_url.get(&rec.url_hash) {
                        records[idx] = rec;
                    } else {
                        let idx = records.len();
                        by_url.insert(rec.url_hash, idx);
                        records.push(rec);
                    }
                }
            }
        }

        Ok(records)
    }

    /// Compare two versions using the committed manifest delta counts (or full record comparison if persistent).
    pub fn diff_versions(&self, from_v: u64, to_v: u64) -> io::Result<VersionDiff> {
        let from_meta = self
            .versions
            .iter()
            .find(|v| v.version == from_v)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("version {from_v} not found")))?;
        let to_meta = self
            .versions
            .iter()
            .find(|v| v.version == to_v)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("version {to_v} not found")))?;

        if self.dir.is_some() {
            let a = self.load_version(from_v)?;
            let b = self.load_version(to_v)?;
            let mut hashes_a: FastMap<u64, u64> = new_fast_map(a.len());
            for r in &a {
                hashes_a.insert(r.url_hash, r.content_hash);
            }
            let mut added = 0u64;
            let mut updated = 0u64;
            let mut unchanged = 0u64;
            for r in &b {
                match hashes_a.get(&r.url_hash) {
                    None => added += 1,
                    Some(&ch) if ch != r.content_hash => updated += 1,
                    Some(_) => unchanged += 1,
                }
            }
            return Ok(VersionDiff {
                from_version: from_v,
                to_version: to_v,
                added,
                updated,
                unchanged,
                total_from: from_meta.total_records,
                total_to: to_meta.total_records,
            });
        }

        Ok(VersionDiff {
            from_version: from_v,
            to_version: to_v,
            added: to_meta.added,
            updated: to_meta.updated,
            unchanged: to_meta.unchanged,
            total_from: from_meta.total_records,
            total_to: to_meta.total_records,
        })
    }

    /// Verify every committed version file on disk matches its chained Merkle hash.
    pub fn verify_integrity(&self) -> VerifyReport {
        let Some(root) = self.dir.as_ref() else {
            return VerifyReport {
                ok: true,
                versions_checked: self.versions.len(),
                error: None,
            };
        };
        let mut prev_hash = 0xcbf2_9ce4_8422_2325u64;
        for v in &self.versions {
            let path = root.join(&v.filename);
            if !path.exists() {
                return VerifyReport {
                    ok: false,
                    versions_checked: v.version as usize,
                    error: Some(format!("missing version file {}", v.filename)),
                };
            }
            match compute_file_hash(prev_hash, v.version, &path) {
                Ok(h) if h == v.merkle_hash => {
                    prev_hash = h;
                }
                Ok(h) => {
                    return VerifyReport {
                        ok: false,
                        versions_checked: v.version as usize,
                        error: Some(format!(
                            "hash mismatch on v{}: expected {:016x}, got {:016x}",
                            v.version, v.merkle_hash, h
                        )),
                    };
                }
                Err(e) => {
                    return VerifyReport {
                        ok: false,
                        versions_checked: v.version as usize,
                        error: Some(format!("read error on {}: {e}", v.filename)),
                    };
                }
            }
        }
        VerifyReport {
            ok: true,
            versions_checked: self.versions.len(),
            error: None,
        }
    }

    fn append_manifest(&self, root: &PathBuf, entry: &MapVersion) -> io::Result<()> {
        let manifest_path = root.join("manifest.tsv");
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(manifest_path)?;
        writeln!(
            file,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.3}\t{}\t{:016x}",
            entry.version,
            entry.parent_version,
            entry.timestamp_unix,
            entry.mode.as_str(),
            entry.format,
            entry.filename,
            entry.label,
            entry.total_records,
            entry.added,
            entry.updated,
            entry.unchanged,
            entry.scan_ms,
            entry.bytes_written,
            entry.merkle_hash,
        )
    }
}

fn parse_manifest_line(line: &str) -> Option<MapVersion> {
    let cols: Vec<&str> = line.split('\t').collect();
    if cols.len() < 14 {
        return None;
    }
    Some(MapVersion {
        version: cols[0].parse().ok()?,
        parent_version: cols[1].parse().ok()?,
        timestamp_unix: cols[2].parse().ok()?,
        mode: ScanMode::parse(cols[3]),
        format: cols[4].to_string(),
        filename: cols[5].to_string(),
        label: cols[6].to_string(),
        total_records: cols[7].parse().ok()?,
        added: cols[8].parse().ok()?,
        updated: cols[9].parse().ok()?,
        unchanged: cols[10].parse().ok()?,
        scan_ms: cols[11].parse().ok()?,
        bytes_written: cols[12].parse().ok()?,
        merkle_hash: u64::from_str_radix(cols[13], 16).ok()?,
    })
}

fn write_binary_delta_hashed(
    path: &PathBuf,
    prev_hash: u64,
    version: u64,
    parent: u64,
    all_records: &[MapRecord],
    changed_ids: &[u32],
) -> io::Result<(u64, u64)> {
    let tmp = path.with_extension("pltmap.tmp");
    let mut written = 0u64;
    let mut hasher = StreamHasher::new(prev_hash ^ version.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let mut chunk_buf: Vec<u8> = Vec::with_capacity(512 * 1024);
    {
        let file = File::create(&tmp)?;
        let mut w = BufWriter::with_capacity(512 * 1024, file);
        chunk_buf.extend_from_slice(MAGIC);
        chunk_buf.extend_from_slice(&version.to_le_bytes());
        chunk_buf.extend_from_slice(&parent.to_le_bytes());
        chunk_buf.extend_from_slice(&(changed_ids.len() as u64).to_le_bytes());

        for &id in changed_ids {
            let r = &all_records[id as usize];
            chunk_buf.extend_from_slice(&r.url_hash.to_le_bytes());
            chunk_buf.extend_from_slice(&r.content_hash.to_le_bytes());
            chunk_buf.extend_from_slice(&r.updated_at.to_le_bytes());
            chunk_buf.extend_from_slice(&r.score.to_le_bytes());
            chunk_buf.push(r.source as u8);
            chunk_buf.push(u8::from(r.has_code));
            push_str(&mut chunk_buf, &r.url);
            push_str(&mut chunk_buf, &r.domain);
            push_str(&mut chunk_buf, &r.title);
            push_str(&mut chunk_buf, &r.snippet);
            let tag_len = r.tags.len().min(u16::MAX as usize) as u16;
            chunk_buf.extend_from_slice(&tag_len.to_le_bytes());
            for tag in r.tags.iter().take(u16::MAX as usize) {
                push_str(&mut chunk_buf, tag);
            }
            if chunk_buf.len() >= 256 * 1024 {
                hasher.update(&chunk_buf);
                w.write_all(&chunk_buf)?;
                written += chunk_buf.len() as u64;
                chunk_buf.clear();
            }
        }
        if !chunk_buf.is_empty() {
            hasher.update(&chunk_buf);
            w.write_all(&chunk_buf)?;
            written += chunk_buf.len() as u64;
        }
        w.flush()?;
    }
    fs::rename(&tmp, path)?;
    Ok((written, hasher.finish()))
}

fn read_binary_delta(path: &PathBuf) -> io::Result<Vec<MapRecord>> {
    let file = File::open(path)?;
    let mut r = BufReader::with_capacity(256 * 1024, file);
    let mut magic = [0u8; 8];
    r.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid PLTMAP01 header"));
    }
    let _version = read_u64(&mut r)?;
    let _parent = read_u64(&mut r)?;
    let count = read_u64(&mut r)? as usize;

    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let url_hash = read_u64(&mut r)?;
        let content_hash = read_u64(&mut r)?;
        let updated_at = read_u64(&mut r)?;
        let score = read_u32(&mut r)?;
        let mut flags = [0u8; 2];
        r.read_exact(&mut flags)?;
        let source = SourceKind::from_u8(flags[0]);
        let has_code = flags[1] != 0;
        let url = read_str(&mut r)?;
        let domain = read_str(&mut r)?;
        let title = read_str(&mut r)?;
        let snippet = read_str(&mut r)?;
        let tag_count = read_u16(&mut r)? as usize;
        let mut tags = Vec::with_capacity(tag_count);
        for _ in 0..tag_count {
            tags.push(read_str(&mut r)?);
        }
        out.push(MapRecord {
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
        });
    }
    Ok(out)
}

fn write_tsv_snapshot(path: &PathBuf, records: &[MapRecord]) -> io::Result<u64> {
    let tmp = path.with_extension("tsv.tmp");
    let file = File::create(&tmp)?;
    let mut w = BufWriter::with_capacity(64 * 1024, file);
    let mut written = 0u64;
    for r in records {
        let line = format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            sanitize_tsv(&r.url),
            sanitize_tsv(&r.title),
            sanitize_tsv(&r.snippet),
            sanitize_tsv(&r.tags.join(",")),
            r.source.as_str(),
            r.score,
            r.updated_at,
        );
        w.write_all(line.as_bytes())?;
        written += line.len() as u64;
    }
    w.flush()?;
    drop(w);
    fs::rename(&tmp, path)?;
    Ok(written)
}

fn read_tsv_snapshot(path: &PathBuf) -> io::Result<Vec<MapRecord>> {
    let text = fs::read_to_string(path)?;
    let mut out = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 7 {
            continue;
        }
        let tags = if cols[3].is_empty() {
            Vec::new()
        } else {
            cols[3].split(',').map(str::to_string).collect()
        };
        let src = SourceKind::parse(cols[4]);
        let score = cols[5].parse().unwrap_or(0);
        let ts = cols[6].parse().unwrap_or(0);
        out.push(MapRecord::new(cols[0], cols[1], cols[2], tags, Some(src), score, ts));
    }
    Ok(out)
}

fn compute_records_hash(prev_hash: u64, version: u64, all_records: &[MapRecord], changed_ids: &[u32]) -> u64 {
    let mut h = prev_hash ^ version.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    for &id in changed_ids {
        let r = &all_records[id as usize];
        h ^= r.url_hash;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
        h ^= r.content_hash;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Chunk-boundary-independent 8-byte streaming integrity hasher (splitmix64 finalizer).
/// Produces identical output whether called inline during commit or from buffered file verification.
struct StreamHasher {
    state: u64,
    tail: [u8; 8],
    tail_len: usize,
}

impl StreamHasher {
    fn new(seed: u64) -> Self {
        Self {
            state: seed,
            tail: [0u8; 8],
            tail_len: 0,
        }
    }

    #[inline]
    fn mix_word(&mut self, word: u64) {
        let mut x = self.state ^ word.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        x = x.rotate_left(27).wrapping_mul(0x94d0_49bb_1331_11eb);
        self.state = x;
    }

    fn update(&mut self, mut data: &[u8]) {
        if self.tail_len > 0 {
            let need = 8 - self.tail_len;
            let take = need.min(data.len());
            self.tail[self.tail_len..self.tail_len + take].copy_from_slice(&data[..take]);
            self.tail_len += take;
            data = &data[take..];
            if self.tail_len == 8 {
                let w = u64::from_le_bytes(self.tail);
                self.tail_len = 0;
                self.mix_word(w);
            }
        }
        let mut chunks = data.chunks_exact(8);
        for c in &mut chunks {
            let w = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
            self.mix_word(w);
        }
        let rem = chunks.remainder();
        if !rem.is_empty() {
            self.tail[..rem.len()].copy_from_slice(rem);
            self.tail_len = rem.len();
        }
    }

    fn finish(mut self) -> u64 {
        if self.tail_len > 0 {
            for b in &mut self.tail[self.tail_len..] {
                *b = 0;
            }
            let w = u64::from_le_bytes(self.tail) ^ ((self.tail_len as u64) << 56);
            self.mix_word(w);
        }
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

fn compute_file_hash(prev_hash: u64, version: u64, path: &PathBuf) -> io::Result<u64> {
    let mut file = File::open(path)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut hasher = StreamHasher::new(prev_hash ^ version.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finish())
}

#[inline]
fn sanitize_tsv(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

#[inline]
fn push_str(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(u32::MAX as usize) as u32;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&bytes[..len as usize]);
}

#[inline]
fn read_u64(r: &mut impl Read) -> io::Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

#[inline]
fn read_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

#[inline]
fn read_u16(r: &mut impl Read) -> io::Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_le_bytes(b))
}

fn read_str(r: &mut impl Read) -> io::Result<String> {
    let len = read_u32(r)? as usize;
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}
