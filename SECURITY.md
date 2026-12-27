# Security Policy

## Supported Versions

| Version | Supported |
| --- | --- |
| Pluto 2.0 (Rust core in `pluto/`) | Yes (pre-release / active) |
| Pluto 1.x (legacy `pluto-browser/`) | Maintenance / migration only |

## Security Architecture Highlights

- **Local Control Server (`pluto-desktop`)**: Binds strictly to `127.0.0.1` with a CSPRNG per-session token enforced via constant-time comparison (`X-Pluto-Token` header or `HttpOnly; SameSite=Strict` cookie).
- **Password Vault (`pluto-vault`)**: FIPS 180-4 SHA-256, RFC 2104 HMAC-SHA256, RFC 8018 PBKDF2-HMAC-SHA256 (100,000 iterations), domain-separated subkeys, RFC 8439 ChaCha20 + HMAC-SHA256 Encrypt-then-MAC, constant-time tag checks, and volatile zeroization on lock/drop. File permissions on Unix are restricted to `0600`.
- **AI & Teach Mode Safety (`pluto-agent` / `pluto-ai`)**: Auto-redacts sensitive fields (passwords, OTP/2FA, CVV/card numbers, API keys) from snapshots and recorded workflows, enforces `allowed_domains` and `max_steps`, and triggers `pause_for_human` checkpoints at login, verification, CAPTCHA, and payment steps.
- **No Stealth / Anti-Bot Bypasses**: PRs adding CAPTCHA bypasses, fingerprint spoofing intended to evade anti-bot controls, or credential exfiltration will be rejected.

## Reporting a Vulnerability

Please do **not** open a public GitHub issue for security vulnerabilities.
Instead, use GitHub's **Security → Report a vulnerability** (private security advisory) tab on this repository so we can triage and patch before public disclosure.
