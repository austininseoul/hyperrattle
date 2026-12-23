<p align="center">
  <img src="docs/assets/banner.svg" alt="RattleFX — Motion Graphics & VFX Compositor in Pure Rattle and Rune GPU UI" width="100%" />
</p>

<p align="center">
  <a href="docs/GUIDE.md"><strong>User &amp; Developer Guide</strong></a> ·
  <a href="docs/PARITY.md"><strong>Parity Matrix</strong></a> ·
  <a href="docs/EFFECTS.md"><strong>308 Effects Catalog</strong></a> ·
  <a href="docs/ARCHITECTURE.md"><strong>Architecture</strong></a> ·
  <a href="docs/UI_DESIGN.md"><strong>Rune UI Design</strong></a> ·
  <a href="docs/TEST_REPORT.md"><strong>Test Report</strong></a> ·
  <a href="docs/PERFORMANCE.md"><strong>Performance</strong></a>
</p>

# RattleFX

**RattleFX** is a motion graphics, VFX compositing, and 3D animation studio built on a formally verified **pure Anthropic Rattle core** (`crates/*.rt`), **383 AnTT theorems** (`verification/`), a `#![forbid(unsafe_code)]` 32-bit float HDR Rust engine (`rust-engine/`), and a **Rune GPU desktop & web UI** (`rune-app/`). It runs as a native desktop studio, a command-line renderer/automation tool (`rattlefx-cli`), an HMAC-SHA256 authenticated loopback TCP control server, and a stdio Model Context Protocol (MCP) server for AI agents.

---

## Studio Screenshots (Rendered via Rune UI Harness)

![RattleFX Studio Workspace](docs/window/main.png)

| | |
| --- | --- |
| ![Graph Editor & Keyframe Curves](docs/window/graph_editor.png) | ![Particle Burst & Effect Controls](docs/window/particles.png) |
| ![3D Scene & Ray-Traced Soft Shadows](docs/window/scene_3d.png) | ![Render Queue & Expression Editor](docs/window/render_queue.png) |
| ![Effect Controls & 32-bit HDR Stack](docs/window/effect_controls.png) | ![Composition Flowchart](docs/window/flowchart.png) |
| ![Home Screen & Showcase Templates](docs/window/home.png) | ![Light Palette & Vector Lottie Badge](docs/window/light_theme.png) |

---

## Architecture

<p align="center">
  <img src="docs/assets/architecture.svg" alt="RattleFX Layered Architecture" width="100%" />
</p>

---

## Highlights

