# HyperRattle

**HyperRattle** combines Anthropic's **Rattle** (`anthropics/rattle`) + **RattleFX** (After Effects-class 32-bit HDR compositor, 308 effects, 3D ray-traced soft shadows, zero-FFmpeg codecs, formal AnTT proofs) with **HyperFrames** (HTML+CSS+JS/GSAP video authoring, agentic CLI, MCP tools, and browser studio) into a single pure-Rattle/Rust backend binary (`hyperframes` / `hyperrattle`) and a pure **Vite + TypeScript** browser studio (`web-studio/`).

![HyperRattle vs. HyperFrames Benchmark](docs/benchmarks.png)

- **Zero Chromium** required to lint, check, snapshot, or render MP4/HEVC/AV1/ProRes/WebM/GIF/EXR/dotLottie.
- **Zero FFmpeg** required to decode, encode, or mux video and audio (`ldd` links only `libc`, `libm`, and `libgcc_s`).
- **Production-compressed outputs smaller than FFmpeg `libx264`**: default H.264 High profile (CABAC + P/B-frames + CRF/VBR + LC-AAC audio muxing) plus compressed HEVC, AV1, WebM VP9, and ProRes 422 HQ powered by pure-Rust MIT/Apache-2.0 [`storytold/craft-libs`](https://github.com/storytold/craft-libs).
- **Zero TypeScript/Node server daemon**: all backend rendering, HTTP/WS preview serving, and MCP stdio tooling run in `#![forbid(unsafe_code)]` Rust backed by 14 pure Rattle `.rt` crates verified by **537 formal AnTT theorems** (`0 holes, 0 sorry, 0 admit, 0 axioms`).

## Architecture

| Component | Path | Role |
| --- | --- | --- |
| Rattle `.rt` core + AnTT proofs | `crates/`, `proofs/` | 14 pure Anthropic Rattle crates (`hf_timeline`, `hf_layout`, `hf_html_patch`, color/blend/keyframe/3D/audio/safety) verified by 537 formal AnTT theorems (`16,512,479` numerical samples, real `antt` kernel check) |
| Native HDR compositor & codecs | `rust-engine/` | `#![forbid(unsafe_code)]` 32-bit float compositor, 308 effects, 3D ray-traced soft shadows, 38 blend modes, 9 layer styles, native MP4 H.264/AAC footage decoding, pure-Rust compressed H.264/HEVC/AV1/VP9/ProRes + LC-AAC muxing (`craft-codecs`), plus `--intra-only` parallel CAVLC H.264, GIF, OpenEXR 2.0, dotLottie |
| HTML/CSS/JS/GSAP bridge | `hyperframes-bridge/` | Bidirectional HTML tokenizer/DOM with byte spans, CSS Flexbox/Grid cascade, sandboxed JS + GSAP timeline compiler, SVG compiler, native MP4/AAC asset import, lossless HTML patcher |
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

# Render production-compressed H.264 MP4 with LC-AAC audio — zero Chrome, zero FFmpeg
./target/release/hyperframes render path/to/project -o out.mp4 --crf 23 --preset balanced

# Target exact bitrate or select compressed HEVC / AV1 / WebM VP9 / ProRes 422 HQ
./target/release/hyperframes render path/to/project -o out-15m.mp4 --bitrate 15000
./target/release/hyperframes render path/to/project -o out-av1.mp4 --format av1 --crf 28

# Ultra-fast scratch/intermediate H.264 mode (parallel all-IDR CAVLC)
./target/release/hyperframes render path/to/project -o scratch.mp4 --intra-only

# Launch unified MCP server (HyperFrames + RattleFX tools over stdio)
./target/release/hyperframes mcp --project path/to/project

# Launch live preview server
./target/release/hyperframes preview path/to/project
```

## Benchmarks vs OG `heygen-com/hyperframes`

Measured on a 16-core AMD EPYC-Genoa Linux host (`30.6 GiB` RAM) against `heygen-com/hyperframes 0.10.68` (Chrome 158 + FFmpeg 6.1.1, `0` failed runs; see [`benchmarks/results/SUMMARY.md`](benchmarks/results/SUMMARY.md)):

### 1. Production-Compressed Default (`--crf 23 --preset balanced`, High Profile CABAC + P/B-frames)

| Composition | OG HyperFrames (Chrome + FFmpeg `libx264`) | HyperRattle Default (`--crf 23`) | Speedup | Size Ratio |
| --- | --- | --- | --- | --- |
| `01-title-card` (1080p, 90f) | `7.14 s` · `0.55 MB` | **`2.13 s` · `0.18 MB`** | **3.4x faster** | **3.0x smaller** |
| `02-lower-third` (1080p, 120f) | `7.16 s` · `0.53 MB` | **`2.32 s` · `0.25 MB`** | **3.1x faster** | **2.1x smaller** |
| `03-social-vertical` (1080×1920, 90f) | `6.56 s` · `0.48 MB` | **`2.11 s` · `0.30 MB`** | **3.1x faster** | **1.6x smaller** |
| `04-motion-shapes` (1080p, 90f) | `6.42 s` · `0.82 MB` | **`2.29 s` · `0.48 MB`** | **2.8x faster** | **1.7x smaller** |
| `05-heavy-timeline` (1080p 50 SVG, 90f) | `8.10 s` · `1.78 MB` | **`2.42 s` · `1.12 MB`** | **3.3x faster** | **1.6x smaller** |
| `06-uhd-4k` (3840×2160 4K, 90f) | `13.96 s` · `3.40 MB` | **`5.51 s` (`5.12 s` speed) · `0.95 MB`** | **2.5x–2.7x faster** | **3.6x smaller** |

Multi-codec compressed outputs on `01-title-card` (1080p, 90f, all verified via `ffprobe` with zero errors):
- **H.264 High (`--format h264`)**: `0.18 MB` (`2.16 s`)
- **HEVC Main (`--format hevc`)**: `0.18 MB` (`22.04 s`)
- **AV1 Main (`--format av1`)**: `0.11 MB` (`30.12 s`)
- **WebM VP9 (`--format webm`)**: `0.31 MB` (`11.61 s`)
- **Apple ProRes 422 HQ (`--format prores`)**: `37.56 MB` (`2.46 s`, 10-bit `yuv422p10le`)

### 2. Agent Inner Loop, Concurrency & `--intra-only` Scratch Mode

5 alternating counterbalanced trials (`0` failed runs):

| Metric / Composition | OG HyperFrames (median) | HyperRattle (median) | Speedup | Tree PSS (OG / HR) |
| --- | --- | --- | --- | --- |
| CLI startup (`--version`) | `89.0 ms` | **`11.2 ms`** | **7.9x** | `58 MiB` / `5 MiB` (RSS) |
| `check --no-cache` (6 comps) | `2.30–3.68 s` | **`78–121 ms`** | **23.7x–41.2x** | `178–262` / `45–52 MiB` |
| `snapshot` cold (full res) | `1.85–2.60 s` | **`229–603 ms`** | **4.3x–9.1x** | `208–263` / `92–333 MiB` |
| `snapshot` warm (full res) | `1.10–1.76 s` | **`229–603 ms`** | **2.9x–5.8x** | — |
| `01`–`05` 1080p (`--intra-only`) | `6.42–8.10 s` | **`656–987 ms`** (`91–139 fps`) | **6.5x–10.0x** | `1,205–1,472` / `715–1,020 MiB` |
| `06-uhd-4k` 4K (`--intra-only`) | `13.96 s` (`6.5 fps`) | **`2.98 s`** (`30.2 fps`) | **4.7x** | `3,131` / `2,661 MiB` |
| 8-way concurrent (`8 × 03-social-vertical`) | `1/8 ok` (`6.62 s`, locked) | **`8/8 ok` (`2.66 s`, `270.9` agg fps)** | **8x success / 2.5x wall** | — |
| Real 45 s production comp (`1,350` frames, `box-shadow`) | `17.60 s` (`76.7 fps`) | **`6.84 s`** (`197.4 fps`) | **2.57x** | — |

## Verification

- **Rattle + AnTT proofs**: `RATTLE_UPSTREAM=/path/to/rattle ./tools/verify-antt.sh` — `537` theorems verified by the official Anthropic `antt` kernel (`0 rejected, 0 holes, 0 axioms`).
- **Rust workspace tests**: `cargo test --workspace` — `426/426` tests passing across `rattlefx-engine`, `hyperframes-bridge`, `hyperframes-server`, and `hyperframes-cli` (`0` failed), plus `0` clippy warnings on bridge/server/CLI.
- **WASM tests**: `cargo test --manifest-path hyperframes-wasm/Cargo.toml` — `90/90` passing, `cargo check` clean.
- **Web Studio E2E**: Headless Chromium verification passing `7/7` interactive checks across `web-studio/dist/` and `player.html` with `0` console errors and `0` page errors.
