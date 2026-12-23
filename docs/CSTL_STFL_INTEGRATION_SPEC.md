# CSTL <-> STFL Joint Integration Specification (v0.5 - v0.6)

- **Status**: Proposed SSOT (Grounded against `starfall@1e5f1a1` and `constellation` workspace on 2026-12-23)
- **Repositories**:
  - **STFL (`starfall`)**: `/Users/207studio/dev/starfall` (12-crate 3-OS Rust desktop operator)
  - **CSTL (`constellation`)**: `/Users/207studio/dev/constellation` (Multi-bot hub, vault, memory, routines, voice call, desktop/iOS shell)

---

## 1. Architectural Split & Non-Duplication Invariants

### Role Boundaries
- **STFL (Starfall)** owns the **3-OS local operating-system nervous system**:
  - Native perception (`sf-perception`: AX diff, SoM, vision grounding, KO/EN fuzzy resolution)
  - Native OS I/O (`sf-os`: AX, input, 3-OS clipboard `paste`, capture, mic & system-loopback audio)
  - Zero-LLM instant reflex (`sf-runtime`: `< 200 ms` unambiguous command execution)
  - Local LLM discovery & context-window verification (`sf-engine`: Ollama, LM Studio, llama.cpp, MLX, vLLM)
  - Living overlay & non-intrusive guide mode (`sf-overlay`: 3D `byeol` cursor, periwinkle guide rings, no yellow screen border)
  - Standalone floating HUD, full-screen annotation, and first-run onboarding (`sf-hud`, `sf-ui-theme`, `sf-cli`)
- **CSTL (Constellation)** owns the **long-term brain, organization, security vault, and multi-device hub**:
  - Multi-bot fleet, `handoff`, long-running `background` workers, `routines`, cross-device sync, push alerts
  - `Vault` credentials (`VaultSecretFiller`), SQLite audit/latches (`SqliteLatchStore`, `SqliteReceiptSink`), host protection (`ConstellationSurfacePolicy`)
  - Owner voice call orchestration & dispatch countdown gate (`api_call.rs`, `COUNTDOWN_MS = 1000`)
  - Shared engine/provider registry (`constellation-drivers`, `aether`, LAN GPU hosts)

### Hard Invariants
1. **Standalone Sovereignty**: STFL MUST work end-to-end with zero CSTL installation.
2. **Host-Adapter Injection via `sf-execution`**: Every cross-cutting host capability is declared as a trait in `sf-execution` alongside existing `SurfacePolicy`, `LatchStore`, `ReceiptSink`, `BrowserExecutor`, and `SecretFiller`. STFL ships standalone defaults (`Local*`/`Noop*`); CSTL injects host-backed adapters (`Constellation*`/`Sqlite*`).
3. **Zero Responsibility Duplication**: STFL never builds a parallel bot org, routine scheduler, or credential vault; CSTL never re-implements OS AX/input/loopback capture, 0-LLM reflex matching, or overlay rendering.
4. **Fail-Closed Safety Everywhere**: Reflex, local LLMs, voice/audio triggers, peer agent messages, and guide steps ALL pass through `sf-safety::SafetyGate`, `SurfacePolicy` (`main_never` / `own_page`), secure-field redaction, and `AskUser` / `NeedsHumanInput` human handoff. No CAPTCHA bypass, no undocumented auth scraping.

---

## 2. Phase 0 — Baseline Synchronization

Observed dependency skew:
- `constellation/Cargo.toml` pins `sf-{protocol,perception,os,safety,execution,script,engine,runtime}` at `rev = "b42342068d1dd3141de29347c76ffdea4efbf242"`.
- `constellation/crates/constellation-host/Cargo.toml` pins `sf-script` and `sf-os` at `rev = "8dcff6efc39d621541b00504982d900531fa5211"`.
- `starfall` `main` is at `1e5f1a1` (12 crates, including `Paste`, `AskUser`/`NeedsHumanInput`, native Windows UIA/DPI/SendInput, Linux X11/Wayland, `DispatchShield`, and Constellation palette alignment).

