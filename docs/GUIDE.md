# RattleFX User & Developer Guide

<p align="center">
  <img src="assets/banner.svg" alt="RattleFX Banner" width="100%" />
</p>

Welcome to **RattleFX** — an open-source motion graphics, 3D compositing, and visual effects studio built on a formally verified pure Anthropic Rattle core (`crates/*.rt`), 383 AnTT theorems (`verification/`), a `#![forbid(unsafe_code)]` 32-bit float HDR Rust engine (`rust-engine/`), and a Rune GPU studio UI (`rune-app/`).

---

## 1. Architecture Overview

<p align="center">
  <img src="assets/architecture.svg" alt="RattleFX Layered Architecture" width="100%" />
</p>

Every layer calls strictly downward:
1. **Pure Rattle Core (`crates/*.rt` -> `rust-engine/src/rt_core/`)**: 11 zero-libc, fixed-point deterministic crates (`os`, `time`, `geom`, `color`, `keyframe`, `surface`, `vector`, `compose`, `audio`, `project`, `cli`). `tools/rattle_to_rust.py` transpiles the 9 library crates 1:1 into `rust-engine/src/rt_core/`.
2. **Formal Proofs (`verification/src/*.antt`)**: 383 `pub` theorems across 10 suites proving time/drop-frame bijections, 38 blend-mode bounds, Bezier partition of unity, pixel buffer bounds, Porter-Duff alpha monotonicity, audio clamping, and render queue safety.
3. **Safe Rust Engine (`rust-engine/src/`)**: 308 32-bit float HDR effects, 84 animation presets, 2D/3D ray-traced shadow compositor, TrueType text animators, Puppet Pin mesh deformer, sandboxed JS expressions & ExtendScript, zero-FFmpeg codecs, Lottie/dotLottie, clean-room `.aep`/`.aepx`, and Render Queue with Source Protection.
4. **Frontends**: Rune GPU desktop/web studio (`rune-app/`), `rattlefx-cli`, stdio MCP server, and HMAC-SHA256 authenticated loopback TCP control channel.

---

## 2. Studio Workspace & Panels (`rune-app/`)

RattleFX ships **18 studio panels**, **16 interactive tools**, **15 dialogs**, **10 workspaces** (`Default`, `Standard`, `Animation`, `Effects`, `Essential Graphics`, `Text`, `Paint`, `3D`, `Render`, `Minimal`), **4 WCAG-AA verified palettes** (`Dark`, `Medium`, `Gray`, `Light`), and **16 After Effects label colors**.

### Core Panels
- **Project**: Hierarchical bin (Comps, Folders, Solids, Footage) with live preview thumbnail, metadata columns, search, and 8/16/32-bpc switcher.
- **Composition Viewer**: GPU-tiled live frame with zoom/fit/pan, resolution (`Full`/`Half`/`Third`/`Quarter`), channel isolation (`RGB`/`R`/`G`/`B`/`A`), EV exposure, safe margins, grid, rulers, snapshots, 10 camera views (`Active Camera`, `Front`, `Top`, `Left`, `Back`, `Right`, `Bottom`, `Custom 1–3`), wireframes, and interactive transform/mask/motion-path/puppet handles.
- **Timeline & Inline Graph Editor**: Layer switches (`Video`, `Audio`, `Solo`, `Lock`, `Shy`, `Collapse`, `Quality`, `FX`, `Frame Blend`, `Motion Blur`, `Adjustment`, `3D`), 38 Blend Modes, Track Mattes, Parent pick-whip, Work Area handles, Comp/Layer markers, keyframe diamonds/Easy Ease hourglasses/Hold squares/Roving circles, and an inline **Value / Speed Graph Editor** with Bezier tangent handles.
- **Effect Controls & Effects & Presets**: Live search across all **308 effects** (21 categories) and **84 animation presets**, GPU & 32-bpc badges, angle dials, color swatches, and inline Curves/Levels/Gradient editors.
- **Render Queue**: Queued compositions, Render Settings, Output Modules (all 17 formats), Render Source Protection, progress bar, and one-click Lottie export.
- **Supporting Panels**: Preview (transport & RAM cache), Audio (L/R dBFS VU meters), Info (8-bit + 32-bit HDR cursor readout), Character, Paragraph, Align, Flowchart (`Tab`), Layer Viewer, Footage Viewer, Expression & ExtendScript Console, and Progress.

### Essential Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `A`, `P`, `S`, `R`, `T` | Reveal Anchor Point, Position, Scale, Rotation, Opacity |
| `M`, `F`, `E`, `L`, `U` | Reveal Mask Path, Mask Feather, Effects, Audio Levels, Animated Props |
| `AA`, `PP`, `SS`, `RR`, `TT`, `MM`, `FF`, `EE`, `LL`, `UU` | Double-press reveals (Material, Expressions, Paint, Missing Effects, Waveform, Modified) |
| `Shift` + property key | Additive reveal |
| `Alt+Shift+A/P/S/R/T` | Insert keyframe at Current Time Indicator (CTI) |
| `F9` | Easy Ease selected keyframes (33.33% influence) |
| `Space` / `0` | Play/Pause / RAM Preview |
| `PageUp` / `PageDown` | Previous / Next frame |
| `J` / `K` | Previous / Next keyframe |
| `B` / `N` | Set Work Area Start / End |
| `Tab` | Toggle Composition Mini-Flowchart |
| `Ctrl+K` | Open Quick Apply / Command Palette (647 commands + 308 effects + 84 presets) |
| `Ctrl+N` / `Ctrl+Y` / `Ctrl+M` | New Composition / New Solid / Add to Render Queue |
| `V`, `H`, `Z`, `W`, `C`, `Y`, `Q`, `G`, `Ctrl+T`, `Ctrl+B`, `Ctrl+P` | Selection, Hand, Zoom, Rotate, Camera Orbit, Pan Behind, Shape, Pen, Type, Brush, Puppet Pin |

