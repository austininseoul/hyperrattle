# HyperRattle

**HyperRattle** combines Anthropic's **Rattle** (`anthropics/rattle`) + **RattleFX** (After Effects-class 32-bit HDR compositor, 308 effects, 3D ray-traced soft shadows, zero-FFmpeg codecs, formal AnTT proofs) with **HyperFrames** (HTML+CSS+JS/GSAP video authoring, agentic CLI, MCP tools, and browser studio) into a single pure-Rattle/Rust backend binary (`hyperframes` / `hyperrattle`) and a pure **Vite + TypeScript** browser studio (`web-studio/`).

- **Zero Chromium** required to lint, check, snapshot, or render MP4/HEVC/AV1/ProRes/WebM/GIF/EXR/dotLottie.
- **Zero FFmpeg** required to encode or mux video and audio.
- **Zero TypeScript/Node server daemon**: all backend rendering, HTTP/WS preview serving, and MCP stdio tooling run in `#![forbid(unsafe_code)]` Rust backed by 14 pure Rattle `.rt` crates verified by **537 formal AnTT theorems** (`0 holes, 0 sorry, 0 admit, 0 axioms`).

## Architecture

| Component | Path | Role |
| --- | --- | --- |
| Rattle `.rt` core + AnTT proofs | `crates/`, `proofs/` | 14 pure Anthropic Rattle crates (`hf_timeline`, `hf_layout`, `hf_html_patch`, color/blend/keyframe/3D/audio/safety) verified by 537 formal AnTT theorems (`16,512,479` numerical samples, real `antt` kernel check) |
| Native HDR compositor & codecs | `rust-engine/` | `#![forbid(unsafe_code)]` 32-bit float compositor, 308 effects, 3D ray-traced soft shadows, 38 blend modes, 9 layer styles, streaming parallel CAVLC H.264, HEVC, AV1, ProRes, WebM VP9, GIF, OpenEXR 2.0, dotLottie |
| HTML/CSS/JS/GSAP bridge | `hyperframes-bridge/` | Bidirectional HTML tokenizer/DOM with byte spans, CSS Flexbox/Grid cascade, sandboxed JS + GSAP timeline compiler, SVG compiler, lossless HTML patcher |
| Unified CLI & stdio MCP server | `hyperframes-cli/` | Single native binary (`hyperframes` / `hyperrattle`) with upstream-compatible commands (`lint`, `check`, `timeline`, `snapshot`, `render`, `preview`, `mcp`, `init`, `add`, `patch`, `exec`, `convert`, `doctor`, `verify`) and 20+ unified MCP tools |
| Pure-Rust preview daemon | `hyperframes-server/` | `axum`/`tokio` HTTP + WebSocket studio backend (zero Node/TS server) |
| WebAssembly engine | `hyperframes-wasm/` | `#![forbid(unsafe_code)]` `wasm32-unknown-unknown` build (`3.53 MiB` gzipped) exporting 10 formats in-browser |
| Vite browser studio & player | `web-studio/` | Pure Vite + TypeScript studio (`53.6 kB` gzipped JS) and standalone `<hyperframes-player>` (`7.7 kB` gzipped) |
| Benchmarks & E2E | `benchmarks/`, `e2e/` | Counterbalanced multi-trial benchmarks against upstream `heygen-com/hyperframes` + Playwright E2E suite |

## Quickstart

```bash
# Build native CLI binaries (hyperframes / hyperrattle)
cargo build --release --bin hyperframes --bin hyperrattle

# Validate and inspect a HyperFrames HTML project
./target/release/hyperframes lint path/to/project
./target/release/hyperframes check path/to/project
./target/release/hyperframes snapshot path/to/project --at 0.5,1.5,2.5

# Render H.264 MP4 (or hevc, av1, prores, webm, gif, exr, lottie) — zero Chrome, zero FFmpeg
./target/release/hyperframes render path/to/project -o out.mp4

# Launch unified MCP server (HyperFrames + RattleFX tools over stdio)
./target/release/hyperframes mcp --project path/to/project

# Launch live preview server
./target/release/hyperframes preview path/to/project
```

