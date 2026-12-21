# Starfall Benchmarks & Reproduction Guide

All numbers reported in [README.md](../README.md) are **measured directly on real hardware** using committed commands—no synthetic extrapolation.

---

## 1. Reference Host Environment

- **Machine**: Apple Silicon (`macos-aarch64`)
- **Build profile**: Release (`lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`)
- **Workspace**: `starfall` (Rust 2024 edition)

---

## 2. Host Microbenchmarks (`starfall bench`)

### Reproduction Command

```sh
cargo build --release -p sf-cli -p sf-overlay
./target/release/starfall bench
./target/release/starfall bench --json
```

### Measured Release Results (5 trials, `macos/aarch64`, `debug=false`)

| Benchmark | Median | Min | Max | Description |
| :--- | ---: | ---: | ---: | :--- |
| `semantic_per_step` | **3.53 µs** | 3.22 µs | 7.69 µs | AX tree normalization, hashing, and semantic delta |
| `workflow_total` | **70.50 µs** | 61.71 µs | 143.04 µs | End-to-end multi-step mock workflow orchestration |
| `change_gate/frame` (`2560×1600`) | **105.38 µs** | 52.14 µs | 163.76 µs | BGRA frame diff and dirty-rectangle extraction |
| `parser+safety+ref` | **0.27 µs** | 0.27 µs | 0.38 µs | Action line parse + `SafetyGate` + ref resolution |
| `resolve_ko_en` | **10.65 µs** | 10.26 µs | 12.32 µs | 42-group KO↔EN + spatial semantic target resolution |
| `som_overlay/frame` (`2560×1600`) | **8,544.58 µs** (`8.54 ms`) | 7.17 ms | 12.34 ms | Retina 2×2 box downscale → `1280×800` + SoM badges + JPEG encode |
| `skill_cache_lookup` | **0.44 µs** | 0.40 µs | 0.78 µs | Exact normalized task lookup in bounded LRU `SkillCache` |

### Perception Token & Memory Footprint

| Metric | Measured Value | Comparison |
| :--- | :--- | :--- |
| Estimated per-turn tokens | **`340` tokens** | vs `14,000` full-screen baseline (**41.2× fewer**), vs `12,000` 1fps video (**35.3× fewer**) |
| Incremental dirty JPEG | **`1,329 B` (`9` tokens)** | vs `69,154 B` (`1,400` tokens) full frame (**52.0× smaller**) |
| Ring buffer memory cap | **`8,355,840 / 8,388,608 B`** (`500` frames) | Strictly bounded at `8 MiB` |
| Binary sizes (release, stripped) | **`5.1 MB`** (`starfall`) · **`469 KB`** (`starfall-overlay`) | Single native binaries |

---

## 3. Live Desktop End-to-End Speed Progression

### Reproduction Commands

```sh
# Cold run (bypassing SkillCache) with Aether Warp + live Bot Cursor HUD
time ./target/release/starfall run --fast --no-skill-cache "계산기 열고 234 x 56 계산해서 답 알려줘"

# Cold + Hot 0-LLM SkillCache pair
time ./target/release/starfall run --fast "계산기 열고 45 x 67 계산해줘"
time ./target/release/starfall run --fast "계산기 열고 45 x 67 계산해줘"

# Chromium / Electron Web DOM AX unlock check (read-only)
./target/release/starfall observe --app "ego lite"
```

### Measured Wall-Clock Progression (`macos-aarch64`)

| Milestone | Engine / Config | Turns | Commands | Wall Clock | Key Architectural Driver |
| :--- | :--- | ---: | ---: | ---: | :--- |
| **`v0.1.0` Cold** | Codex default (`effort=max`, `notify` hook) | 6+ | 10+ | `22.26 s` | Multi-turn `open_app` break + full AX walks + slow reasoning default |
| **`v0.2.0` Cold** | Codex `--fast` (`gpt-6.2-sol`, `effort=low`, `notify=[]`) | 2–3 | 8–9 | **`7.99 s` – `8.61 s`** | Inline `open_app` batching + adaptive `wait` + Retina 2×2 SoM (`8.54 ms`) |
| **`v0.3.0` Cold** | Aether `--fast` (`gpt-6-luna`, `service_tier=priority`, `120` nodes) | 1 | 6 | **`4.38 s`** | `2 ms` Rust boot + `202` Turn-0 tokens + live eye-tracking Bot Cursor |
| **`v0.2.0+` Hot Replay** | 0-LLM `SkillCache` (auto `@eN`/`@mN` → semantic promotion) | **0** | 7 | **`0.84 s`** | Zero LLM calls; live AX semantic resolution + `SafetyGate` + post-verify |

### Chromium Web DOM AX Unlock Evidence (`observed`)

- **Before (`v0.1.0`)**: `ego lite` (Chromium) exposed ~25 browser chrome nodes (`AX coverage ~0.04`), hiding web page controls inside an opaque container and forcing vision-only turns.
- **After (`v0.2.0+`)**: Automatic `AXEnhancedUserInterface` + `AXManualAccessibility` unlock exposes **695 live Web DOM nodes (`AX coverage: 1.00`)** on `Home / X`, making links, inputs, and buttons (`Post`, `Notifications`, address bar) directly clickable via AX at 0 screenshot tokens.

---

## 4. Caveats

- End-to-end LLM wall-clock time depends on upstream model provider latency, network RTT, and current desktop state; always compare cold runs across identical models and tiers.
- `starfall bench` measures pure local Rust perception, resolution, safety, caching, and orchestration cost with deterministic fixtures and zero network variance.
- Debug builds (`cargo test` / unoptimized `image` & JPEG crates) are slower on pixel encoding (`~111 ms` vs `8.54 ms` release); always run `starfall bench` on `--release` binaries when measuring throughput.
