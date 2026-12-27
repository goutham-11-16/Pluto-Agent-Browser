//! Pluto Password Manager Vault — Encrypted offline credential storage using:
//! - PBKDF2-HMAC-SHA256 master key derivation (100,000 iterations by default)
//! - Domain-separated encryption & MAC subkeys
//! - ChaCha20 stream cipher + HMAC-SHA256 Encrypt-then-MAC authentication
//! - Unbiased CSPRNG password generator & strength auditor
//! - Safe memory zeroization on lock / drop

pub mod crypto;

use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const MAGIC: &[u8; 8] = b"PLTVLT01";
pub const DEFAULT_PBKDF2_ITERS: u32 = 100_000;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 32;

/// Stored login credential.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Credential {
    pub id: String,
    pub title: String,
    pub origin: String,
    pub username: String,
    pub password: String,
    pub notes: String,
    pub updated_at: u64,
}

impl Drop for Credential {
    fn drop(&mut self) {
        // Zero sensitive buffers before release.
        // SAFETY: bytes are replaced with valid UTF-8 NUL bytes.
        crypto::zeroize_bytes(unsafe { self.password.as_bytes_mut() });
        crypto::zeroize_bytes(unsafe { self.notes.as_bytes_mut() });
    }
}

/// Password strength classification.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PasswordStrength {
    Weak,
    Fair,
    Strong,
    VeryStrong,
}

impl PasswordStrength {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Weak => "weak",
            Self::Fair => "fair",
            Self::Strong => "strong",
            Self::VeryStrong => "very_strong",
        }
    }
}

#[derive(Clone, Debug)]
pub struct PasswordAudit {
    pub score: u8,
    pub strength: PasswordStrength,
    pub entropy_bits: f32,
    pub reused_count: usize,
    pub warnings: Vec<String>,
}

/// Options for CSPRNG password generation.
#[derive(Clone, Copy, Debug)]
pub struct GeneratorOptions {
    pub length: usize,
    pub uppercase: bool,
    pub lowercase: bool,
    pub digits: bool,
    pub symbols: bool,
}

impl Default for GeneratorOptions {
    fn default() -> Self {
        Self {
            length: 20,
            uppercase: true,
            lowercase: true,
            digits: true,
            symbols: true,
        }
    }
}

/// Generate a cryptographically strong password using rejection sampling (no modulo bias).
pub fn generate_password(opts: GeneratorOptions) -> Result<String, String> {
    let mut alphabet = String::new();
    if opts.lowercase {
        alphabet.push_str("abcdefghijklmnopqrstuvwxyz");
    }
    if opts.uppercase {
        alphabet.push_str("ABCDEFGHIJKLMNOPQRSTUVWXYZ");
    }
    if opts.digits {
        alphabet.push_str("0123456789");
    }
    if opts.symbols {
        alphabet.push_str("!@#$%^&*()-_=+[]{}:;,.?");
    }
    if alphabet.is_empty() {
        return Err("at least one character class must be enabled".to_string());
    }
    let chars: Vec<char> = alphabet.chars().collect();
    let n = chars.len() as u32;
    let limit = (256u32 / n) * n;
    let target_len = opts.length.clamp(8, 128);
    let mut out = String::with_capacity(target_len);
    let mut buf = [0u8; 64];
    while out.len() < target_len {
        crypto::os_random_bytes(&mut buf)?;
        for &byte in &buf {
            let v = byte as u32;
            if v < limit {
                out.push(chars[(v % n) as usize]);
                if out.len() == target_len {
                    break;
                }
            }
        }
    }
    crypto::zeroize_bytes(&mut buf);
    Ok(out)
}

/// Evaluate password strength and check for common weak patterns.
pub fn score_password(password: &str) -> (u8, PasswordStrength, f32, Vec<String>) {
    let mut warnings = Vec::new();
    let lower = password.to_ascii_lowercase();
    let has_lower = password.chars().any(|c| c.is_ascii_lowercase());
    let has_upper = password.chars().any(|c| c.is_ascii_uppercase());
    let has_digit = password.chars().any(|c| c.is_ascii_digit());
    let has_sym = password.chars().any(|c| !c.is_ascii_alphanumeric());

    let mut pool = 0u32;
    if has_lower {
        pool += 26;
    }
    if has_upper {
        pool += 26;
    }
    if has_digit {
        pool += 10;
    }
    if has_sym {
        pool += 32;
    }
    let entropy = if pool > 0 && !password.is_empty() {
        (password.chars().count() as f32) * (pool as f32).log2()
    } else {
        0.0
    };

    let mut score = (entropy.min(100.0) * 0.9) as i32;
    if password.chars().count() < 12 {
        score -= 20;
        warnings.push("Use at least 12 characters".to_string());
    }
    const COMMON: &[&str] = &[
        "password", "123456", "qwerty", "admin", "letmein", "welcome", "pluto", "iloveyou",
        "monkey", "dragon", "abc123", "passw0rd",
    ];
    if COMMON.iter().any(|p| lower.contains(p)) {
        score -= 40;
        warnings.push("Contains a commonly guessed pattern".to_string());
    }
    let final_score = score.clamp(0, 100) as u8;
    let strength = match final_score {
        0..=34 => PasswordStrength::Weak,
        35..=59 => PasswordStrength::Fair,
        60..=82 => PasswordStrength::Strong,
        _ => PasswordStrength::VeryStrong,
    };
    (final_score, strength, entropy, warnings)
}

