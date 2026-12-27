# Contributing to Pluto

Welcome! Pluto is an open-source, ultra-lightweight **Rust browser** for **Windows, macOS, Linux, Android, and Android TV**, paired with a **`437 KB` headless AI runtime (`pluto-ai`)** for MCP and `@eN` snapshot automation.

Whether this is your first open-source pull request or your hundredth, we'd love your help.

---

## Quick Start (Under 60 Seconds)

You only need **Rust (stable)** — the core workspace has **zero mandatory external crates** and compiles completely offline!

```bash
git clone https://github.com/goutham-11-16/Pluto-Agent-Browser.git
cd Pluto-Agent-Browser/pluto

# Run all 22 unit tests
cargo test --workspace

# Build optimized stripped release binaries (pluto, pluto-ai, libpluto_ffi.so)
cargo build --release --workspace

# Run benchmarks
./target/release/pluto --bench
./target/release/pluto-ai --bench

# Launch Pluto UI locally
./target/release/pluto --open
```

---

## Where to Help (`good first issue`)

| Area | Path | Great Starter Ideas |
| --- | --- | --- |
| **Themes & Glass UI** | `pluto/crates/pluto-theme/` & `pluto/crates/pluto-ui/` | Add Rustyfiles-compatible `theme.toml` presets (Catppuccin, Nord, Solarized, Tokyo Night) |
| **Shields & Ad Blocking** | `pluto/crates/pluto-shields/` | EasyList/EasyPrivacy subscription updater, per-site rule editor, CNAME uncloaking hooks |
| **Password Vault** | `pluto/crates/pluto-vault/` | Encrypted backup export/import, Bitwarden/Chrome CSV importer, TOTP 2FA generator |
| **Dual-Mode AI & Teach** | `pluto/crates/pluto-agent/` & `pluto/crates/pluto-ai/` | Playwright JSON trace importer, real DOM bridge for `pluto-webview`, MCP tool additions |
| **Android & Android TV** | `pluto/mobile/android/` | TV D-pad speed-dial grid, Compose Liquid Glass settings drawer, tab switcher |
| **Native OS WebView** | `pluto/integrations/pluto-webview/` | Wire IPC commands between `pluto-ui` and `wry` across Windows, macOS, and Linux |

Browse open **[`good first issue`](../../issues?q=is%3Aopen+is%3Aissue+label%3A%22good+first+issue%22)** and **[`help wanted`](../../issues?q=is%3Aopen+is%3Aissue+label%3A%22help+wanted%22)** tasks to pick one and comment to claim it!

---

## Engineering & Safety Principles

1. **Stay ultra-lightweight**: Keep `pluto/crates/*` free of unnecessary dependencies. Any optional crates.io integration belongs under `pluto/integrations/`.
2. **Zero compiler warnings**: `cargo test --workspace` and `cargo build --release --workspace` must pass cleanly.
3. **Human-safe automation**: Pluto supports transparent Teach Mode workflows and MCP agent control, **never** bot-detection spoofing, stealth evasion, or CAPTCHA bypasses. All sensitive inputs (passwords, OTP/2FA, payment fields) must stay redacted and pause for human handoff.
4. **Honest benchmarks**: Report real measured numbers from real hardware/OSes, clearly separating core RSS from OS WebView renderer memory.

---

## Pull Request Checklist

- [ ] Fork the repo and create a feature branch (`git checkout -b feat/my-change`).
- [ ] Keep changes focused and small; include unit tests for Rust core changes.
- [ ] Run `cargo test --workspace` inside `pluto/`.
- [ ] Update `README.md` or relevant docs if user-facing behavior changed.
- [ ] Open a PR explaining **what** changed, **why**, and **how you tested it**.