---

## 3. Built-in Flagship Showcases

Launch from the **Home Screen** or generate/render from the CLI:

```bash
CLI=rust-engine/target/release/rattlefx-cli

# 1. Animated Title (Kinetic Text Animator + Glow + Drop Shadow + Accent Rings)
$CLI showcase title --out title.ecproj --render title.png --time 1.25

# 2. 3D Particle Burst (Particle Emitter 3D + Radial Light Burst + HDR Glow)
$CLI showcase particles --out particles.ecproj --render particles.png --time 1.5

# 3. 3D Cards + Soft Ray-Traced Shadows (Intersecting 3D cards + Spot Light + Two-Node Camera)
$CLI showcase 3d --out scene3d.ecproj --render scene3d.png --time 1.0

# 4. Vector Lottie Badge (Trim Paths + Repeater + Polystar + Easy Ease + Lottie export)
$CLI showcase lottie --out badge.ecproj --render badge.png --time 1.0
$CLI export-lottie badge.ecproj --out badge.lottie
```

---

## 4. Expressions & ExtendScript (`.jsx`)

RattleFX includes a sandboxed pure-Rust JavaScript expression engine (100,000 step limit, 32-level recursion cap) with AE vector array math:

```javascript
// Smooth multi-octave camera shake
wiggle(2.5, 24, 3, 0.5)

// Loop keyframes seamlessly
loopOut("pingpong")

// Drive one layer from another with array math
thisComp.layer("Hero Title").transform.position + [0, Math.sin(time * 4) * 30]

// Value-mapped ease curve
ease(time, 0.5, 2.0, [0, 0], [100, 100])
```

Run ExtendScript `.jsx` files with `#include`, `$.evalFile`, `app.project`, and ScriptUI:

```bash
$CLI script project.ecproj --code '
  var comp = app.project.activeItem;
  var t = comp.layers.addText("Automated Title");
  t.property("Opacity").setValueAtTime(0, 0);
  t.property("Opacity").setValueAtTime(1, 100);
' --out project.ecproj
```

---

## 5. Pure-Rust Export, OpenEXR 2.0, Lottie & Render Source Protection

All **17 output formats** are encoded natively in Rust with **zero FFmpeg**:
- **Video**: `H.264 MP4`, `HEVC MP4`, `AV1 MP4`, `ProRes MOV` (422 HQ / 4444 with alpha), `Uncompressed MOV`, `WebM VP9 + Opus`, `WebM AV1 + Opus`
- **Image Sequences & Animation**: `OpenEXR 2.0` (16-bit half / 32-bit float HDR, `None`/`Rle`/`Zips`/`Zip`, multi-channel RGBA + `Z` depth + `CryptoObject` IDs + `N.X/Y/Z`), `PNG`, `JPEG`, `TIFF`, `TGA`, `Animated GIF`
- **Audio**: `WAV` (16-bit PCM / 32-bit float), `AIFF` (16-bit BE PCM)
- **Web Vector**: Bidirectional `Lottie JSON` (`.json`) & `dotLottie` (`.lottie`) with compatibility warnings report

**Render Source Protection** inspects every queued output module, sequence frame, and render log before writing a single byte and refuses any job that would overwrite project footage, an attached proxy, the open `.ecproj`, or collide with another queued output.

---

## 6. AI Agents: MCP Server & Authenticated TCP Control Channel

### Stdio MCP Server
Configure via [`.mcp.json`](../.mcp.json) or launch with explicit filesystem confinement:

```bash
rust-engine/target/release/rattlefx-cli \
  --automation-read-root /path/to/assets \
  --automation-write-root /path/to/exports \
  mcp
```

Tools exposed: `command_list`, `command_run`, `command_batch`, `batch` (atomic undo group + `$N` refs), `list_commands`, `execute_command`, `doc_inspect`, `render_preview` (single frame or multi-time contact sheet PNG), `render_frame`, `list_effects`, `agent_folders`, and `run_script` (disabled while confined).

### Authenticated TCP Control Channel
```bash
rust-engine/target/release/rattlefx-cli control --port 9877 project.ecproj
```
Binds strictly to `127.0.0.1`, generates a `0600` 256-bit hex launch token, supports HMAC-SHA256 `auth.challenge` / `auth` handshakes, enforces a 4 MiB line limit and 16-connection cap, and rejects HTTP cross-origin smuggling immediately.

---

## 7. Building, Testing & Headless UI Rendering

```bash
# Sync & formal verification gates
python3 tools/check_crates.py
python3 tools/rattle_to_rust.py --check
python3 tools/check_proofs.py --strict-engine

# Full Rust engine unit + E2E + 308-effect + MCP/control + AnTT formula tests (128 tests)
cargo test --manifest-path rust-engine/Cargo.toml

# Full Rune UI harness tests + WCAG AA contrast audit (58 tests)
cargo test --workspace --manifest-path tools/ui-harness/Cargo.toml

# Render all 9 named Rune UI scenes headlessly
cargo run --manifest-path tools/ui-harness/Cargo.toml -- render all --out docs/window --size 1440x900
```
