<div align="center">
  <img src="docs/assets/pluto-icon.png" width="124" alt="Pluto Browser Logo">
  <h1>Pluto</h1>
  <h3><strong>One Browser. Human &amp; AI. Pure Rust.</strong></h3>
  <p><i>Ultra-lightweight, private, Liquid Glass browser for Windows, macOS, Linux, Android, and Android TV — paired with a <strong>437 KB</strong> headless AI runtime (<code>pluto-ai</code>).</i></p>

  <p>
    <a href="https://github.com/goutham-11-16/Pluto-Agent-Browser/releases"><img src="https://img.shields.io/github/v/release/goutham-11-16/Pluto-Agent-Browser?include_prereleases&style=for-the-badge&color=60CDFF&label=Release" alt="Release"></a>
    <img src="https://img.shields.io/badge/Core-Rust%202024%20(Zero%20Deps)-orange?style=for-the-badge&logo=rust" alt="Rust">
    <img src="https://img.shields.io/badge/pluto-642%20KB-brightgreen?style=for-the-badge" alt="pluto binary size">
    <img src="https://img.shields.io/badge/pluto--ai-437%20KB-4F8EF7?style=for-the-badge" alt="pluto-ai binary size">
    <a href="https://github.com/goutham-11-16/Pluto-Agent-Browser/issues?q=is%3Aopen+is%3Aissue+label%3A%22good+first+issue%22"><img src="https://img.shields.io/github/issues/goutham-11-16/Pluto-Agent-Browser/good%20first%20issue?style=for-the-badge&color=7057ff&label=Good%20First%20Issues" alt="Good First Issues"></a>
    <img src="https://img.shields.io/badge/License-MIT-blue?style=for-the-badge" alt="License">
  </p>

  <p>
    <a href="#screenshots">Screenshots</a> •
    <a href="#benchmarks">Benchmarks</a> •
    <a href="#dual-mode-human--ai">Dual-Mode AI &amp; MCP</a> •
    <a href="#quick-start">Quick Start</a> •
    <a href="#platforms">5 Platforms</a> •
    <a href="CONTRIBUTING.md">Contribute</a>
  </p>
</div>

---

## Screenshots

