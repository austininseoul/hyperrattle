# RattleFX

RattleFX is a motion graphics, VFX compositing, and 3D animation studio built on a formally verified pure-Rattle core (`crates/*.rt`), a safe 32-bit float HDR Rust engine (`rust-engine/`), and a Rune GPU desktop & web UI (`rune-app/`). It runs as a native desktop studio, a command-line renderer/automation tool (`rattlefx-cli`), an authenticated loopback TCP control server, and a stdio Model Context Protocol (MCP) server for AI agents.

![RattleFX Studio Workspace](docs/window/main.png)

| | |
| --- | --- |
| ![Graph Editor & Keyframe Curves](docs/window/graph_editor.png) | ![Particle Burst & Effect Controls](docs/window/particles.png) |
| ![3D Scene & Ray-Traced Soft Shadows](docs/window/scene_3d.png) | ![Render Queue & Export](docs/window/render_queue.png) |

![RattleFX Home Screen](docs/window/home.png)

## Highlights

- **Verified Pure-Rattle Core:** **11 pure Rattle `.rt` crates** (4,413 lines, zero libc/stdlib) transpiled 1:1 into `rust-engine/src/rt_core/`, backed by **383 formal AnTT theorems** across 11 `.antt` files (0 holes, 0 `sorry`/`admit`, 0 axioms, 0 open `grind` steps, ~11.8M numerical samples, 56 verified engine symbol links).
- **32-Bit Float HDR Compositor:** **38 blend modes**, **10 layer kinds** (Solid, Shape, Text, Footage, Precomp, Null, Adjustment, Camera, Light, Guide), **9 layer styles + Global Light**, 7 Bezier mask modes, 5 track matte modes, and sRGB / Linear / ACEScg / Rec.709 color spaces.
- **308 Built-in Effects & 84 Animation Presets:** All **308 built-in 32-bit float HDR effects** across **21 categories** (295 visual HDR + 13 stereo audio DSP) plus **84 production animation presets** across 7 categories. See [`docs/EFFECTS.md`](docs/EFFECTS.md).
- **3D Engine & Ray-Traced Shadows:** One-node/two-node cameras, thin-lens iris bokeh Depth of Field (9 iris shapes), Parallel/Spot/Point/Ambient lights with Smooth & Inverse-Square falloff, Wavefront OBJ/MTL & STL mesh rasterization, per-pixel Z-buffered intersecting 3D layer cards, and multi-sample ray-traced soft penumbra shadows.
- **Pure-Rust Codecs — ZERO FFmpeg:** **17 output formats** encoded natively in safe Rust (`#![forbid(unsafe_code)]`): MP4 (H.264, HEVC, AV1), QuickTime MOV (ProRes 422 HQ / 4444, Uncompressed), WebM (VP9, AV1 + Opus), OpenEXR 2.0 multi-channel HDR (`f16`/`f32`/`u32`, `None`/`Rle`/`Zips`/`Zip`), PNG/JPEG/TIFF/TGA sequences, Animated GIF, WAV/AIFF audio, plus bidirectional Lottie JSON & dotLottie (`.lottie`) and clean-room `.aep`/`.aepx` project interchange.
- **Sandboxed Expressions & ExtendScript:** Pure-Rust JavaScript expression evaluator (`wiggle`, `noise`, `loopIn`/`loopOut`, `smooth`, `posterizeTime`, `sampleImage`, 2D/3D coordinate transforms) with strict step/recursion caps, plus an ExtendScript (`.jsx`) & ScriptUI runtime.
- **Full Desktop Studio (Rune):** **18 studio panels**, **16 interactive stage tools**, **15 modal dialogs**, **10 workspaces**, **4 WCAG-AA verified palettes** (Dark, Medium, Gray, Light), **16 After Effects label colors**, and **9 named headless UI scenes**.
- **Automation, CLI & MCP:** **647 registered undoable & query commands** across 30 menus, **14 CLI subcommands**, an HMAC-SHA256 authenticated loopback TCP control server, and a **12-tool / 4-resource MCP server** with strict `IoPolicy` filesystem confinement.

## Quick Start

Requires Rust (2024 edition; tested with Rust 1.97+).

### 1. Build the Engine & CLI

```bash
cargo build --release --manifest-path rust-engine/Cargo.toml
```

This produces `rust-engine/target/release/rattlefx-cli`.

### 2. CLI Examples

