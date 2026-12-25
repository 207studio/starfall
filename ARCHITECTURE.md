# Starfall Architecture

Starfall is a modular 10-crate Rust workspace designed around one principle: **use structured OS semantics first, drop to minimal visual perception only when needed, execute streamed actions optimistically with sub-millisecond drift guards, and keep the human in visual and conversational control at all times.**

<p align="center">
  <img src="./assets/architecture.svg" alt="Starfall 10-Crate Architecture" width="100%"/>
</p>

---

## 1. Crate Dependency Graph

```mermaid
flowchart TB
    CLI["sf-cli (starfall)"] --> RT["sf-runtime (StarfallBrain + RuntimeState)"]
    HUD["sf-hud (starfall-hud, Slint 1.19)"] --> RT
    HUD --> THEME["sf-ui-theme (Constellation Tokens)"]
    HUD --> OV["sf-overlay (starfall-overlay)"]
    HUD --> OS["sf-os (macOS / Linux / Windows / Mock)"]
    CLI --> OS

    RT --> PERC["sf-perception"]
    RT --> ENG["sf-engine"]
    RT --> SAFE["sf-safety"]
    RT --> OS
    RT --> OV
    RT --> PROTO["sf-protocol"]

    PERC --> PROTO
    ENG --> PROTO
    SAFE --> PROTO
    OS --> PROTO
    OV --> PROTO
```

Every crate boundary has a single responsibility:

- **`sf-protocol`**: Zero-I/O domain types (`UiTreeSnapshot`, `UiNode`, `ActionCommand`, `SafetyVerdict`, `PerceptionPacket`, `RunCheckpoint`, `SessionEvent`).
- **`sf-os`**: Sole home of OS desktop APIs (Accessibility, screen capture, app/URL launch, un-minimize & focus settling, `<1 ms` window/point probes, chunked UTF-16 input). Includes `MockOsBackend` for deterministic headless tests across all 3 OSes.
- **`sf-perception`**: Deterministic pure-Rust perception pipeline (AX normalization/hashing, semantic diff, pixel change gate, Retina 2×2 box downscaler, dirty-tile & zoomed JPEG encoding, Set-of-Mark badge rendering + Zero-AX 4×3 grid fallback, 42-group KO↔EN + spatial target resolver).
- **`sf-safety`**: Fail-closed safety boundary (`SafetyGate`, `HeldGuard`, `KillSwitch`) with bilingual EN/KO irreversible-action rules and a static destructive-command denylist applied to shell commands and to typed or pasted text.
- **`sf-engine`**: Pluggable planner drivers (`aether`, `codex`, `claude-code`, `gemini`, `antigravity`, `opencode`, `pi`, `ollama`, `vllm`, `demo`), Single-OAuth role resolution, cancellable NDJSON/SSE/ACP streaming, incremental line-command parser, and ranked delta prompts.
- **`sf-overlay`**: Out-of-process lightweight visual HUD (`starfall-overlay`, `469 KB` on macOS) controlled over non-blocking NDJSON stdin so overlay animations run off the Rust hot path and clean up automatically on EOF or drop.
- **`sf-runtime`**: Stateful execution engine (`StarfallBrain`, `RuntimeState`, `SkillCache`, `MemoStore`, `LocalDecider`, `AdaptiveBudget`, `CompletionGate`, `DisplayLockTable`, HTTP/WS router, MCP stdio server). The `auto` step profile picks `gui` or `browser` and never `shell`, which must be requested explicitly. `serve` refuses any non-loopback bind address.
- **`sf-ui-theme` & `sf-hud`**: Pure-Rust Slint 1.19 (`backend-winit`, `renderer-femtovg`) floating conversation bar with live steering, expandable agent speech bubbles, pinned memos, and full-screen Constellation Layout A annotation across macOS, Linux, and Windows.
- **`sf-cli`**: Unified CLI binary (`starfall`).