### New Tab — Rustyfiles Liquid Glass Chrome
Dark Liquid Glass surfaces ported from [`gelenmedya/rustyfiles`](https://github.com/gelenmedya/rustyfiles) with live Brave Core–compatible Shields counters, HTTPS upgrade telemetry, single-row Speed Dial, and inline SVG icons.

<p align="center">
  <img src="docs/assets/pluto-newtab.png" alt="Pluto 2.0 New Tab Dashboard (Linux x86_64)" width="90%">
</p>

### Teach Mode & AI Agent Bridge (`@eN` Snapshots + `pluto-ai` MCP)
Record human workflows into `.pluto-flow.json`, inspect compact `@eN` accessibility trees, and connect Claude Desktop, Cursor, Antigravity, or VS Code straight to `pluto-ai --mcp`.

<p align="center">
  <img src="docs/assets/pluto-teach-ai.png" alt="Pluto 2.0 Teach Mode and AI Agent Bridge (Linux x86_64)" width="90%">
</p>

### Android TV Leanback Banner
<p align="center">
  <img src="docs/assets/pluto-tv-banner.png" alt="Pluto Android TV Leanback Banner" width="320">
</p>

---

## Why Pluto 2.0?

Pluto 1.x (`pluto-browser/`) bundled Electron + Chromium + Python (~150 MB+ installer, hundreds of MB idle RAM). **Pluto 2.0** replaces it with a **zero-dependency Rust workspace (`pluto/`)** that reuses each operating system's native WebView and splits AI automation into its own microscopic headless binary:

- **Rustyfiles Liquid Glass Theme** (`pluto-theme`): Dark (`#202020` wash, `#60CDFF` accent), Light (`#F3F3F3` wash, `#005FB8` accent), OLED Black, `Glass` / `Acrylic` / `Mica` / `Mica Alt` / `Solid` backdrop materials, capsule switches, and live `theme.toml` import.
- **Brave Core–Compatible Shields** (`pluto-shields`): EasyList / EasyPrivacy / uBO / hosts matcher (`||domain^`, `@@||allow^`, `$script`, `$third-party`, `$domain=`, `$important`, `$badfilter`, cosmetic `##` CSS), plus optional upstream `adblock 0.14` FlatBuffers adapter (`pluto/integrations/pluto-brave-adapter`).
- **Protection Layer** (`pluto-protection`): HTTPS-Only upgrades (skipping localhost/LAN), tracking query-param stripping (`utm_*`, `fbclid`, `gclid`, `msclkid`, etc.), dangerous scheme blocking, punycode/`@`-spoof phishing warnings, DoH presets (Cloudflare, Quad9, Mullvad, NextDNS), and GPC/DNT/beacon anti-fingerprinting script.
- **Encrypted Password Vault** (`pluto-vault`): Offline credential vault powered by FIPS 180-4 SHA-256, RFC 2104 HMAC-SHA256, RFC 8018 PBKDF2-HMAC-SHA256 (100,000 iterations), RFC 8439 ChaCha20 + HMAC-SHA256 Encrypt-then-MAC, constant-time tag checks, volatile key zeroization, CSPRNG password generator, and strength/reuse auditing.
- **Startup Onboarding & Speed** (`pluto-core` + `pluto-ui`): 3-step live-preview onboarding wizard, automatic idle tab hibernation (Memory Saver), 10-foot Android TV D-pad focus mode, and persistent `pluto.conf` settings.

---

## Benchmarks

Measured directly on **Linux x86_64 (Ubuntu 24.04)** using `cargo build --release --workspace` (`opt-level = "z"`, fat LTO, `panic = "abort"`, stripped).

> **Note:** Core RSS measurements exclude OS WebView renderer processes (`WebView2`, `WKWebView`, `WebKitGTK`, Android `WebView`), which add memory per open web page.

| Metric | `pluto` (Human Core) | `pluto-ai` (Headless AI) | `libpluto_ffi.so` (Android/TV JNI) |
| --- | :---: | :---: | :---: |
| **Stripped Binary Size** | **642 KB** | **437 KB** | **478 KB** |
| **Cold Boot** | **0.14 ms** | **0.12 ms** | — |
| **Idle Core Process RSS** | **1.48 MB** | **1.18 MB** | — |
| **Shields Check (10k reqs)** | **1.35 µs / req** | — | — |
| **`@eN` Snapshot (1k runs)** | — | **12.13 µs** | — |
| **MCP JSON-RPC (1k runs)** | — | **16.33 µs** | — |
| **Embedded UI Payload** | **66.4 KB** | **0 KB (no GUI)** | — |
| **SVG Vector Logo** | **3.1 KB** *(down from 5.4 MB)* | — | — |

---

## Dual-Mode: Human + AI

Inspired by [`vercel-labs/agent-browser`](https://github.com/vercel-labs/agent-browser), [`microsoft/playwright-mcp`](https://github.com/microsoft/playwright-mcp), and [`browser-use/browser-use`](https://github.com/browser-use/browser-use):

| Capability | Pattern | Command / Location |
| --- | --- | --- |
| **Compact `@eN` Snapshots** | `agent-browser` style | `pluto-ai snapshot -i` / `pluto-ai open <url>` |
| **MCP JSON-RPC 2.0 Server** | `playwright-mcp` style | `pluto-ai --mcp` (12 tools over stdio) |
| **Guardrails & `ActionResult`** | `browser-use` style | `allowed_domains`, `max_steps`, secret redaction |
| **Teach / Learn Mode** | Human-safe RPA | Record & replay `.pluto-flow.json` inside `Teach & AI` |

### Drop-In MCP Config (Claude Desktop / Cursor / Antigravity / VS Code)
```json
{
  "mcpServers": {
    "pluto-ai": {
      "command": "pluto-ai",
      "args": ["--mcp"]
    }
  }
}
```

### Human-Safe Automation Policy
Pluto **never** spoofs identity to defeat bot checks or bypasses CAPTCHAs/anti-bot gates. During Teach Mode recording and AI replay:
- Passwords, OTP/2FA codes, CVVs, card numbers, and tokens are **automatically redacted** (`[REDACTED]` / `{{var}}`).
- Login, CAPTCHA, OTP/2FA, and payment steps automatically trigger **`pause_for_human`** checkpoints so the human finishes sensitive actions safely.

---

## Architecture

```mermaid
flowchart TD
  A["pluto-core (Rust, Zero Deps)"] --> B["pluto-theme (Rustyfiles Glass)"]
  A --> C["pluto-shields (Brave-Compatible AdBlock)"]
  A --> D["pluto-vault (ChaCha20 + HMAC-SHA256 EtM)"]
  A --> E["pluto-protection (HTTPS-Only, DoH, Phishing)"]
  A --> F["pluto-agent (@eN, Teach Flows, MCP)"]
  A --> G["pluto-desktop (642 KB) + pluto-ui"]
  A --> H["pluto-webview (WebView2 / WKWebView / WebKitGTK)"]
  A --> I["pluto-ffi (478 KB JNI) → Android & Android TV"]
  F --> J["pluto-ai (437 KB Headless MCP Binary)"]
```

---

## Platforms

| Platform | Runtime | CI Artifact (`pluto-release.yml`) |
| --- | --- | --- |
| **Windows** (x64) | WebView2 + Rust core + `pluto-ai.exe` | `pluto-windows-x64.exe` & `pluto-webview-windows-x64` |
| **macOS** (ARM64 & x64) | WKWebView + Rust core + `pluto-ai` | `pluto-macos-arm64`, `pluto-macos-x64`, `pluto-webview-macos-arm64` |
| **Linux** (x64) | WebKitGTK + Rust core + `pluto-ai` | `pluto-linux-x64`, `pluto-ai-linux-x64`, `libpluto_ffi-linux-x64.so` |
| **Android** (ARM64/ARMv7/x86_64) | System `WebView` + `libpluto_ffi.so` JNI | `pluto-android-and-tv-apk` |
| **Android TV** | Same unified APK (`LEANBACK_LAUNCHER`, D-pad) | `pluto-android-and-tv-apk` |

---

## Quick Start

```bash
# 1. Clone & run tests (zero external crates required — builds offline!)
git clone https://github.com/goutham-11-16/Pluto-Agent-Browser.git
cd Pluto-Agent-Browser/pluto
cargo test --workspace

# 2. Build stripped release binaries
cargo build --release --workspace

# 3. Launch human browser UI
./target/release/pluto --open

# 4. Run headless AI runtime
./target/release/pluto-ai snapshot -i
./target/release/pluto-ai flow demo
./target/release/pluto-ai --bench
```

### Android & Android TV Build
```bash
cd pluto
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 \
  -o mobile/android/app/src/main/jniLibs \
  build --release -p pluto-ffi
cd mobile/android
gradle assembleRelease
```

### Native OS WebView Build (Windows / macOS / Linux)
```bash
cargo build --release --manifest-path pluto/integrations/pluto-brave-adapter/Cargo.toml
cargo build --release --manifest-path pluto/integrations/pluto-webview/Cargo.toml
```

---

## Roadmap

- [x] Zero-dependency Rust core (`pluto-theme`, `pluto-shields`, `pluto-vault`, `pluto-protection`, `pluto-core`)
- [x] Crisp vector Pluto logo (`3.1 KB`) + multi-platform icons & Android TV banner
- [x] Rustyfiles Liquid Glass UI, onboarding wizard, Settings, Shields tester & Vault
- [x] Dual-Mode Human + AI (`pluto-agent`, `pluto-ai` headless MCP binary, Teach Mode `.pluto-flow.json`)
- [x] Unified Android & Android TV Leanback Kotlin/JNI scaffold
- [x] 5-platform GitHub Actions release matrix (`pluto-release.yml`)
- [ ] Live EasyList / EasyPrivacy filter list auto-updater
- [ ] Wire full bidirectional IPC between `pluto-ui` and `pluto-webview`
- [ ] Rustyfiles `theme.toml` preset gallery (Nord, Catppuccin, Solarized, Tokyo Night)
- [ ] Password Vault encrypted backup & CSV importer (Chrome / Bitwarden)
- [ ] Android TV 10-foot D-pad speed-dial home grid
- [ ] Playwright JSON trace → `.pluto-flow.json` importer

---

## Contributing

Contributions are **very welcome**! Start here:

1. Check **[`good first issue`](https://github.com/goutham-11-16/Pluto-Agent-Browser/issues?q=is%3Aopen+is%3Aissue+label%3A%22good+first+issue%22)** for small, scoped starter tasks.
2. Read **[CONTRIBUTING.md](CONTRIBUTING.md)** and **[SECURITY.md](SECURITY.md)**.
3. Star the repo if you want to follow Pluto's road to **one tiny Rust browser for every screen and every AI agent**.

---

## Credits & License

- Liquid Glass theme palette & material design tokens inspired by [`gelenmedya/rustyfiles`](https://github.com/gelenmedya/rustyfiles) (MIT).
- Adblock filter syntax compatibility inspired by [`brave/adblock-rust`](https://github.com/brave/adblock-rust) (MPL-2.0).
- Dual-mode AI conventions inspired by [`vercel-labs/agent-browser`](https://github.com/vercel-labs/agent-browser), [`microsoft/playwright-mcp`](https://github.com/microsoft/playwright-mcp), and [`browser-use/browser-use`](https://github.com/browser-use/browser-use).
- Released under the [MIT License](LICENSE). Legacy Pluto 1.x prototype files remain in `pluto-browser/` and `browser_use/` for reference.