- **Verified Pure-Rattle Core:** **11 pure Rattle `.rt` crates** (4,413 lines, zero libc/stdlib) transpiled 1:1 into `rust-engine/src/rt_core/`, backed by **383 formal AnTT theorems** across 10 domain suites (0 holes, 0 `sorry`/`admit`, 0 axioms, 11.79M numerical samples, 90/90 linked engine definitions verified).
- **32-Bit Float HDR Compositor:** **38 blend modes**, **10 layer kinds** (Solid, Shape, Text, Footage, Precomp, Null, Adjustment, Camera, Light, Guide), **9 layer styles + Global Light**, 7 Bezier mask modes, 5 track matte modes, 19 shape items & path operators, Puppet Pin mesh deformer + spring physics, and sRGB / Linear / ACEScg / Rec.709 working spaces.
- **308 Built-in Effects & 84 Animation Presets:** All **308 built-in 32-bit float HDR effects** across **21 categories** (295 visual HDR + 13 stereo audio DSP) matching EffectCraft's `ec.<cat>.<name>` IDs, plus **84 animation presets** across 7 categories. See [`docs/EFFECTS.md`](docs/EFFECTS.md).
- **3D Engine & Ray-Traced Soft Shadows:** One-node/two-node cameras, thin-lens iris bokeh Depth of Field (9 iris shapes), Parallel/Spot/Point/Ambient lights with falloff, Wavefront OBJ/MTL & STL mesh rasterization, per-pixel Z-buffered intersecting 3D layer cards, and multi-sample ray-traced soft penumbra shadows.
- **Pure-Rust Codecs — ZERO FFmpeg:** **17 output formats** encoded natively in safe Rust (`#![forbid(unsafe_code)]`): MP4 (H.264, HEVC, AV1), QuickTime MOV (ProRes 422 HQ / 4444, Uncompressed), WebM (VP9, AV1 + Opus), OpenEXR 2.0 multi-channel HDR (`f16`/`f32`, `None`/`Rle`/`Zips`/`Zip`, RGBA + `Z` + `CryptoObject`), PNG/JPEG/TIFF/TGA sequences, Animated GIF, WAV/AIFF audio, plus bidirectional Lottie JSON & dotLottie (`.lottie`) and clean-room `.aep`/`.aepx` RIFX interchange.
- **Sandboxed Expressions & ExtendScript:** Pure-Rust JavaScript expression evaluator (`wiggle`, `noise`, `loopIn`/`loopOut`, `smooth`, `posterizeTime`, `sampleImage`, legacy vector array math, `propertyGroup`, 2D/3D coordinate transforms) plus an ExtendScript (`.jsx`) & ScriptUI runtime.
- **Full Desktop Studio (Rune UI):** **18 studio panels**, **16 interactive tools**, **15 dialogs**, **10 workspaces**, **4 WCAG-AA verified palettes** (`Dark`, `Medium`, `Gray`, `Light`), **16 After Effects label colors**, and **9 named headless UI scenes**.
- **Automation, CLI & MCP:** **647 registered undoable & query commands** across 30 menus, **14 CLI subcommands**, an HMAC-SHA256 authenticated loopback TCP control server, and a **12-tool / 4-resource MCP server** with strict `IoPolicy` confinement.
- **Fast GPU + CPU Rendering:** optional `wgpu` compute backend (8 WGSL shaders: separable blur, fused 6-pass Glow, Light Burst, Gradient Ramp, all 38 blend modes, 2D affine warp; auto-selected on hardware GPUs), exact ROI-aware parallel CPU kernels (**0 changed pixels**), native Half/Quarter reduced-resolution preview (**32–39 ms / 26–31 fps** at Quarter+Draft on 4 CPU cores), opt-in Draft quality, and an AE-style viewer RAM cache (**9.6 ms** cache hit). See [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md).

---

## Quick Start

Requires Rust (Edition 2024; tested with Rust 1.100.0).

### 1. Build the Engine & CLI

```bash
cargo build --release --manifest-path rust-engine/Cargo.toml
```

### 2. CLI Examples

```bash
CLI=rust-engine/target/release/rattlefx-cli

# Create a new 1080p30 project
$CLI new project.ecproj --name "Lower Third" --width 1920 --height 1080 --fps 30 --duration 5

# Build any of the 4 flagship showcases (title | particles | 3d | lottie) and render a frame
$CLI showcase title --out title.ecproj --render title.png --time 1.25
$CLI showcase particles --out particles.ecproj --render particles.png --time 1.5
$CLI showcase 3d --out scene3d.ecproj --render scene3d.exr --time 1.0

# Inspect project, list all 647 commands, or search all 308 effects
$CLI info title.ecproj
$CLI commands --menu Layer
$CLI effects --category "Color Correction"

# Execute any command or keyframe properties directly
$CLI exec project.ecproj layer.newSolid --params '{"name":"Backdrop","color":"#101828"}'
$CLI set project.ecproj --layer Backdrop --prop Transform.Opacity --value 100 --time 0.5

# Render stills (PNG/JPEG/EXR/TIFF/TGA/BMP/HDR) or pure-Rust video (MP4/MOV/WebM/GIF)
$CLI render title.ecproj --out frame.png --time 1.25
$CLI render title.ecproj --out movie.mp4 --format h264

# Bidirectional Lottie JSON / dotLottie (.lottie)
$CLI showcase lottie --out badge.ecproj
$CLI export-lottie badge.ecproj --out badge.lottie
$CLI import-lottie badge.lottie --out roundtrip.ecproj
```