/// In-memory unlocked vault backed by encrypted `PLTVLT01` blobs.
pub struct PasswordVault {
    master_key: Option<[u8; 32]>,
    salt: [u8; SALT_LEN],
    iterations: u32,
    entries: Vec<Credential>,
}

impl Drop for PasswordVault {
    fn drop(&mut self) {
        self.lock();
    }
}

impl PasswordVault {
    /// Create a brand-new unlocked vault protected by `master_password`.
    pub fn create(master_password: &str, iterations: u32) -> Result<Self, String> {
        if master_password.len() < 8 {
            return Err("master password must be at least 8 characters".to_string());
        }
        let mut salt = [0u8; SALT_LEN];
        crypto::os_random_bytes(&mut salt)?;
        let iters = iterations.max(1);
        let mk = crypto::pbkdf2_hmac_sha256(master_password.as_bytes(), &salt, iters);
        Ok(Self {
            master_key: Some(mk),
            salt,
            iterations: iters,
            entries: Vec::new(),
        })
    }

    pub fn is_unlocked(&self) -> bool {
        self.master_key.is_some()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Lock the vault and zero out the derived master key + decrypted credentials.
    pub fn lock(&mut self) {
        if let Some(ref mut mk) = self.master_key {
            crypto::zeroize_bytes(mk);
        }
        self.master_key = None;
        self.entries.clear();
    }

    pub fn add_credential(
        &mut self,
        title: String,
        origin: String,
        username: String,
        password: String,
        notes: String,
    ) -> Result<String, String> {
        if !self.is_unlocked() {
            return Err("vault is locked".to_string());
        }
        let mut id_bytes = [0u8; 8];
        crypto::os_random_bytes(&mut id_bytes)?;
        let id = crypto::hex_encode(&id_bytes);
        let now = unix_now();
        self.entries.push(Credential {
            id: id.clone(),
            title,
            origin: normalize_origin(&origin),
            username,
            password,
            notes,
            updated_at: now,
        });
        Ok(id)
    }

    pub fn remove(&mut self, id: &str) -> Result<bool, String> {
        if !self.is_unlocked() {
            return Err("vault is locked".to_string());
        }
        let before = self.entries.len();
        self.entries.retain(|c| c.id != id);
        Ok(self.entries.len() < before)
    }

    pub fn find_for_origin(&self, url_or_origin: &str) -> Vec<&Credential> {
        let needle = normalize_origin(url_or_origin);
        self.entries
            .iter()
            .filter(|c| !needle.is_empty() && (c.origin == needle || needle.ends_with(&format!(".{}", c.origin))))
            .collect()
    }

    pub fn search(&self, query: &str) -> Vec<&Credential> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.entries.iter().collect();
        }
        self.entries
            .iter()
            .filter(|c| {
                c.title.to_ascii_lowercase().contains(&q)
                    || c.origin.to_ascii_lowercase().contains(&q)
                    || c.username.to_ascii_lowercase().contains(&q)
            })
            .collect()
    }

    /// Reveal a credential's password only when explicitly requested by the user while unlocked.
    pub fn reveal_password(&self, id: &str) -> Result<Option<&str>, String> {
        if !self.is_unlocked() {
            return Err("vault is locked".to_string());
        }
        Ok(self
            .entries
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.password.as_str()))
    }

    /// Produce masked metadata JSON (passwords are NEVER included in listings).
    pub fn list_masked_json(&self) -> String {
        let mut items = Vec::with_capacity(self.entries.len());
        for c in &self.entries {
            let (score, strength, _, _) = score_password(&c.password);
            items.push(format!(
                "{{\"id\":\"{}\",\"title\":\"{}\",\"origin\":\"{}\",\"username\":\"{}\",\"score\":{},\"strength\":\"{}\",\"updatedAt\":{}}}",
                json_escape(&c.id),
                json_escape(&c.title),
                json_escape(&c.origin),
                json_escape(&c.username),
                score,
                strength.as_str(),
                c.updated_at
            ));
        }
        format!("[{}]", items.join(","))
    }

    /// Run a local security audit over all stored entries (weak/reused passwords).
    pub fn audit_entry(&self, id: &str) -> Option<PasswordAudit> {
        let entry = self.entries.iter().find(|c| c.id == id)?;
        let (score, strength, entropy_bits, mut warnings) = score_password(&entry.password);
        let reused_count = self
            .entries
            .iter()
            .filter(|c| c.id != id && crypto::ct_eq(c.password.as_bytes(), entry.password.as_bytes()))
            .count();
        if reused_count > 0 {
            warnings.push(format!("Reused across {reused_count} other account(s)"));
        }
        Some(PasswordAudit {
            score,
            strength,
            entropy_bits,
            reused_count,
            warnings,
        })
    }

    /// Seal vault into an authenticated `PLTVLT01` encrypted binary blob.
    pub fn seal(&self) -> Result<Vec<u8>, String> {
        let mk = self.master_key.ok_or_else(|| "vault is locked".to_string())?;
        let mut nonce = [0u8; NONCE_LEN];
        crypto::os_random_bytes(&mut nonce)?;

        let mut plaintext = self.encode_entries();
        let mut enc_key = crypto::hmac_sha256(&mk, b"pluto-vault-enc-v1");
        let mut mac_key = crypto::hmac_sha256(&mk, b"pluto-vault-mac-v1");

        crypto::chacha20_apply(&enc_key, &nonce, 1, &mut plaintext);

        let mut blob = Vec::with_capacity(8 + 4 + SALT_LEN + NONCE_LEN + plaintext.len() + TAG_LEN);
        blob.extend_from_slice(MAGIC);
        blob.extend_from_slice(&self.iterations.to_le_bytes());
        blob.extend_from_slice(&self.salt);
        blob.extend_from_slice(&nonce);
        blob.extend_from_slice(&plaintext);

        let tag = crypto::hmac_sha256(&mac_key, &blob);
        blob.extend_from_slice(&tag);

        crypto::zeroize_bytes(&mut enc_key);
        crypto::zeroize_bytes(&mut mac_key);
        Ok(blob)
    }

    /// Authenticate and decrypt a `PLTVLT01` encrypted vault blob.
    pub fn unseal(blob: &[u8], master_password: &str) -> Result<Self, String> {
        let header_len = 8 + 4 + SALT_LEN + NONCE_LEN;
        if blob.len() < header_len + TAG_LEN {
            return Err("corrupted vault: truncated header".to_string());
        }
        if &blob[..8] != MAGIC {
            return Err("corrupted vault: invalid magic".to_string());
        }
        let iterations = u32::from_le_bytes([blob[8], blob[9], blob[10], blob[11]]);
        let mut salt = [0u8; SALT_LEN];
        salt.copy_from_slice(&blob[12..12 + SALT_LEN]);
        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&blob[12 + SALT_LEN..header_len]);

        let tag_offset = blob.len() - TAG_LEN;
        let body = &blob[..tag_offset];
        let tag = &blob[tag_offset..];

        let mut mk = crypto::pbkdf2_hmac_sha256(master_password.as_bytes(), &salt, iterations.max(1));
        let mut mac_key = crypto::hmac_sha256(&mk, b"pluto-vault-mac-v1");
        let expected_tag = crypto::hmac_sha256(&mac_key, body);
        crypto::zeroize_bytes(&mut mac_key);

        if !crypto::ct_eq(tag, &expected_tag) {
            crypto::zeroize_bytes(&mut mk);
            return Err("invalid master password or tampered vault".to_string());
        }

        let mut enc_key = crypto::hmac_sha256(&mk, b"pluto-vault-enc-v1");
        let mut plaintext = body[header_len..].to_vec();
        crypto::chacha20_apply(&enc_key, &nonce, 1, &mut plaintext);
        crypto::zeroize_bytes(&mut enc_key);

        let entries = decode_entries(&plaintext)?;
        crypto::zeroize_bytes(&mut plaintext);
        Ok(Self {
            master_key: Some(mk),
            salt,
            iterations,
            entries,
        })
    }

    pub fn save_to_file(&self, path: &Path) -> Result<(), String> {
        let blob = self.seal()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("failed to create vault dir: {e}"))?;
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, &blob).map_err(|e| format!("failed to write vault temp file: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, path).map_err(|e| format!("failed to commit vault file: {e}"))
    }

    pub fn load_from_file(path: &Path, master_password: &str) -> Result<Self, String> {
        let blob = fs::read(path).map_err(|e| format!("failed to read vault file: {e}"))?;
        Self::unseal(&blob, master_password)
    }

    fn encode_entries(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for c in &self.entries {
            write_str(&mut out, &c.id);
            write_str(&mut out, &c.title);
            write_str(&mut out, &c.origin);
            write_str(&mut out, &c.username);
            write_str(&mut out, &c.password);
            write_str(&mut out, &c.notes);
            out.extend_from_slice(&c.updated_at.to_le_bytes());
        }
        out
    }
}

