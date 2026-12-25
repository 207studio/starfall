<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./assets/hero-banner.svg">
  <source media="(prefers-color-scheme: light)" srcset="./assets/hero-banner-light.svg">
  <img alt="Starfall — Cross-Platform Autonomous Desktop Runtime and Living HUD in Rust" src="./assets/hero-banner.svg" width="100%">
</picture>

<br/>

[![3-OS CI](https://img.shields.io/github/actions/workflow/status/207studio/starfall/ci.yml?branch=main&style=flat-square&label=3-OS%20CI)](https://github.com/207studio/starfall/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/207studio/starfall?style=flat-square&color=e9c46a&labelColor=12213a&label=release)](https://github.com/207studio/starfall/releases/latest)
![Rust 2024](https://img.shields.io/badge/Rust-2024%20Edition-orange?style=flat-square)
![Platforms](https://img.shields.io/badge/Platforms-macOS%20%7C%20Linux%20%7C%20Windows-0ea5e9?style=flat-square)
![Tests](https://img.shields.io/badge/Tests-346%20Pass-10b981?style=flat-square)
![Cold Run](https://img.shields.io/badge/Cold%203.39s%20%7C%200--LLM%200.84s-e9c46a?style=flat-square&labelColor=12213a)
![SoM JPEG](https://img.shields.io/badge/SoM%202.5K%20JPEG-8.54%20ms-38bdf8?style=flat-square)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-3b82f6?style=flat-square)](./LICENSE)

<p>
  <a href="#live-uncut-meta-demo"><strong>Live Demo Film</strong></a> &nbsp;·&nbsp;
  <a href="#measured-benchmarks">Benchmarks</a> &nbsp;·&nbsp;
  <a href="#quickstart-30-seconds">Quickstart</a> &nbsp;·&nbsp;
  <a href="#architecture--workspace-layout">Architecture</a> &nbsp;·&nbsp;
  <a href="./docs/BENCHMARKS.md">Methodology</a> &nbsp;·&nbsp;
  <a href="./SECURITY.md">Security</a> &nbsp;·&nbsp;
  <a href="./CHANGELOG.md">Changelog</a>
</p>

*AX-first semantic perception, 8.54 ms Retina Set-of-Mark fallback, 0-LLM verified replay (`0.84 s`), persistent Agent Memo, Slint 1.19 HUD, and a living eye-tracking Bot Cursor — written from scratch in Rust across macOS, Linux, and Windows.*

</div>

---

## Live Uncut Meta-Demo

<div align="center">

[![Watch Starfall Live Uncut Meta-Demo — Starfall attaching a video on X by itself](./docs/media/starfall-hero.jpg)](./docs/media/starfall-live-attach.mp4)

> **Meta-Inception:** Watch **[`docs/media/starfall-live-attach.mp4`](./docs/media/starfall-live-attach.mp4)** (`1080p30 · 29 s · 2.2 MB`) — recorded live on macOS with zero manual clicks while **Starfall** opens X compose, types Korean + emoji + URLs, opens macOS `Add media`, triggers `Cmd+Shift+G`, and attaches [`starfall-reveal.mp4`](./docs/media/starfall-reveal.mp4) in **`22.89 s`** (`5` turns, `12` commands) with its living eye-tracking star cursor visible on camera. Then Starfall published *that exact recorded video* to X.

</div>

---

## Why Starfall?

Most desktop agents stream heavy full-screen screenshots on every turn (slow, brittle, thousands of tokens per step) or wrap a single app without OS-level focus recovery, safety gates, or human-in-the-loop collaboration. **Starfall** treats the desktop as one unified engineering workstation:

| Capability | Vision-Only Agents | 1fps Video-Stream Agents | **Starfall** |
| :--- | :---: | :---: | :--- |
| **Per-turn perception tokens** | ~14,000 tok | ~12,000 tok | **340 tok** (AX delta + dirty-tile JPEG, **41.2× fewer**) |
| **Chromium / Electron Web DOM** | Blind (pixels only) | Pixels only | **Live AX DOM unlock** (`AXEnhancedUserInterface`, **695 nodes / `1.00` cov** on `ego lite`) |
| **Zero-AX / Canvas / Games** | Coordinates only | Coordinates only | **8.54 ms Retina Set-of-Mark (`@mN`)** + automatic **4×3 grid fallback** |
| **Repeat workflows** | Re-plans every run | Re-plans every run | **0-LLM `SkillCache` replay (`0.84 s`)** with auto `@eN`/`@mN` → semantic promotion & post-verify |
| **Agent working memory** | Ephemeral prompt only | Fading floating bubbles | **Persistent Agent Memo panel** (`memo.json`, pinned across turns & runs, secret-filtered) |
| **Visual screen annotation** | None | None | **Layout A 320px auto-dodging corner annotation** (click=point, drag=region, numbered marks → live steer) |
| **Logins, 2FA & CAPTCHAs** | Fails or guesses | Fails or guesses | **`ask_user` handoff**: pauses, you sign in, one click resumes with a fresh look at the screen |
| **Execution presence** | Invisible or steals focus | Overlay bubble | **Detached Living Eye-Tracking Bot Cursor** (`487 KB`, `NSWindowSharingNone`) |
| **GUI + CLI + IDE bridging** | GUI only | GUI only | **Unified out-of-the-box** (no mode toggle: AX/mouse/keyboard + `SafetyGate`-checked `shell` + Memo) |
| **Dynamic web safety gate** | None or full-hash flake | None | **Target-preserving TOCTOU rebind** (blocks target swaps/PID hijack, tolerates live badges/popups) |
| **Cross-platform footprint** | Electron / Python | Closed single-OS | **10-crate Rust workspace** (`5.2 MB` CLI + `487 KB` overlay + pure-Rust Slint 1.19 HUD · 3-OS) |

---

## Measured Benchmarks

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./assets/bench-speedup.svg">
  <source media="(prefers-color-scheme: light)" srcset="./assets/bench-speedup-light.svg">
  <img alt="Starfall v0.3.1 Measured Speedup and Token Efficiency" src="./assets/bench-speedup.svg" width="100%">
</picture>

Measured directly on Apple Silicon (`macos-aarch64`, release profile `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`). Full methodology and reproduction commands in **[docs/BENCHMARKS.md](./docs/BENCHMARKS.md)**.

### Live Desktop End-to-End Progression

| Live macOS Workload | `v0.1.0` | `v0.2.0` (Codex Warp) | **`v0.3.1` (Aether Warp + Cursor)** | Speedup vs `v0.1.0` |
| :--- | ---: | ---: | ---: | ---: |
| **Cold GUI task** (`Calculator`, 0 cache) | `22.26 s` | `7.99 s` – `8.61 s` | **`3.39 s`** (`1` turn, `8` cmds) | **6.57× faster** |
| **Hot repeat task** (`SkillCache` verified replay) | `1.30 s` | `0.84 s` | **`0.84 s`** (`0` LLM tokens) | **26.5× faster vs cold** |
| **Live X delete old post + compose & publish new post** | `91.67 s` *(post only)* | — | **`26.24 s`** (`8` turns, `13` cmds, **2× work**) | **3.49× faster** |
| **Live 1-prompt X video attach / full video upload+post** | — | — | **`22.89 s`** attach · **`35.64 s`** full post | Native `Cmd+Shift+G` + AX |
| **Chromium Web DOM perception** (`ego lite` / X) | ~25 nodes | **695 nodes (`1.00` cov)** | **695 nodes (`1.00` cov)** | Full DOM at 0 image tok |

### Host Microbenchmarks (`./target/release/starfall bench`)

| Metric | Median | Range (5 trials) | Notes |
| :--- | ---: | ---: | :--- |
| **`change_gate/frame`** (`2560×1600` BGRA) | **`0.105 ms`** (`105.38 µs`) | `52.14` – `163.76 µs` | Sub-millisecond dirty-region detection |
| **`som_overlay/frame`** (`2560×1600` → `1280×800` + SoM + JPEG) | **`8.54 ms`** (`8,544 µs`) | `7.17` – `12.34 ms` | **23.5× faster** than `~201 ms` baseline (Retina 2×2 integer fast path) |
| **`semantic_per_step`** (AX normalize + diff) | **`3.53 µs`** | `3.22` – `7.69 µs` | Zero vision fallback when AX coverage is high |
| **`resolve_ko_en`** (42-group KO↔EN + spatial) | **`10.65 µs`** | `10.26` – `12.32 µs` | Cross-lingual semantic button/field matching |
| **`parser+safety+ref`** (command pipeline) | **`0.27 µs`** | `0.27` – `0.38 µs` | Typed DSL parse + EN/KO `SafetyGate` verdict |
| **`skill_cache_lookup`** (bounded LRU) | **`0.44 µs`** | `0.40` – `0.78 µs` | Atomic JSON persistence (`~/.cache/starfall/skills.json`) |
| **Dirty tile vs full JPEG** | **`1,329 B` (`9 tok`)** | vs `69,154 B` (`1,400 tok`) | **52× smaller** payload on incremental changes |
| **Release binary footprint** | **`5.2 MB`** (`starfall`) | **`487 KB`** (`starfall-overlay`) | Stripped single-file native binaries |

---

## Quickstart (30 Seconds)

### Option 1: Prebuilt 3-OS Releases (Fastest)

Download prebuilt archives with `SHA256SUMS.txt` from **[GitHub Releases](https://github.com/207studio/starfall/releases/latest)** for:
`aarch64-apple-darwin` · `x86_64-unknown-linux-gnu` · `x86_64-pc-windows-msvc`.

Extract `starfall`, `starfall-overlay`, and `starfall-hud` side-by-side onto your `PATH` (e.g. `~/.local/bin`) and run `starfall doctor`.

### Option 2: Build & Install from Source

<table>
<tr>
<th>macOS / Linux</th>
<th>Windows (PowerShell)</th>
</tr>
<tr>
<td>

```sh
git clone https://github.com/207studio/starfall.git
cd starfall
./scripts/install.sh
```

</td>
<td>

```powershell
git clone https://github.com/207studio/starfall.git
cd starfall
.\scripts\install.ps1
```

</td>
</tr>
</table>

### Run CLI, Living HUD, Memo, or MCP

```sh
# 1. Inspect OS permissions, live/away readiness, and installed LLM engines
starfall doctor

# 2. Inspect the active window's live AX tree (with Chromium Web DOM unlock)
starfall observe
starfall observe --app "ego lite"

# 3. Run any desktop + CLI task with the Living Eye-Tracking Bot Cursor
starfall run --fast "Open Calculator and compute 234 x 56"

# 4. Launch the 3-OS Slint 1.19 Transparent Conversation Bar + Speech Bubbles + Full-Screen Annotation
starfall hud

# 5. Record a live demo with the Bot Cursor visible on screen capture (opt-in)
STARFALL_OVERLAY_CAPTURE=1 starfall run --fast "Open Calculator and compute 234 x 56"

# 6. Manage persistent Agent Memos (injected into prompts across runs)
starfall memo add --pin --kind finding "Always run cargo clippy -D warnings before pushing"
starfall memo list

# 7. Run host microbenchmarks or expose Starfall via MCP / HTTP+WS
starfall bench
starfall mcp
starfall serve --bind 127.0.0.1:4210   # loopback addresses only
```

### First Launch

`starfall hud` (or `Starfall.app`) opens a setup card the first time. On macOS, press **설정 열기** and drag the Starfall icon from the card into the System Settings list; the badges turn to `✓ 허용됨` by themselves. On Windows and Linux the card shows what is ready and how to install what is missing. Reopen it any time with `starfall-hud --onboarding`.

When a task reaches a login, 2FA prompt or CAPTCHA, Starfall stops and asks. Finish that step yourself, then press **완료 · 계속하기** in the HUD or Enter in the CLI.

> **CLI only on macOS:** Grant Accessibility and Screen Recording permissions to your terminal (or host app) when prompted. Run `starfall doctor` to confirm `accessibility=true screen_recording=true tier0_ax_ready=true`.

---

## Architecture & Workspace Layout

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./assets/architecture.svg">
  <source media="(prefers-color-scheme: light)" srcset="./assets/architecture-light.svg">
  <img alt="Starfall 10-Crate Cross-Platform Architecture" src="./assets/architecture.svg" width="100%">
</picture>

| Crate | Responsibility |
| :--- | :--- |
| [`crates/sf-protocol`](./crates/sf-protocol) | Shared typed protocol: UI snapshots, window summaries, semantic/mark/coordinate `ActionCommand`s, safety verdicts, checkpoints, and session events |
| [`crates/sf-perception`](./crates/sf-perception) | Semantic AX diffing, `0.105 ms` pixel change gating, Retina 2×2 single-pass dirty-tile & zoomed JPEG encoder, Set-of-Mark (`@mN`) overlay + Zero-AX 4×3 grid fallback, 42-group KO↔EN + spatial resolver |
| [`crates/sf-os`](./crates/sf-os) | OS desktop backends (`macos`, `linux`, `windows`, `mock`): AX trees with Chromium/Electron `AXEnhancedUserInterface` unlock, chrome-backdrop-safe occlusion checks, un-minimize & focus recovery, `<1 ms` probes, 16-UTF16 chunked Hangul/Emoji typing |
| [`crates/sf-overlay`](./crates/sf-overlay) | Detached `starfall-overlay` daemon (`487 KB` on macOS): living eye-tracking `byeol` Bot Cursor with click ripples (`NSWindowSharingNone` default, opt-in `STARFALL_OVERLAY_CAPTURE=1`, 3-OS stubs) |
| [`crates/sf-safety`](./crates/sf-safety) | EN/KO irreversible-action confirmation gate, destructive shell filter, secure-field pixel/AX redaction, `HeldGuard` unwind key/mouse release, and `Esc×2` killswitch |
| [`crates/sf-engine`](./crates/sf-engine) | Engine manifests & streaming sessions (`aether`, `codex`, `claude-code`, `gemini`, `antigravity`, `opencode`, `pi`, `ollama`, `vllm`, `demo`), OAuth routing, `<600 ms` turn cancellation, 120-node ranked prompts, Warp batching |
| [`crates/sf-runtime`](./crates/sf-runtime) | `StarfallBrain` & `RuntimeState`: streaming dispatch, inline `open_app`/`focus_app` batch continuation, adaptive early-exit `wait`, dynamic confirmation target rebinding, 0-LLM `SkillCache` with `@eN`/`@mN` semantic promotion, persistent `MemoStore`, `LocalDecider`, adaptive budgets, HTTP/WS + MCP servers |
| [`crates/sf-cli`](./crates/sf-cli) | Standalone `starfall` CLI (`doctor`, `observe`, `run`, `act`, `memo`, `hud`, `bench`, `mcp`, `serve`) |
| [`crates/sf-ui-theme`](./crates/sf-ui-theme) | Reusable Slint 1.19 Constellation Starlight design system tokens (`#0f1b30`, `#e9c46a`, `#12213a`, `#ff4f2b`) and components (`SfPill`, `SfButton`, `SfBadge`, `SfField`) |
| [`crates/sf-hud`](./crates/sf-hud) | Standalone 3-OS Slint 1.19 `starfall-hud` desktop app: transparent floating conversation bar + live mid-run steering, expandable agent speech bubbles with pinned memos, and full-screen Constellation Layout A annotation |

---

## Platform Capability Matrix (Honest)

| Capability | macOS (`aarch64` / `x86_64`) | Linux (`x86_64` / `aarch64`) | Windows (`x86_64`) |
| :--- | :--- | :--- | :--- |
| **3-OS GitHub Actions CI & Prebuilt Releases** | `macos-latest` | `ubuntu-latest` | `windows-latest` |
| **Native Accessibility Tree** | Full AXUIElement + Chromium Web DOM unlock (`AXEnhancedUserInterface`) | AT-SPI2 through an embedded `python3` bridge (needs PyGObject; `python-xlib` on X11) | Native UI Automation |
| **Input Dispatch & Unicode/IME** | `AXPress` / `AXValue` / `CGEventPost` + 16-UTF16 chunked Hangul/Emoji typing | X11: `xdotool` · Wayland: `wtype` / `ydotool` | Native Win32 `SendInput` |
| **`paste` with Clipboard Restore** | `NSPasteboard` | `xclip` / `xsel` · `wl-clipboard` | Native Win32 clipboard |
| **First-Run Setup Card** | Drag-and-drop permissions | Readiness checks + install hints | Readiness checks |
| **HUD Hidden from Screen Capture During Runs** | Yes | No | Yes |
| **Tested for v0.4.0 On** | Live desktop | X11 (Xvfb + openbox) and headless `sway` in containers; `ydotool`, GNOME and KDE untested | Compiles and lints only; not yet run on a Windows desktop |
| **Detached Eye-Tracking Bot Cursor (`sf-overlay`)** | Native CoreAnimation (`NSWindowSharingNone`, 120Hz glide, 30Hz gaze) | Clean no-op stub (3-OS Slint overlay planned) | Clean no-op stub (3-OS Slint overlay planned) |
| **Transparent Conversation Bar, Speech Bubbles & Full-Screen Annotation (`sf-hud`)** | Pure-Rust Slint 1.19 (`backend-winit`, `renderer-femtovg`) | Same, with software rendering when OpenGL is unusable; transparency needs a compositor | Pure-Rust Slint 1.19 (`backend-winit`, `renderer-femtovg`) |
| **SafetyGate, SkillCache, MemoStore, MCP & HTTP/WS** | Full | Full | Full |

---

## Safety & Privacy by Construction

- **Screenshot-invisible HUD (`NSWindowSharingNone`)**: By default, Starfall's living Bot Cursor is excluded from OS screen capture so perception frames never see the overlay (opt-in `STARFALL_OVERLAY_CAPTURE=1` for filming demos).
- **Secure-field zero-pixel masking**: Password and secure AX nodes are stripped from observations/events and zeroed out in BGRA frame buffers before any JPEG leaves the host.
- **Bilingual EN/KO `SafetyGate` + TOCTOU Guard**: Irreversible actions (send, post, purchase, delete, transfer, submit, `전송`, `게시`, `결제`, `삭제`, `이체`) pause for explicit user approval via `ConfirmBroker`, then verify PID + target element identity before dispatch (blocking target swaps while tolerating unrelated live-DOM badges).
- **Deterministic emergency stop**: Double-tap `Esc` (`KillSwitch`) interrupts active LLM streams (`<600 ms`), releases every held key/mouse button via `HeldGuard` even on unwind, and hides the overlay immediately on `Run::drop`.
- **Logins stay with you**: Passwords, one-time codes, passkeys, OAuth consent and CAPTCHAs go to `ask_user`. Pasted text is never written to receipts or events.
- **Shell boundary**: A static `SafetyGate` denylist refuses destructive commands, the `auto` profile never selects `shell`, and `starfall serve` listens on loopback addresses only.
- **Secret filtering**: `MemoStore` and `SkillCache` reject credentials/API keys/passwords, and engine stderr tails redact split bearer tokens.

See **[SECURITY.md](./SECURITY.md)** for the complete threat model.

---

## Part of the 207studio Rust Agent Stack

| Project | Role | Highlight |
| :--- | :--- | :--- |
| **[Starfall](https://github.com/207studio/starfall)** *(this repo)* | Cross-platform autonomous desktop runtime & living HUD | `3.39 s` cold / `0.84 s` 0-LLM replay · `26.24 s` X delete+repost · `8.54 ms` Retina SoM · Slint 1.19 HUD |
| **[Aether (`aether`)](https://github.com/207studio-founder/aether)** | Tiny hardened Rust OAuth/BYOK coding agent harness | `6.09 MiB` binary · `2 ms` boot · `202` Turn-0 tokens (`11.41×` fewer input tokens) |
| **[Houston (`hstn`)](https://github.com/207studio-oss/houston)** | Zero-fallback Rust compiler driver & Warp Remote CAS for parallel worktrees | `1.2 MB` shim · `29.8×` faster 2nd worktree build (`143.79 s → 4.83 s`) · `11.9×` cold machine via `hstn serve` |

---

## Documentation & Community

- [ARCHITECTURE.md](./ARCHITECTURE.md) — 10-crate pipeline, perception ladder, Warp execution, and HUD design
- [docs/BENCHMARKS.md](./docs/BENCHMARKS.md) — full hardware specs, benchmark commands, and caveats
- [docs/index.html](./docs/index.html) — interactive showcase page (live eye-tracking bot cursor + embedded meta-demo film)
- [SECURITY.md](./SECURITY.md) — threat model, safety boundaries, and private vulnerability reporting
- [CHANGELOG.md](./CHANGELOG.md) — release history
- [CONTRIBUTING.md](./CONTRIBUTING.md) — local setup, 3-OS verification rules, and PR checklist
- [CODE_OF_CONDUCT.md](./CODE_OF_CONDUCT.md) — community standards

## License

Licensed under the [Apache License, Version 2.0](./LICENSE).
