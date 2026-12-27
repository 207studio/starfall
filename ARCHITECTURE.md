# Starfall Architecture

## Package Map (Blood 0.0.22)

| Package | Responsibility |
|---|---|
| `protocol` | Shared wire types: `ActionCommand`, `UiTreeSnapshot`, `UiNode`, `TaskRunRequest`, `TaskRunStatus`, `SessionEvent`, `OverlayCommand` |
| `safety` | `KillSwitch`, effect classification (`ReversibleUi`, `StateMutating`, `ExternalSideEffect`, `Irreversible`, `CredentialAccess`), safety policy, snapshot redaction |
| `perception` | AX tree diff/hashing, Set-of-Marks assignment, KO/EN target resolution, 0-LLM reflexes |
| `execution` | Shareable OS/service contracts, persistent `--daemon` `NativeOsBackend`, `DisplayLockTable`, local shell/audio/peer bridges, `MockOsBackend` |
| `engine` | `Planner` service, `LivePlanner` (OpenAI-compatible HTTP + CLI fallback), provider registry, target/window identity helpers |
| `verify` | Target re-verification before acting, mode-aware dispatch, adaptive expected-effect settle, step receipts |
| `runtime` | Step loop, approval queue, human-input broker, suspend/resume continuations, skill cache, `DispatchShield`, doctor report |
| `server` | Loopback HTTP server with `http.WorkerPool` (non-blocking `/stop` and `/health`), typed error/permission codes, MCP stdio adapter, overlay NDJSON driver |
| `cli` | Argument parsing, platform binary discovery, `up`/`serve`/`run`/`observe`/`doctor`/`mcp` entrypoints |

## Concurrency & Stop Path

- Blocking endpoints (`/run`, `/ask`, `/approve`, `/respond`, `/observe`, `/cursor-context`, `/doctor`) execute on `http.WorkerPool` workers.
- Control endpoints (`/stop`, `/health`, `/events`, `/approvals`, `/overlay`, `/summon`) execute directly on the HTTP reactor thread so `/stop` trips the `KillSwitch` without waiting for an active run.

## Native Shell Contract

- Each OS provides a thin persistent `--daemon` process speaking NDJSON over stdin/stdout for `permissions`, `observe`, `cursor_pos`, `element_at`, `click`, `type`, `paste`, `key_combo`, `scroll`, `drag`, `open_app`, `open_url`, `ax_action`, `ax_set_value`, and `frame_hash`.
- macOS additionally provides `starfall-hud` (AppKit floating `NSPanel` + `WKWebView`, `⇧+⇧` chord, interactive picker, ROI PNG crop upload) and `starfall-overlay` (click-through star cursor and guide ring).

## Coordinator Boundary (Constellation)

- Starfall owns local pointing, observation, safety gating, desktop lease, execution, verification, and stop.
- External coordinators (such as Constellation) own conversation, long-term memory, projects, multi-device routing, and AppShot (`⌘+⌘`).
- Communication is strictly over loopback HTTP (`/v1/starfall/*`), stdio MCP, and overlay NDJSON.