fn write_str(buf: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    buf.extend_from_slice(bytes);
}

fn read_str(buf: &[u8], pos: &mut usize) -> Result<String, String> {
    if *pos + 4 > buf.len() {
        return Err("corrupted vault entry length".to_string());
    }
    let len = u32::from_le_bytes([buf[*pos], buf[*pos + 1], buf[*pos + 2], buf[*pos + 3]]) as usize;
    *pos += 4;
    if *pos + len > buf.len() {
        return Err("corrupted vault entry payload".to_string());
    }
    let s = String::from_utf8(buf[*pos..*pos + len].to_vec())
        .map_err(|_| "corrupted vault UTF-8".to_string())?;
    *pos += len;
    Ok(s)
}

fn decode_entries(buf: &[u8]) -> Result<Vec<Credential>, String> {
    if buf.len() < 4 {
        return Err("corrupted vault entries header".to_string());
    }
    let count = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    let mut pos = 4usize;
    let mut entries = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let id = read_str(buf, &mut pos)?;
        let title = read_str(buf, &mut pos)?;
        let origin = read_str(buf, &mut pos)?;
        let username = read_str(buf, &mut pos)?;
        let password = read_str(buf, &mut pos)?;
        let notes = read_str(buf, &mut pos)?;
        if pos + 8 > buf.len() {
            return Err("corrupted vault timestamp".to_string());
        }
        let updated_at = u64::from_le_bytes([
            buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3],
            buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7],
        ]);
        pos += 8;
        entries.push(Credential {
            id,
            title,
            origin,
            username,
            password,
            notes,
            updated_at,
        });
    }
    Ok(entries)
}