**Phase 0 Action (CSTL)**:
1. Unify all `sf-*` git pins across `constellation/Cargo.toml` and `constellation-host/Cargo.toml` to a single STFL `v0.4.x` / `v0.5.0` revision.
2. Keep existing `/v1/starfall/*` (28 routes) and MCP `starfall` tool schemas 100% backward-compatible.

---

## 3. Joint Contracts

### 3.1 Contract 1 — Bilingual 0-LLM Reflex Engine (`sf-runtime` + `sf-perception`)
- **Owner**: STFL only (CSTL inherits automatically on every `run`).
- **Scope**: Short, unambiguous KO/EN commands executed without invoking an LLM (`< 200 ms` target):
  - Navigation: `back`, `forward`, `reload` (`뒤로`, `앞으로`, `새로고침`)
  - Scroll: `scroll down|up|top|bottom` (`스크롤 내려|올려|맨 위로|맨 아래로`)
  - Media/System: `pause`, `play`, `mute`, `unmute`, `volume up|down`, `next|previous track`
  - App focus/launch: `open <app>`, `switch to <app>` (`<앱> 열어`, `<앱> 보여줘`)
  - Direct visible control click: single unique high-confidence match in live AX tree via `sf-perception::resolve`
- **Mandatory Fallthrough to Planner (`< 5 ms`)**:
  - Compound instructions (`and`, `then`, `~하고`, `~한 뒤`)
  - Free-text typing/pasting or multi-step workflows
  - Ambiguous top-2 control candidates
  - Any target/action where `SafetyGate` returns `SafetyAction::Confirm` or `SafetyAction::Deny`
- **Protocol Additions (`sf-protocol`)**:
  - `TaskRunRequest`:
    ```rust
    #[serde(default = "default_allow_reflex")]
    pub allow_reflex: bool, // default: true
    ```
  - `ActionTelemetry.via`: add `"reflex"` (`infer_us = 0`, `tokens_used = 0`).

### 3.2 Contract 2 — Local OpenAI-Compatible LLM Hub & Context Doctor (`sf-engine` + `sf-protocol` + CSTL `constellation-drivers`)
- **Built-in Local Manifests (`sf-engine/manifests/`)**:
  - Existing: `ollama.toml` (`11434`), `vllm.toml` (`8000`)
  - Add: `lmstudio.toml` (`1234`), `llamacpp.toml` (`8080`), `mlx.toml` (`8080`)
- **Protocol Extension (`sf-protocol`)**:
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct LocalModelHealth {
      pub endpoint: String,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub active_model: Option<String>,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub context_window: Option<u32>,
      pub context_ok: bool,
      pub supports_vision: bool,
      pub remote_lan_unencrypted: bool,
  }
  ```
  Attached to `EngineStatus` as `#[serde(default, skip_serializing_if = "Option::is_none")] pub local: Option<LocalModelHealth>`.
- **Context-Truncation Probe (`starfall doctor` / onboarding)**:
  - Sends a single synthetic prompt containing a sentinel near the start padded to ~8k-16k tokens and verifies recall, catching silent 4k/8k context truncation (e.g., default Ollama `num_ctx`) and reporting concrete remediation (`OLLAMA_CONTEXT_LENGTH=32768`, `--ctx-size 32768`).
- **Resolution Precedence**:
  1. CSTL-injected `EngineRegistry` (`from_constellation_toml_sources`, including user-configured LAN GPU servers)
  2. STFL localhost auto-discovery (`127.0.0.1` / `::1`)
  3. OAuth subscription CLIs (`aether`, `codex`, `claude-code`, `gemini`)
- **Security**: Any non-loopback endpoint sets `remote_lan_unencrypted = true` and requires explicit user opt-in.

### 3.3 Contract 3 — 3-OS Audio Capture (Mic + System Loopback) & Desktop Voice Bridge (`sf-os` + `sf-execution` + CSTL `api_call.rs`)
- **Platform Backends (`sf-os::audio`)**:
  - macOS: `ScreenCaptureKit` audio stream (reuses Screen Recording permission; `constellation-host` already links `objc2-screen-capture-kit`) + `AVAudioEngine` mic
  - Windows: WASAPI loopback (`AUDCLNT_STREAMFLAGS_LOOPBACK`) + WASAPI mic
  - Linux: PipeWire / PulseAudio monitor source + mic
