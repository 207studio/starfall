# Contributing to Starfall

Thank you for helping make **Starfall** faster, safer, and rock-solid across macOS, Linux, and Windows.

---

## Prerequisites

- **Rust** stable toolchain (2024 edition, with `clippy` component)
- **macOS** (for native AX / CoreAnimation `sf-overlay` development): Xcode Command Line Tools (`clang`)
- **Linux / Windows**: Standard Rust toolchain (`sf-hud` uses Slint `renderer-femtovg`, with `renderer-software` as the fallback and no C++ Skia)
- **Optional (fast multi-worktree builds)**: [Houston (`hstn`)](https://github.com/207studio-oss/houston)

---

## Local Verification Workflow

Run these checks before opening any pull request:

```sh
# 1. Run the full workspace test suite
cargo test --workspace --all-targets

# 2. Enforce zero clippy warnings across all crates & targets
cargo clippy --workspace --all-targets -- -D warnings

# 3. Build optimized release binaries & run host microbenchmarks
cargo build --release -p sf-cli -p sf-overlay -p sf-hud
./target/release/starfall bench
./target/release/starfall doctor
```

On macOS, if you touch `crates/sf-overlay/objc/overlay_macos.m`, also verify Objective-C syntax with warnings treated as errors:

```sh
clang -fsyntax-only -fobjc-arc -fmodules -Wall -Wextra -Werror crates/sf-overlay/objc/overlay_macos.m
```

---

## Engineering Standards

1. **3-OS simultaneous compilation**: Every PR must compile cleanly and pass `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace --all-targets` on **macOS, Linux, and Windows**. Keep platform-specific APIs strictly gated behind `#[cfg(target_os = "...")]` modules with clean stubs or cross-platform fallbacks.
2. **Zero prose comments in source code**: Let clear names, small typed helpers, and tests carry intent. Keep only required compiler directives (`#[allow(...)]`) and legal notices; explain non-obvious design constraints in the commit message body (`Why: path::symbol — reason`).
3. **Fail-closed safety & atomic persistence**: Never bypass `SafetyGate`, never leak secure-field values or pixels into observations/events/memos, and always persist files atomically via temp-file + rename.
4. **Focused commits**: Prefer single-crate commits with clear Conventional Commit subjects (`feat(sf-hud): ...`, `perf(sf-perception): ...`, `fix(sf-os): ...`).
5. **Measured claims**: Any performance or token-reduction PR must include exact before/after numbers and the exact benchmark command used.

---

## Pull Request Process

1. For large architectural changes, open a **Feature / Architecture RFC** issue first so we align on data shapes and OS boundaries.
2. Branch from `main`, keep diffs minimal and root-cause oriented, and include regression tests for every bug fix or edge case.
3. Fill out `.github/PULL_REQUEST_TEMPLATE.md` completely with observed verification output.