fn normalize_origin(input: &str) -> String {
    let trimmed = input.trim();
    let no_scheme = trimmed
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(trimmed);
    no_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim_start_matches("www.")
        .to_ascii_lowercase()
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_unseal_roundtrip_and_tamper_detection() {
        let mut vault = PasswordVault::create("PlutoMaster#2026!", 1_000).unwrap();
        let id = vault
            .add_credential(
                "GitHub".into(),
                "https://github.com/login".into(),
                "goutham".into(),
                generate_password(GeneratorOptions::default()).unwrap(),
                "2FA enabled".into(),
            )
            .unwrap();
        let expected_pw = vault.reveal_password(&id).unwrap().unwrap().to_string();

        let blob = vault.seal().unwrap();
        assert!(!String::from_utf8_lossy(&blob).contains("goutham"));

        // Wrong password must fail.
        assert!(PasswordVault::unseal(&blob, "WrongPassword#1").is_err());

        // Single bit flip must fail MAC authentication.
        let mut tampered = blob.clone();
        let mid = tampered.len() / 2;
        tampered[mid] ^= 0x01;
        assert!(PasswordVault::unseal(&tampered, "PlutoMaster#2026!").is_err());

        // Valid unseal restores exact entry.
        let restored = PasswordVault::unseal(&blob, "PlutoMaster#2026!").unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored.find_for_origin("https://www.github.com/settings").len(), 1);
        assert_eq!(restored.reveal_password(&id).unwrap(), Some(expected_pw.as_str()));
        assert!(!restored.list_masked_json().contains(&expected_pw));
    }

    #[test]
    fn generator_and_strength_scorer_behave_properly() {
        let pw = generate_password(GeneratorOptions { length: 24, ..Default::default() }).unwrap();
        assert_eq!(pw.len(), 24);
        let (strong_score, strength, _, _) = score_password(&pw);
        assert!(strong_score >= 80);
        assert!(matches!(strength, PasswordStrength::Strong | PasswordStrength::VeryStrong));

        let (weak_score, weak_str, _, warns) = score_password("password123");
        assert!(weak_score < 35);
        assert_eq!(weak_str, PasswordStrength::Weak);
        assert!(!warns.is_empty());
    }
}
