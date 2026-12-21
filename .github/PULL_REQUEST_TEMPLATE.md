## Linked Issue

Closes #

## Summary

- What changed and why:

## Verification Checklist

- [ ] `cargo test --workspace --all-targets` passes locally
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes with 0 warnings
- [ ] 3-OS compatibility preserved (`macos`, `linux`, `windows` `#[cfg]` gates and stubs verified)
- [ ] If `crates/sf-overlay/objc/overlay_macos.m` changed: `clang -fsyntax-only -fobjc-arc -fmodules -Wall -Wextra -Werror` passes
- [ ] Safety invariants preserved (`SafetyGate`, secure-field masking, `HeldGuard`, atomic writes)
- [ ] Zero inline prose comments added in source files (rationale placed in commit message body)
- [ ] Regression tests added for new behavior or bug fixes

## Benchmarks (if claiming speed, memory, or token improvements)

- Command:
- Host (OS, CPU, display scale):
- Before vs After (median & range):