```bash
CLI=rust-engine/target/release/rattlefx-cli

# Create a new 1080p30 project
$CLI new project.ecproj --name "Lower Third" --width 1920 --height 1080 --fps 30 --duration 5

# Build any of the 4 flagship showcases (title | particles | 3d | lottie) and render a frame
$CLI showcase title --out title.ecproj --render title.png --time 1.25
$CLI showcase 3d --out scene3d.ecproj --render scene3d.exr --time 1.5

# Inspect project structure, list all 647 commands, or search all 308 effects
$CLI info title.ecproj
$CLI commands --menu Layer
$CLI effects --category "Color Correction"
$CLI --json effects --filter glow

# Execute any of the 647 engine commands or edit/keyframe properties directly
$CLI exec project.ecproj layer.newSolid --params '{"name":"Backdrop","color":"#101828"}'
$CLI set project.ecproj --layer Backdrop --prop Transform.Opacity --value 100 --time 0.5
$CLI get project.ecproj --layer Backdrop --prop Transform.Opacity --time 0.5

# Render stills (PNG/JPEG/EXR/TIFF/TGA/BMP/HDR) or pure-Rust video (MP4/MOV/WebM/GIF)
$CLI render title.ecproj --out frame.png --time 1.25
$CLI render title.ecproj --out movie.mp4 --format h264

# Export/import Lottie JSON or dotLottie (.lottie)
$CLI showcase lottie --out badge.ecproj
$CLI export-lottie badge.ecproj --out badge.lottie
$CLI import-lottie badge.lottie --out roundtrip.ecproj

# Run an ExtendScript (.jsx) script against a project
$CLI script project.ecproj --code 'app.project.activeItem.layers.addText("RattleFX");' --out project.ecproj
```

Run `$CLI --help` for full usage of all 14 subcommands and confinement flags (`--automation-read-root`, `--automation-write-root`, `--json`).

### 3. MCP Server Setup (AI Agents)

This repository includes [`.mcp.json`](.mcp.json) preconfigured for MCP clients (Claude Code, Cursor, Antigravity, etc.):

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

By default, `rattlefx-cli mcp` runs in **confined mode** via `IoPolicy`. Grant explicit filesystem roots when allowing disk reads/writes:

```bash
rust-engine/target/release/rattlefx-cli \
  --automation-read-root /path/to/assets \
  --automation-write-root /path/to/output \
  mcp
```

The MCP server implements JSON-RPC 2.0 (`protocolVersion: "2024-11-05"`) with **12 tools** (`command_list`, `command_run`, `command_batch`, `batch`, `list_commands`, `execute_command`, `doc_inspect`, `render_preview` including multi-time contact sheets, `render_frame`, `list_effects`, `agent_folders`, `run_script`) and **4 resources** (`rattlefx://document`, `rattlefx://commands`, `effectcraft://document`, `effectcraft://commands`).

### 4. Desktop Studio Window (Rune)

The desktop window (`rune-app/`) uses the [Rune](https://github.com/anomalyco/rune) GPU UI framework located at `../rune-upstream` relative to this repository:

```bash
git clone https://github.com/anomalyco/rune.git ../rune-upstream
cargo run --release --manifest-path rune-app/Cargo.toml
```

On Linux, install the Rune system headers first if needed:

```bash
sudo apt-get install -y libxcb1-dev libxkbcommon-dev libvulkan-dev libwayland-dev libdbus-1-dev
```

## Tests & Formal Verification

All verification, engine, and headless UI tests run without a GPU, display server, or external FFmpeg installation:

```bash
# 1. Verify the 11 pure-Rattle crate graph & 1:1 transpiled rt_core sync
python3 tools/check_crates.py
python3 tools/rattle_to_rust.py --check

# 2. Verify all 383 AnTT theorems, zero-hole audit, ~11.8M numerical samples & 56 engine symbol links
python3 tools/check_proofs.py --strict-engine

# 3. Run the Rust engine, compositor, 3D, codecs, expressions, ExtendScript, CLI & MCP test suite
cargo test --manifest-path rust-engine/Cargo.toml

# 4. Run the headless Rune desktop UI test suite (compiles unchanged rune-app/src/ against CPU doubles)
cargo test --workspace --manifest-path tools/ui-harness/Cargo.toml
```

To render all **9 named UI scenes** headlessly via `tools/ui-harness`:

```bash
cargo run --manifest-path tools/ui-harness/Cargo.toml -- render all --out docs/window --size 1440x900
```

## Documentation

| Document | Contents |
| --- | --- |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | Layered architecture, 11 Rattle crates -> `rt_core`, engine subsystems, security boundaries, Rune UI & harness |
| [`docs/EFFECTS.md`](docs/EFFECTS.md) | Complete reference of all **308 built-in 32-bit float HDR effects** (21 categories) and **84 animation presets** (7 categories) |
| [`docs/PARITY.md`](docs/PARITY.md) | Subsystem-by-subsystem parity matrix, verified source counts, and transparent limits |
| [`docs/UI_DESIGN.md`](docs/UI_DESIGN.md) | Design tokens, 4 WCAG-AA palettes, 16 AE label colors, typography, 18 panels, 16 tools, 15 dialogs, shortcuts & 9 scenes |
| [`verification/VERIFICATION.md`](verification/VERIFICATION.md) | Formal verification summary for all **383 AnTT theorems** across 9 domain suites + master aggregator |
| [`ATTRIBUTION.md`](ATTRIBUTION.md) | Public specifications, SIL OFL 1.1 fonts, icons, Rust crate dependencies, and related projects |

## License

Licensed under the **Apache License, Version 2.0** ([`LICENSE`](LICENSE)). See [`ATTRIBUTION.md`](ATTRIBUTION.md) for third-party font, icon, crate, and specification notices.
