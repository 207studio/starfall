# Changelog

All notable changes to **Starfall** are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.4.0] - 2026-12-22

### Added
- **First-Run Setup (`sf-hud`)**: A glass setup card opens on first launch and glides into the 560x56 bar when you finish or skip it. On macOS you drag a `Starfall.app` chip from the card into the System Settings list (`NSDraggingSession`, real file URL), and permission badges refresh every 1.2 s. Windows and Linux get a readiness card with checks and one-line install hints. The same card picks the AI engine. State is saved atomically to `~/.cache/starfall/onboarding.json`; reopen it from the bar or with `starfall-hud --onboarding`.
- **`paste` (`sf-protocol`, `sf-engine`, `sf-os`)**: `paste`, `paste @eN` and `paste_at "Label"` borrow the clipboard, send the paste shortcut and restore the previous contents. Pasted text is redacted from receipts and events, and secure fields never receive it through the clipboard shortcut.
- **`ask_user` Handoff (`sf-runtime`, `sf-hud`, `sf-cli`)**: For passwords, one-time codes, passkeys, OAuth consent and CAPTCHAs the run pauses in `NeedsHumanInput`. Continue from the HUD's "완료 · 계속하기" button or with Enter in the CLI; Starfall then observes the screen again before acting.
- **Native Windows Backend (`sf-os`)**: UI Automation, `SendInput`, clipboard, capture and Per-Monitor V2 DPI through the `windows` crate, replacing the PowerShell bridge.
- **X11 and Wayland Linux Backend (`sf-os`)**: AT-SPI2 trees, input, paste, capture and setup checks for both session types, with install hints for `apt`, `dnf`, `pacman` and `zypper` systems.

### Changed
- **The HUD Stays Out of the Way (`sf-hud`, `sf-runtime`)**: During a run the bar is excluded from screen capture on macOS and Windows, moves off the point about to be clicked and lets clicks through, then returns.
- **Any ADE, Any App (`sf-engine`)**: The planner prompt now covers supervising any ADE, IDE or CLI and operating any desktop or web app.
- **Session Lock Confirmation (`sf-safety`)**: `Win/Super+L` asks for confirmation on Windows and Linux.
- **Bundle Signing (`scripts/bundle-macos-app.sh`)**: `STARFALL_CODESIGN_IDENTITY` signs with a stable identity so macOS keeps permission grants across reinstalls. The default is still ad-hoc.
- **Transparent Floating Conversation Bar (`sf-hud`, `sf-ui-theme`)**: Replaced the titled dock window and memo drawer with a frameless 560x56 glass capsule that floats above other apps. The `byeol` face and its numbered speech bubble expand agent replies, steps, and pinned memos into separate bubbles below the bar, with the live desktop visible between them.
- **Full-Screen Pencil Annotation (`sf-hud`)**: The pencil button now covers the whole display, menu bar included, so points and regions can be placed anywhere at 1:1 display coordinates. Without screen recording permission it annotates over the live desktop instead of a frozen frame.
- **HUD Renderer (`sf-hud`)**: Slint now renders with FemtoVG, because the software renderer discards window alpha on macOS. On Linux without usable OpenGL it starts with the software renderer instead.

### Fixed
- **Horizontal Scroll (`sf-os`)**: Positive `DX` now scrolls right on macOS.
- **Aether Turn Limit (`sf-engine`)**: `AetherBridge` recovers from `exceeded max_turns` instead of failing the run.
- **Overlay Daemon (`sf-overlay`)**: The Windows/Linux daemon keeps reading its pipe and survives malformed input.

## [0.3.1] - 2026-12-22

### Fixed
- **macOS `Dock` Full-Screen Backdrop Occlusion & Scroll Pointer Routing (`sf-os`)**: Filtered non-occluding system compositor backdrops (`Dock`, `Window Server`, `Wallpaper` at `layer >= 20`, plus `starfall-overlay`) in `blocked`, `blocked_desktop_wide`, and `inspect_point_excluded`—resolving false `target occluded by Dock` failures on coordinate `Scroll`/`Click`/`Drag` and preventing `Dock` from shadowing protected password managers underneath. Added pointer movement to `(x, y)` before posting macOS `CGEventCreateScrollWheelEvent2` events.
- **Dynamic Web Confirmation TOCTOU Rebinding (`sf-runtime`)**: Replaced brittle full-1500-node AX hash equality after confirmation with `rebind_confirmed_target`, preserving strict PID and target-button identity checks (blocking swaps or hijacks) while tolerating unrelated live-DOM ticks, unread badges, and Floating UI popup flips.
- **Scroll Sign Polarity & Aether DSL Guard (`sf-engine`)**: Documented `(-DY=down)` directly in the compact planner action spec and tightened `AetherBridge`'s DSL-only system prompt across multi-turn sessions.