## Benchmarks vs OG `heygen-com/hyperframes`

Measured on a 16-core AMD EPYC-Genoa Linux host (`30.6 GiB` RAM) across **5 alternating counterbalanced trials** (`heygen-com/hyperframes 0.10.68` + Chrome 158 + FFmpeg 6.1.1 vs `HyperRattle 0.1.0`, commit `4ccfc45`, `0` failed runs; see [`benchmarks/results/SUMMARY.md`](benchmarks/results/SUMMARY.md)):

| Metric / Composition | OG HyperFrames (median) | HyperRattle (median) | Speedup | Tree PSS (OG / HR) |
| --- | --- | --- | --- | --- |
| CLI startup (`--version`) | `89.0 ms` | **`11.2 ms`** | **7.9x** | `58 MiB` / `5 MiB` (RSS) |
| `check --no-cache` (6 comps) | `2.30–3.68 s` | **`78–121 ms`** | **23.7x–41.2x** | `178–262` / `45–52 MiB` |
| `snapshot` cold (full res) | `1.85–2.60 s` | **`229–603 ms`** | **4.3x–9.1x** | `208–263` / `92–333 MiB` |
| `snapshot` warm (full res) | `1.10–1.76 s` | **`229–603 ms`** | **2.9x–5.8x** | — |
| `01-title-card` (1080p, 90f) | `7.14 s` (`12.6 fps`) | **`795 ms`** (`113.3 fps`) | **9.0x** | `1,205` / `1,020 MiB` |
| `02-lower-third` (1080p, 120f) | `7.16 s` (`16.8 fps`) | **`864 ms`** (`138.8 fps`) | **8.3x** | `1,472` / `800 MiB` |
| `03-social-vertical` (1080×1920, 90f) | `6.56 s` (`13.7 fps`) | **`656 ms`** (`137.3 fps`) | **10.0x** | `1,272` / `735 MiB` |
| `04-motion-shapes` (1080p, 90f) | `6.42 s` (`14.0 fps`) | **`987 ms`** (`91.2 fps`) | **6.5x** | `1,282` / `964 MiB` |
| `05-heavy-timeline` (1080p 50 SVG, 90f) | `8.10 s` (`11.1 fps`) | **`963 ms`** (`93.5 fps`) | **8.4x** | `1,394` / `715 MiB` |
| `06-uhd-4k` (3840×2160 4K, 90f) | `13.96 s` (`6.5 fps`) | **`2.98 s`** (`30.2 fps`) | **4.7x** | `3,131` / `2,661 MiB` |
| 8-way concurrent (`8 × 03-social-vertical`) | `1/8 ok` (`6.62 s`, locked) | **`8/8 ok` (`2.66 s`, `270.9` agg fps)** | **8x success / 2.5x wall** | — |
| Real 45 s production comp (`1,350` frames, `box-shadow`) | `17.60 s` (`76.7 fps`) | **`6.84 s`** (`197.4 fps`) | **2.57x** | — |

> **Output size note:** HyperRattle's pure-Rust `#![forbid(unsafe_code)]` H.264 encoder writes all-IDR `Intra16x16 + CAVLC` frames (no P/B inter-frame motion compensation), trading `5x–9x` larger MP4 files (`4.3–17.6 MB` vs FFmpeg `libx264` `0.48–3.40 MB`) for zero FFmpeg dependency and `O(cores)` streaming parallel encoding.

## Verification

- **Rattle + AnTT proofs**: `RATTLE_UPSTREAM=/path/to/rattle ./tools/verify-antt.sh` — `537` theorems verified by the official Anthropic `antt` kernel (`0 rejected, 0 holes, 0 axioms`).
- **Rust workspace tests**: `cargo test --workspace` — all engine, bridge, server, CLI, MCP, and `gpu_compute` suites passing.
- **WASM tests**: `cargo test --manifest-path hyperframes-wasm/Cargo.toml` — `90/90` passing, `0` clippy warnings.
- **Web Studio E2E**: Headless Chromium verification passing `7/7` interactive checks across `web-studio/dist/` and `player.html` with `0` console errors and `0` page errors.
