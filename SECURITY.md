# Security Policy

## Scope & Guarantees

Starfall controls local desktop input and reads Accessibility trees. Its security model enforces:

1. **Loopback-only HTTP binding**: The server refuses non-loopback hosts (`127.0.0.1`, `localhost`, `::1`) and validates `Host`/`Origin` headers.
2. **Local control authorization**: Setting `STARFALL_SECRET` requires a matching `X-Starfall-Secret` header on `/v1/starfall/approve` and `/v1/starfall/respond`.
3. **Secure field redaction**: Password/secure AX fields are redacted (`[redacted]`, empty value) before reaching planners or HUD answers, and direct typing into secure fields is denied by `safety.evaluate`.
4. **Explicit confirmation for high-impact actions**: Irreversible UI actions (send, pay, delete, permission changes), shell commands, credential fills, and destructive shortcuts require confirmation and re-verify target identity before execution.
5. **Typed permission separation**: Missing OS permissions (`accessibility`, `screen_recording`, `automation`) return structured `permission_missing` refusals instead of generic errors.
6. **Drive-only takeover**: Synthetic OS inputs are tagged (`eventSourceUserData` on macOS) so real human input during active driving immediately pauses the run and releases owned inputs.

## Reporting a Vulnerability

Please open a private security advisory on GitHub rather than filing a public issue.