### 3. MCP Server Setup (AI Agents)

This repository ships a ready [`.mcp.json`](.mcp.json):

```json
{
  "mcpServers": {
    "rattlefx": {
      "command": "rust-engine/target/release/rattlefx-cli",
      "args": ["mcp"]
    }
  }
}
```

Grant explicit filesystem roots when allowing disk reads/writes:

```bash
rust-engine/target/release/rattlefx-cli \
  --automation-read-root /path/to/assets \
  --automation-write-root /path/to/output \
  mcp
```

### 4. Desktop Studio Window (Rune)

The desktop window (`rune-app/`) uses the [Rune](https://github.com/anomalyco/rune) GPU UI framework located at `../rune-upstream`:

```bash
git clone https://github.com/anomalyco/rune.git ../rune-upstream
cargo run --release --manifest-path rune-app/Cargo.toml
```

---

## Tests & Formal Verification

All verification, engine, and headless UI tests run without a display server or FFmpeg (**196 / 196 automated tests passing + 383 AnTT theorems verified**):

```bash
# 1. Verify the 11 pure-Rattle crate graph & 1:1 transpiled rt_core sync
python3 tools/check_crates.py
python3 tools/rattle_to_rust.py --check

# 2. Verify all 383 AnTT theorems, zero-hole audit, 11.79M numerical samples & 90 engine symbol links
python3 tools/check_proofs.py --strict-engine

# 3. Run all Rust engine unit + 308-effect + E2E + MCP/control + AnTT formula tests (128 tests)
cargo test --manifest-path rust-engine/Cargo.toml

# 4. Run the headless Rune UI harness test suite + WCAG AA contrast audit (58 tests)
cargo test --workspace --manifest-path tools/ui-harness/Cargo.toml

# 5. Re-render all 9 flagship 1440x900 UI screenshots
cargo run --manifest-path tools/ui-harness/Cargo.toml -- render all --out docs/window --size 1440x900
```

---

## Documentation

| Document | Contents |
| --- | --- |
| [`docs/GUIDE.md`](docs/GUIDE.md) | Complete user & developer guide: panels, shortcuts, showcases, expressions, codecs, CLI & MCP |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | Layered architecture, 11 Rattle crates -> `rt_core`, engine subsystems, security & Rune UI |
| [`docs/EFFECTS.md`](docs/EFFECTS.md) | Complete reference of all **308 built-in 32-bit float HDR effects** (21 categories) and **84 animation presets** |
| [`docs/PARITY.md`](docs/PARITY.md) | Subsystem-by-subsystem EffectCraft parity matrix, verified source counts, and honest limits |
| [`docs/UI_DESIGN.md`](docs/UI_DESIGN.md) | Design tokens, 4 WCAG-AA palettes, 16 AE label colors, typography, 18 panels, 16 tools, 15 dialogs & 9 scenes |
| [`docs/TEST_REPORT.md`](docs/TEST_REPORT.md) | Full automated verification results across all 5 CI gates (196 tests + 383 theorems) |
| [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md) | `wgpu` WGSL GPU compute backend, native Half/Quarter preview, Draft quality, exact CPU kernels & benchmarks |
| [`verification/VERIFICATION.md`](verification/VERIFICATION.md) | Formal verification summary for all **383 AnTT theorems** across 9 domain suites + aggregator |
| [`assets/icons/rattlefx-logo.svg`](assets/icons/rattlefx-logo.svg) | Vector SVG app emblem (`512×512`) |
| [`ATTRIBUTION.md`](ATTRIBUTION.md) | Public specifications, SIL OFL 1.1 fonts, icons, Rust crate dependencies, and related projects |

## License

Licensed under the **Apache License, Version 2.0** ([`LICENSE`](LICENSE)).