### `sf-os` platform layout
- **macOS** (`macos.rs`): AXUIElement, `CGEvent`, `NSPasteboard`.
- **Windows** (`windows/`): UI Automation, `SendInput`, delayed-render clipboard, GDI capture and Per-Monitor V2 DPI through the `windows` crate.
- **Linux** (`linux.rs`): session detection, input tools, clipboard, capture and setup checks in Rust; an embedded `python3` bridge reads AT-SPI2, windows and monitors.
- **Shared** (`desktop.rs`): Windows and Linux use one implementation for stale-reference, occlusion and secure-field checks.

---

## 2. Three-Tier Perception Ladder (`sf-perception` + `sf-os`)

Starfall minimizes token cost and latency by ascending perception tiers only when required:

1. **Tier 0 — Semantic AX Delta (~3.5 µs, ~340 tokens/turn)**:
   - Captures the target window's accessibility tree (`sf-os`), strips secure field values, normalizes coordinates, and hashes the tree.
   - On macOS Chromium/Electron apps (Chrome, Arc, VS Code, Electron apps, `ego lite`), `ensure_enhanced_ax` sets `AXEnhancedUserInterface` and `AXManualAccessibility` once per PID (bounded 128-PID cache) so full Web DOM nodes become directly targetable without vision.
   - Subsequent turns send only semantic `ElementsDelta` plus ranked high-signal nodes (capped at `120` prioritized nodes: focused → task keyword matches → interactive controls).
2. **Tier 1 — Pixel Change Gate + Dirty-Tile JPEG (`0.105 ms` gate)**:
   - When AX coverage drops below `0.35`, vision is forced, or `inspect`/`screenshot` is requested, Starfall captures a BGRA frame, masks secure fields to zero pixels, and computes dirty rectangles via `ChangeGate`.
   - Small changes transmit only the dirty tile (`~1.3 KB`, ~`9` tokens vs `~69 KB` full frame).
3. **Tier 2 — Retina Set-of-Mark (`@mN`) + Zero-AX Grid (`8.54 ms` release)**:
   - Renders numbered visual marks (`@m1..@m36`) directly onto a Retina 2×2 box-downscaled frame using raw slice operations (eliminating per-pixel closure overhead).
   - On opaque/Zero-AX surfaces (canvas, remote desktops, games), automatically falls back to a 4×3 coordinate grid so every region remains clickable.

---

## 3. Warp Streaming & Self-Healing Execution Loop (`sf-runtime`)

Inside `StarfallBrain::execute`, actions stream out of `EngineSession::plan_stream_cancellable` and execute **before the LLM finishes its response**:

- **Fast drift checks between streamed commands**:
  - `<0.3 ms` `fast_window_probe` detects unexpected focus shifts, sheets, or modals mid-batch.
  - Coordinate actions run `inspect_point` to verify the control under `(x, y)` did not change or become a secure field.
  - Full live AX walks run only before `@eN` or semantic label commands—skipping redundant walks before `type` or `press` chains.
- **Lazy inline `open_app` / `focus_app` batch continuation**:
  - When a batch emits `open_app "Calculator"` followed by semantic actions or hotkeys, Starfall refreshes the new app's AX tree and `WindowProbe` inline (up to 5×50 ms settle) and continues executing in **Turn 1**, while guarding against stale `@eN` references from the previous app (`Refs invalidated after app switch`).
- **Adaptive early-exit `wait`**:
  - Long `wait` steps sleep a 150 ms floor, cap blind desktop waits at 3 s, and poll `fast_window_probe` + AX hash every 60 ms—waking immediately once the UI transitions and stabilizes for one poll, or waking instantly on `stop()`.
- **Bounded `<600 ms` turn cancellation**:
  - Breaking a turn mid-stream immediately sends cancel/interrupt (`turn/interrupt`, `session/cancel`, or HTTP abort) and reaps unresponsive child processes cleanly.

- **Borrowed clipboard (`paste`)**:
  - Saves the clipboard, sets the text, sends the platform paste shortcut and restores the old contents. A secure target falls back to keystrokes.
