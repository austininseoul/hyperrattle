# RattleFX Test & Verification Report

All verification gates were executed directly against the RattleFX repository on Linux x86-64 (Rust 1.100.0, Edition 2024, `#![forbid(unsafe_code)]` across `rust-engine` and `rune-app`).

## Summary

| Gate | Command | Result |
|---|---|---|
| Crate DAG sync | `python3 tools/check_crates.py` | **PASS** — `crates.txt`, `BUILD.bazel`, `tools/rattle_to_rust.py`, and 11 `.rt` crates agree |
| Rattle -> Rust 1:1 transpiler | `python3 tools/rattle_to_rust.py --check` | **PASS** — `rust-engine/src/rt_core/` 100% up to date (10 files) |
| AnTT Formal Proof & Vector Suite | `python3 tools/check_proofs.py --strict-engine` | **PASS** — 383 `pub` theorems, 0 holes/sorry/admit/axioms, 11,790,253 numerical samples, 90/90 linked engine definitions verified |
| Engine Unit Tests (`rust-engine`) | `cargo test --manifest-path rust-engine/Cargo.toml --lib` | **PASS** — 105/105 passed, 0 warnings (incl. bit-identical fast-convolution vs naive) |
| 308 Effects & 84 Presets Parity | `cargo test --manifest-path rust-engine/Cargo.toml --test effects_308_parity` | **PASS** — 5/5 passed (all 308 visual + 13 audio effects & 84 presets executed in 32-bit float HDR) |
| Full E2E Workflows & Codecs | `cargo test --manifest-path rust-engine/Cargo.toml --test full_workflow_e2e` | **PASS** — 9/9 passed (4 showcases, OpenEXR 2.0 HDR, zero-FFmpeg MP4/HEVC/AV1/ProRes/WebM/GIF/WAV/AIFF, Lottie/dotLottie, AEP/AEPX, `.ecproj`, JS expressions, ExtendScript/ScriptUI, Render Queue + Source Protection, 38 blends, 9 layer styles, 7 masks, 4 track mattes, Puppet, 3D soft shadows) |
| Render Perf & Viewer RAM Cache | `cargo test --manifest-path rust-engine/Cargo.toml --test render_perf` | **PASS** — 2/2 passed (cache hit on revisit, invalidation on edit / options / purge / `ramCacheMb=0`, deterministic repeated renders) |
| MCP & TCP Control Channel | `cargo test --manifest-path rust-engine/Cargo.toml --test mcp_and_control` | **PASS** — 3/3 passed (JSON-RPC 2.0 stdio MCP, contact-sheet previews, `IoPolicy` confinement, HMAC-SHA256 challenge auth, HTTP smuggling defense) |
| AnTT Formula Linkage Tests | `cargo test --manifest-path rust-engine/Cargo.toml --test verification_formulas` | **PASS** — 8/8 passed (29.97 DF bijection over 20k frames, all 38 Rattle blend modes, Bezier partition of unity, 90/90 `vectors.tsv` links) |
| Rune GPU UI Harness & WCAG Audit | `cargo test --workspace --manifest-path tools/ui-harness/Cargo.toml` | **PASS** — 58/58 passed (53 harness + 5 `rattlefx_app` incl. WCAG AA contrast across all 4 palettes, 16 AE labels, 100+ SVG icons) |
| Visual UI Render Verification | `ui-harness render all --out docs/window --size 1440x900` | **PASS** — 9/9 1440×900 PNGs rendered & visually inspected (`main`, `graph_editor`, `particles`, `scene_3d`, `render_queue`, `home`, `effect_controls`, `flowchart`, `light_theme`) |

**Total Automated Tests Passed: 190 / 190 (0 failures) + 383 AnTT Theorems (0 errors).**