- **Protocol Types (`sf-protocol`)**:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum AudioSourceKind {
      Mic,
      SystemLoopback,
  }

  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct AudioCapabilities {
      pub mic_available: bool,
      pub loopback_available: bool,
      pub local_stt_ready: bool,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub note: Option<String>,
  }

  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct AudioTranscriptSegment {
      pub source: AudioSourceKind,
      pub started_at_ms: TimestampMs,
      pub ended_at_ms: TimestampMs,
      pub text: String,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub app_name: Option<String>,
  }
  ```
- **Host Injection Trait (`sf-execution`)**:
  ```rust
  pub trait AudioBridge: Send + Sync {
      fn capabilities(&self) -> AudioCapabilities;
      fn set_enabled(&self, source: AudioSourceKind, enabled: bool) -> anyhow::Result<()>;
      fn is_enabled(&self, source: AudioSourceKind) -> bool;
      fn recent_transcript(&self, source: Option<AudioSourceKind>, window_sec: u32) -> Vec<AudioTranscriptSegment>;
  }
  ```
  - Default in STFL: `NoopAudioBridge` / `LocalAudioBridge` (in-memory rolling 90s ring buffer, local STT).
  - CSTL Integration:
    - Unlock desktop `voice` call surface for authenticated Mac/Windows desktop app sessions (lifting iPhone-only `owner_device_required` gate for desktop person sessions while preserving `api_call.rs`'s `COUNTDOWN_MS = 1000` dispatch gate).
    - Expose `GET /v1/starfall/sessions/{id}/audio` and `POST /v1/starfall/sessions/{id}/audio` (`Class::Person`).
    - Add MCP `starfall` tool `action: "listen"` (`window_sec`, `source`).
- **Privacy Invariants**:
  - Both mic and system loopback default to **OFF** (explicit opt-in).
  - Persistent visible indicator whenever active.
  - In-memory rolling window only (never written to disk unless user explicitly saves).
  - Auto-pause when focused window is a protected/secure surface (`SurfacePolicy` deny or secure password entry).

### 3.4 Contract 4 — Sovereign ADE / Peer Agent Session Bus (`sf-protocol` + `sf-execution` + CSTL `hub`)
- **Protocol Types (`sf-protocol`)**:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum PeerState {
      Working,
      Idle,
      NeedsUser,
      Done,
      Unavailable,
  }

  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct PeerSessionSummary {
      pub app: String,
      pub session_id: String,
      pub title: String,
      pub state: PeerState,
      pub updated_at_ms: TimestampMs,
  }

  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct PeerMessage {
      pub role: String, // "user" | "agent" | "peer" | "system"
      pub text: String,
      pub at_ms: TimestampMs,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub sender: Option<String>,
  }
  ```
- **Host Injection Trait (`sf-execution`)**:
  ```rust
  #[async_trait::async_trait]
  pub trait PeerAgentBus: Send + Sync {
      async fn list(&self, app: Option<&str>) -> anyhow::Result<Vec<PeerSessionSummary>>;
      async fn read(&self, app: &str, session_id: &str, limit: usize) -> anyhow::Result<Vec<PeerMessage>>;
      async fn send(&self, app: &str, session_id: Option<&str>, text: &str, wait_reply: bool) -> anyhow::Result<PeerMessage>;
  }
  ```
- **Adapter Split**:
  - **STFL Standalone (`LocalPeerAgentBus`)**: Talks only to documented, sanctioned local interfaces (e.g., Antigravity local `conversations` HTTP API, Aether daemon, Codex/Claude CLI sessions). If an app lacks a sanctioned IPC channel, cleanly returns `Unavailable` so `StarfallBrain` falls back to GUI interaction.
  - **CSTL Embedded (`ConstellationPeerBus`)**: Injected into `StarfallBrain` via `.with_peer_bus(...)`, routing all `list/read/send` calls through CSTL `Hub` so peer messaging inherits CSTL approval policies, SQLite audit receipts, memory, and bot `handoff` permissions.