- **Human handoff (`ask_user`)**:
  - `HumanInputBroker` parks the run in `RunState::NeedsHumanInput` and emits `SessionEvent::HumanInputRequired`. Resuming discards old references and observes the screen again. Callers with no answer channel (MCP, `starfall act`) stop with an error instead of waiting.
- **Dispatch shield**:
  - Before a pointer action, `DispatchShield` gives the HUD the target points. The bar collapses its bubbles, moves clear, lets clicks through and confirms before the action is sent.

---

## 4. Zero-LLM `SkillCache` & Persistent `MemoStore`

### `SkillCache` (`crates/sf-runtime/src/skill_cache.rs`)
- Persists verified multi-step traces atomically (temp file + rename) to `~/.cache/starfall/skills.json` (bounded 64-skill / 32-app LRU).
- **Automatic `@eN`/`@mN` → semantic promotion**: When an agent clicks `@e25` or `@m12`, `portable_skill_command` checks whether that node's label (or role-qualified label such as `"Search button"`) uniquely resolves back to the exact node in the live tree, upgrading brittle refs into portable semantic steps automatically.
- **Fail-closed replay**: Replays validate `entry_app`, run every step through live `resolve_ax_target` + `SafetyGate`, verify post-replay app & state hash change, and seamlessly invalidate and fall back to LLM planning if the UI changed.

### `MemoStore` (`crates/sf-runtime/src/memo.rs`)
- Unlike ephemeral floating bubbles that disappear between steps, `MemoStore` persists notes (`note`, `finding`, `steer`, `annotation`) atomically to `~/.cache/starfall/memo.json`.
- Pinned memos survive LRU eviction and are automatically injected into `EngineSession::set_memo_context` (delta-hashed to avoid redundant prompt churn) so Starfall keeps architectural facts, repo paths, and user steering across turns and runs.

---

## 5. Detached Overlay HUD (`sf-overlay`) & 3-OS Slint HUD (`sf-hud`)

- **`starfall-overlay`**: Runs as an isolated macOS `NSApplicationActivationPolicyAccessory` helper binary communicating over non-blocking NDJSON stdin (`OverlayCommand::Show | Hide | Quit`).
  - Uses `NSWindowSharingNone` (invisible to screen capture) and `ignoresMouseEvents = YES` (zero focus or click stealing).
  - Renders a sculpted **living Starfall Bot Cursor** with smooth 120Hz glide, click ripples, and 30Hz eye-tracking toward either the owner's live mouse cursor (`[NSEvent mouseLocation]`) or the HUD chat composer (`gaze: Option<Point>`).
  - Timers invalidate immediately on `Hide`/`Quit` for 0% idle CPU, and `Run::drop` guarantees cleanup even on cancel or panic.
- **`starfall-hud`**: Built on pure-Rust **Slint 1.19** (`backend-winit`, `renderer-femtovg`) with zero native C++ toolchain dependencies across macOS, Linux, and Windows:
  - **First-Run Setup**: A card window that polls permissions every 1.2 s, starts a native drag of `Starfall.app` on macOS, and glides into the bar. `--preview-onboarding` and `--preview-handoff` render sample data without starting an agent.
  - **Floating Chat + Live Steering**: Submit tasks when idle; type into the same composer mid-run to steer without restarting.
  - **Transparent Glass Capsule**: A frameless, always-on-top 560x56 bar whose empty regions show the live desktop; on macOS the desktop is blurred only behind painted capsules.
  - **Expandable Speech Bubbles**: The `byeol` face and message count toggle separate bubbles for replies, steps, and pinned memos; pins sync with `MemoStore`, and `SafetyGate` confirmations appear as their own card.
  - **Full-Screen Layout A Annotation**: Covers the entire display with its frozen frame (or the live desktop when capture is unavailable), classifies light clicks (`<8 px`) as numbered point marks and drags (`>=8 px`) as region boxes (`#ff4f2b` pen + `#12213a` navy badges), positions a 320px opaque mark-list corner panel that automatically dodges collisions across all 4 corners with a 12px margin, and sends structured `[Annotated Screen Context]` directly into Starfall.