### Added
- **Opt-In Demo Overlay Capture (`sf-overlay`)**: Added `STARFALL_OVERLAY_CAPTURE=1` env toggle (default off → `NSWindowSharingNone`) so live product demos can capture the Gold Starlight border and living eye-tracking Bot Cursor on macOS screen recordings.
- **Flagship OSS Showcase & Meta-Demo Film**: Added live uncut 1080p capture ([`docs/media/starfall-live-attach.mp4`](./docs/media/starfall-live-attach.mp4)), teaser clip ([`docs/media/starfall-reveal.mp4`](./docs/media/starfall-reveal.mp4)), hero poster, GitHub social preview, light/dark adaptive SVGs, and interactive showcase page ([`docs/index.html`](./docs/index.html)).

## [0.3.0] - 2026-12-22

### Added
- **Living Eye-Tracking Bot Cursor (`sf-overlay`)**: Constellation-inspired `byeol` gold star bot cursor with live 30Hz eye tracking toward the owner's cursor or HUD chat composer (`gaze`), natural 4.2s blink cadence, click ripple bursts, and phase expressions.
- **3-OS Rust + Slint 1.19 HUD (`sf-ui-theme`, `sf-hud`)**: Standalone `starfall-hud` app across macOS, Linux, and Windows featuring floating chat + live mid-run steering, docked persistent Agent Memo drawer, and Constellation Layout A 320px auto-dodging corner screen annotation mode.
- **Persistent Agent Memo (`sf-runtime::memo`, `starfall memo`)**: Atomic `~/.cache/starfall/memo.json` working memory with pin preservation, secret filtering, automatic `note`/`steer`/`annotation` capture, and delta-hashed prompt injection (`EngineSession::set_memo_context`).
- **Aether Warp Engine Integration (`sf-engine`, `sf-cli`)**: OAuth-first provider selection in `AetherBridge`, `service_tier="priority"`, `billing_mode="subscription"`, compact 120-node ranked prompts, and `starfall run --fast` auto-routing to Aether (`3.39 s` cold E2E on macOS).
- **Unified GUI + CLI Default**: Local shell execution enabled out-of-the-box under `SafetyGate` protection (`--no-shell` opt-out) alongside `starfall hud` and `starfall memo` commands.
- **Open-Source Infrastructure**: Bespoke SVG hero/benchmark/architecture graphics, `LICENSE` (Apache-2.0), `ARCHITECTURE.md`, `SECURITY.md`, `docs/BENCHMARKS.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, GitHub issue/PR templates, 3-OS release workflow, and `scripts/install.{sh,ps1}`.

## [0.2.0] - 2026-12-22

### Added
- **Detached macOS Border HUD (`sf-overlay`, `starfall-overlay`)**: CoreAnimation overlay daemon with Constellation Gold (`#E9C46A`) breathing border, active window outline, target action box, top status pill, `NSWindowSharingNone` capture exclusion, `ignoresMouseEvents=YES`, and clean Linux/Windows 3-OS stubs.
- **CLI Warp Flags (`sf-cli`)**: Live overlay enabled by default in `drive` mode plus `--fast` and `--no-overlay` flags.
- **Automatic Skill Promotion (`sf-runtime`)**: Promotes uniquely-resolvable `@eN`/`@mN` clicks/inputs (including role-qualified labels) into portable semantic `SkillCache` steps for 0-LLM replay (`0.84 s`).

### Changed
- **Chromium/Electron Web DOM AX Unlock (`sf-os`)**: Automatic `AXEnhancedUserInterface` + `AXManualAccessibility` activation (128-PID cache), expanding `ego lite` perception from ~25 nodes to 695 live Web DOM nodes (`1.00` AX coverage).
- **Chunked UTF-16 Typing & Instant Un-Minimize (`sf-os`)**: Up to 16 UTF-16 code units per `CGEventKeyboardSetUnicodeString` (preserving surrogate pairs like emoji) plus instant `AXHidden`/`AXMinimized` restore.
- **Retina 2×2 Fast Path (`sf-perception`)**: Slice-based integer downscaler and direct SoM drawing, cutting `2560×1600` SoM + JPEG encoding from `~201 ms` to **`8.54 ms`** release (**23.5× faster**).
- **Warp Runtime & Planner (`sf-engine`, `sf-runtime`)**: Codex `-c notify=[]`, `effort="low"` default, inline `open_app`/`focus_app` batch continuation with stale-ref guard, adaptive early-exit `wait`, and skipped redundant mid-batch AX walks (cold Calculator `22.26 s → 7.99 s`).

## [0.1.0] - 2026-12-21

### Added
- Initial standalone 7-crate Rust workspace extracted from Constellation (`sf-protocol`, `sf-perception`, `sf-os`, `sf-safety`, `sf-engine`, `sf-runtime`, `sf-cli`).
- Set-of-Mark (`@mN`) visual overlays with Zero-AX 4×3 grid fallback and 42-group KO↔EN + spatial semantic target resolver.
- Bilingual EN/KO `SafetyGate` confirmation rules, secure-field zero-pixel masking, `HeldGuard`, and `Esc×2` `KillSwitch`.
- Bounded LRU `SkillCache` (0-LLM verified replay + `AppHints`), `LocalDecider`, cancellable `<600 ms` streaming dispatch, MCP stdio server, HTTP/WS server, and 3-OS GitHub Actions CI (`ubuntu-latest`, `macos-latest`, `windows-latest`).