- **Framing & Safety**:
  - Every outbound peer message MUST carry explicit attribution framing (`[From Starfall, acting on owner's behalf]\n...`) so target agents never mistake peer messages for direct human authorization.
- **Action & API Additions**:
  - `ActionCommand::AgentStatus { app: Option<String> }`
  - `ActionCommand::AgentMessage { app: String, session_id: Option<String>, text: String, wait_reply: bool }`
  - CSTL HTTP: `GET /v1/starfall/peers`, `POST /v1/starfall/peers/send` (`Class::Person`)
  - CSTL MCP `starfall` tool: `action: "peers"`

### 3.5 Contract 5 — `"Show Me How"` Interactive Guide Mode (`sf-protocol` + `sf-overlay` + `sf-runtime`)
- **Mode Addition (`sf-protocol`)**:
  ```rust
  pub enum InputMode {
      DryRun,
      Background,
      Drive,
      Guide,
  }
  ```
- **Guide Step Schema (`sf-protocol`)**:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum GuideAdvance {
      ClickInRect,
      TreeChanged,
      ManualNext,
  }

  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct GuideStep {
      pub index: u32,
      pub total: u32,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub target_ref: Option<String>,
      pub rect: Rect,
      pub title: String,
      pub hint: String,
      pub advance_on: GuideAdvance,
  }
  ```
- **Overlay Command (`sf-overlay`)**:
  - Add `OverlayCommand::Guide { display: Rect, step: GuideStep }` rendering a Constellation Periwinkle (`#7b86eb`/`#606bd4`) pulse halo + 3D `byeol` cursor pointing at `step.rect` + compact step tooltip. No full-screen yellow border.
- **Non-Intrusive Guarantee**: `InputMode::Guide` MUST NEVER dispatch synthetic HID clicks/keystrokes and requires no exclusive `DesktopLease`.
- **CSTL Integration**:
  - `POST /v1/starfall/sessions/{id}/run` accepts `mode: "guide"`.
  - MCP `starfall` tool adds `action: "guide"` (`steps` or `task`), streaming `SessionEvent::GuideStepChanged` over `/v1/starfall/ws` so Constellation chat cards stay synchronized with the live on-screen guide.

### 3.6 Contract 6 — Non-Intrusive Background Execution & Desktop Lease Parity
- `InputMode::Background` executes exclusively via semantic rungs (`Rung::{AxAction, AxAttribute, Menu, PostToPid}`), preserving human pointer ownership and requiring no `DesktopLease`.
- CSTL workers default to `InputMode::Background` and promote to `InputMode::Drive` (acquiring `DesktopLease`) only when semantic rungs report unsupported / owner-drawn canvas.
- `DispatchShield` remains decoupled from `sf-hud` so both standalone HUD and CSTL side-panel overlays can register `avoid_points` callbacks cleanly.

---

## 4. Phased Rollout & Verification Matrix

| Phase | Repo Scope | Deliverables | Exit-0 Acceptance Gates |
|---|---|---|---|
| **Phase 0** | CSTL | Unify `sf-*` git rev to latest STFL `main` | CSTL `cargo test --workspace` + `frozen-identity` green |
| **Phase 1 (STFL `v0.5.0`)** | STFL only (additive, zero CSTL breakage) | 1. Bilingual 0-LLM `Reflex`<br>2. Local LLM manifests (`lmstudio`/`llamacpp`/`mlx`) + 32k context `doctor` + onboarding<br>3. `InputMode::Guide` + `sf-overlay` periwinkle guide | 3-OS CI (`macos/ubuntu/windows`) green; Reflex median `< 200 ms` measured; visual QA of Guide overlay |
| **Phase 2 (Joint `v0.6.0`)** | STFL + CSTL | 4. `sf-os::audio` (mic + 3-OS loopback) + `AudioBridge` + CSTL desktop `voice` unlock<br>5. `PeerAgentBus` + `LocalPeerAgentBus` + CSTL `ConstellationPeerBus` + `/v1/starfall/{audio,peers}` + MCP extensions | STFL 3-OS CI green + CSTL `starfall_tests.rs` & `api_call` countdown/privacy tests green |
