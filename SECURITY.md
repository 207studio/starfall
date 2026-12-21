# Security Policy & Threat Model

Starfall drives real desktop input and optional local shell commands. Every crate enforces explicit, fail-closed safety boundaries rather than relying on LLM obedience.

---

## 1. Safety Boundaries

### Bilingual Irreversible Action Gate (`sf-safety::SafetyGate`)
Before dispatching any command—whether planned by an LLM, replayed from `SkillCache`, or resolved from a semantic label / `@mN` visual mark—`SafetyGate::assess` classifies it as `Allow`, `Confirm`, or `Deny`:

- **Two-pass verification**: Semantic and `@mN` targets are assessed **before** resolution and **again after** resolving to a concrete AX node or screen coordinate so a benign-looking label can never resolve onto a protected or irreversible control.
- **EN/KO irreversible confirmation (`SafetyAction::Confirm`)**: Actions targeting send, post, publish, submit, delete, remove, pay, purchase, checkout, transfer, wire, grant, `전송`, `발송`, `게시`, `등록`, `삭제`, `결제`, `구매`, `송금`, `이체`, or `승인` require explicit human approval via `ConfirmBroker` with a bounded timeout (`confirm_timeout_ms`), and Starfall verifies the live UI tree hash did not change during the confirmation window (`Target changed during confirmation`).
- **Destructive shell denylist (`SafetyAction::Deny`)**: Case-insensitive, token-aware filtering denies destructive commands (`rm -rf`, `mkfs`, `dd`, `shutdown`, `reboot`, `sudo`, `chmod 777`, piped remote execution such as `curl ... | sh`, destructive git force pushes, etc.).

### Secure Field Protection & Pixel Masking
- Any AX node marked `secure = true` (password inputs, PIN fields, secure text areas) has its value stripped before entering `UiTreeSnapshot`, `PerceptionPacket`, prompt builders, audit receipts, or WebSocket events.
- Before encoding any screenshot or dirty tile, `mask_secure_fields` overwrites the exact scaled bounding boxes of every secure node in the raw BGRA buffer with opaque zero bytes (`0x00`).
- Visual `@mN` coordinate clicks additionally run `inspect_point` on the live backend and fail closed (`SafetyDenied`) if a secure control sits underneath the point.

### Input Hygiene & Killswitch (`sf-safety`)
- **`HeldGuard`**: Tracks every held modifier key and mouse button and releases them in reverse order (mouse before modifiers) automatically on `Drop`, including during task cancellation or panic unwinding.
- **`KillSwitch` (`Esc×2`)**: Double-tap Escape within the inclusive window immediately interrupts running LLM sessions, cancels pending confirmations, releases held inputs, and hides the overlay HUD.

### Overlay Isolation (`sf-overlay`)
- The macOS HUD runs as a separate unprivileged accessory process (`NSWindowSharingNone`, `ignoresMouseEvents = YES`) with non-blocking NDJSON stdin—so Starfall's own UI can never steal keyboard focus, intercept clicks, or leak into captured screenshots.

### Secret Hygiene & Persistence (`sf-runtime`, `sf-engine`)
- `MemoStore` (`memo.json`) and `SkillCache` (`skills.json`) write atomically via temp-file + rename and reject entries containing password/secret hints or common credential prefixes (`sk-ant-`, `sk-proj-`, `ghp_`, `github_pat_`, `Bearer `, `password=`, `api_key=`).
- `sf-engine` stderr diagnostics retain only a bounded tail with bearer tokens redacted even when split across read chunk boundaries.

### Multi-Tenant Server Isolation (`sf-runtime::constellation`)
- When mounted over HTTP/WebSocket (`starfall serve` or `mounted_router`), `ConstellationAuthPolicy` enforces per-workspace and per-owner (`Principal`) scoping on runs, confirmations, stops, pauses, checkpoints, and WebSocket event streams.
- Audit receipts (`AuditReceipt`) pair every `Intent` and `Result` dispatch with sequence numbers and tree hashes without logging raw typed text or screenshot pixels.

---

## 2. Known Platform Caveats (Honest)

- **Local shell execution**: Inline `shell` commands run with the invoking user's OS privileges filtered by `SafetyGate`'s static denylist—not an OS kernel sandbox. Pass `--no-shell` if you want strict GUI-only execution without shell access, or pair Starfall with a sandboxed harness such as [Aether](https://github.com/207studio-founder/aether) (`--sandbox strict`).
- **Accessibility / Screen Recording permissions**: Desktop control inherently requires OS accessibility permissions granted explicitly by the host user. Starfall never attempts to bypass OS permission dialogs or system protections.

---

## 3. Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

1. Use [GitHub Private Security Advisories](https://github.com/207studio/starfall/security/advisories/new) for this repository, or contact `security@207studio.dev`.
2. Include OS/version, affected crate, minimal reproduction steps, and impact assessment.
3. We aim to acknowledge reports within 48 hours and ship a fix + regression test before public disclosure.
