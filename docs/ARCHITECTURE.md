# RattleFX Architecture

This document describes the layered architecture of RattleFX, how the pure-Rattle core compiles and transpiles into Rust, how the engine subsystems compose, how the security boundaries work, and how the Rune desktop UI and headless harness connect to the engine.

## Layered Dependency Graph

Dependencies flow strictly downward. The Rune desktop studio, the `rattlefx-cli` binary, the loopback TCP control server, and the stdio MCP server all execute against the exact same `StudioSession` and `commands::dispatch` layer, guaranteeing identical results across interactive and automated workflows.

```text
+-----------------------------------------------------------------------------+
| rune-app/  (Desktop & Web GPU Studio via Rune; headless via ui-harness)     |
|   shell/ · panels/ (18) · tools/ (16) · dialogs/ (15) · widgets/ · ui/      |
+--------------------------------------+--------------------------------------+
                                       |
+--------------------------------------v--------------------------------------+
| Frontends & Automation (rust-engine/src/)                                   |
|   bin/rattlefx_cli.rs (14 subcommands)                                      |
|   mcp/mod.rs (JSON-RPC 2.0 stdio, 12 tools, 4 resources)                    |
|   control.rs (127.0.0.1 HMAC-SHA256 TCP JSON-lines, max 16 conns / 4 MiB)   |
+--------------------------------------+--------------------------------------+
                                       |
+--------------------------------------v--------------------------------------+
| StudioSession & Command Registry                                            |
|   session.rs (active Project, Undo/Redo history, IoPolicy, preview cache)   |
|   commands/ (647 registered commands across 6 modules & 30 menus)           |
|   showcase.rs (4 flagship procedural showcases: title/particles/3d/lottie)  |
+--------------------------------------+--------------------------------------+
                                       |
+--------------------------------------v--------------------------------------+
| Rendering, Scripting & Interchange Engine (rust-engine/src/)                |
|   compositor/  38 HDR blend modes, 7 mask modes, 5 track mattes, 9 styles   |
|   effects/     308 32-bit float HDR effects (21 cats) + 84 presets (7 cats) |
|   render3d/    1/2-node cameras, DoF bokeh, lights, OBJ/STL, soft shadows   |
|   text/        TrueType/OpenType (fontdue), Text Animators, sourceRect      |
|   puppet/      Auto-mesh, MLS deform (5 pin kinds), damped spring physics   |
|   expr/        Sandboxed JS expression evaluator (step & recursion caps)    |
|   script/      ExtendScript (.jsx) DOM, preprocessor & ScriptUI             |
|   export/      Pure-Rust MP4/MOV/WebM/EXR/PNG/JPEG/TIFF/TGA/GIF/WAV/AIFF    |
|   lottie/      Bidirectional Lottie JSON & dotLottie (.lottie ZIP)          |
|   aep/         Clean-room .aep (RIFX) & .aepx (XML) import/export           |
|   render_queue/ Source protection, conflict detection & batch runner        |
+--------------------------------------+--------------------------------------+
                                       |
+--------------------------------------v--------------------------------------+
| Data Model & Security Policy                                                |
|   model/       Project, Comp, Layer (10 kinds), Property, Keyframe, ImageF32|
|   io_policy.rs Confined read/write roots, symlink & traversal defense       |
+--------------------------------------+--------------------------------------+
                                       |
+--------------------------------------v--------------------------------------+
| rt_core/  (1:1 Transpiled from Pure Rattle Crates in crates/*.rt)           |
|   time · geom · color · keyframe · surface · vector · compose · audio ·     |
|   project  (backed by 383 formal AnTT theorems in verification/src/*.antt)  |
+-----------------------------------------------------------------------------+
```

## 1. Pure-Rattle Core (`crates/` -> `rust-engine/src/rt_core/`)

The mathematical and deterministic core of RattleFX is authored in **11 pure Rattle `.rt` crates** totaling **4,413 lines** with zero libc or standard-library dependencies:

| Crate | Source | Lines | Transpiled to `rt_core` | Responsibility |
| --- | --- | ---: | :---: | --- |
| `os` | `crates/os/src/lib.rt` | 246 | No (Linux syscalls) | Bare Linux syscall wrappers for standalone Stage-0 binary |
| `time` | `crates/time/src/lib.rt` | 405 | Yes | Rational ticks, standard & NTSC frame rates, 29.97/59.94 drop-frame timecode, work area & shutter math |
| `geom` | `crates/geom/src/lib.rt` | 534 | Yes | Fixed-point clamping, rectangles, 256 px tile grids, bilinear weights, 3D frustum/NDC & matrices |
| `color` | `crates/color/src/lib.rt` | 800 | Yes | 8/16-bit conversions, luma, premultiplication, opacity lerp, integer reference formulas for all 38 blend modes |
| `keyframe` | `crates/keyframe/src/lib.rt` | 345 | Yes | Linear, Hold, cubic Bezier Bernstein evaluation, roving keyframes, Easy Ease influence curves |
| `surface` | `crates/surface/src/lib.rt` | 365 | Yes | Pixel buffer indexing & bounds, 16K overflow safety, track mattes, 7 mask modes, 1D/2D box blur kernels |
| `vector` | `crates/vector/src/lib.rt` | 743 | Yes | Trim Paths, polygon winding, bounding box union, repeaters, stroke width & round corners |
| `compose` | `crates/compose/src/lib.rt` | 309 | Yes | Porter-Duff `over` compositing, effective opacity, 9 layer style geometry bounds, shutter accumulation |
| `audio` | `crates/audio/src/lib.rt` | 287 | Yes | Stereo mixing, pan gain conservation, dBFS attenuation, peak metering, ring-buffer delay wrapping |
| `project` | `crates/project/src/lib.rt` | 103 | Yes | Project/composition descriptors, frame range counting, render safety & history stack bounds |
| `cli` | `crates/cli/src/main.rt` | 276 | No (standalone entry) | Standalone Linux x86-64 CLI driver built via `tools/rattle-stage0-build.sh` |
| **Total** | **11 crates** | **4,413** | **9 library crates (10 files in `rt_core/`)** | |

### Transpilation & Consistency Checks

- `crates.txt`, `BUILD.bazel`, and `tools/rattle_to_rust.py` define the exact crate dependency graph. `python3 tools/check_crates.py` verifies all three agree on all 11 crates.
- `python3 tools/rattle_to_rust.py` transpiles the 9 library crates (`time`, `geom`, `color`, `keyframe`, `surface`, `vector`, `compose`, `audio`, `project`) 1:1 into `rust-engine/src/rt_core/` (10 Rust files including `mod.rs`). Never hand-edit `rt_core/`; edit `crates/<name>/src/lib.rt` and re-run the transpiler. CI enforces `python3 tools/rattle_to_rust.py --check`.

## 2. Rust Engine (`rust-engine/`)

The entire `rattlefx-engine` crate and `rattlefx-cli` binary enforce `#![forbid(unsafe_code)]` at the crate root.

### Data Model (`src/model/`)

- `project.rs`: `Project`, `Comp`, `FootageItem` (6 `FootageKind` variants: Still, Video, Audio, Vector, Data, Model3D), `ColorSpace` (sRGB, Linear, ACEScg, Rec.709), `OutputFormat` (17 formats), `RenderQueueItem`, `RenderQuality`, `RenderResolution`, `TimeSpan`, `PostRenderAction`, `OutputChannels`, `RenderStatus`. Native `.ecproj` JSON serialization with round-trip fidelity.
- `layer.rs`: `Layer` supporting all **10 `LayerKind` variants** (`Solid`, `Shape`, `Text`, `Footage`, `Precomp`, `Null`, `Adjustment`, `Camera`, `Light`, `Guide`), **38 `BlendMode` variants**, **5 `TrackMatteType` variants**, **7 `MaskMode` variants**, **9 `LayerStyle` variants + Global Light**, 19 vector `ShapeItem` primitives/modifiers, `TextDocument` + `TextAnimator` + range selectors, `CameraOptions` (OneNode/TwoNode, 9 `IrisShape` bokeh apertures), `LightOptions` (Parallel/Spot/Point/Ambient, 3 falloff modes), and `PuppetMesh` (5 `PuppetPinKind` variants).
- `property.rs`: Typed animatable `Property` with 10 `PropValue` variants (`Scalar`, `Vec2`, `Vec3`, `Color`, `Bool`, `Enum`, `Text`, `Path`, `LayerRef`, `Custom`), 5 `KeyInterp` modes (`Linear`, `Bezier`, `Hold`, `AutoBezier`, `ContinuousBezier`), spatial/temporal tangents, roving keyframes, and optional JS expression code.
- `image.rs`: `ImageF32` (32-bit float RGBA HDR framebuffer supporting unclamped values `< 0.0` and `> 1.0`), `RenderFrame` (color + optional `Z` depth, `CryptoObject` IDs, `N.X`/`N.Y`/`N.Z` normals, arbitrary AOV channels), and `AudioClip` (stereo 32-bit float PCM).
- `time.rs`: `FrameRate`, `Timecode` (NDF and 29.97/59.94 DF), frame/second conversions backed by `rt_core::time`.

### Rendering & Compositing

- **`compositor/`**: Full 2D/3D composition pipeline (`pipeline.rs`), all **38 HDR float blend modes** (`blend38.rs`), supersampled Bezier mask rasterization & track mattes (`masks.rs`), 19 vector shape items with Trim Paths / Repeater / Wiggle / ZigZag / Merge Paths / Offset Paths / Pucker & Bloat / Twist (`shapes.rs`), and all **9 layer styles + Global Light** (`styles.rs`).
- **`effects/`**: Registry (`mod.rs`), parameter specs (`types.rs`), **21 category modules (`cat_*.rs`)** implementing all **308 32-bit float HDR effects** (295 visual + 13 stereo audio DSP), and **84 built-in animation presets** (`presets.rs`). Legacy parameter aliases are automatically resolved at dispatch time.
- **`render3d/`**: 3D camera projection & thin-lens iris bokeh Depth of Field (`camera.rs`), Blinn-Phong + metallic surface lighting & falloff (`lights.rs`), Wavefront `.obj`/`.mtl` & Binary/ASCII `.stl` loader and rasterizer (`mesh.rs`), and per-pixel Z-buffered intersecting 3D layer cards with multi-sample ray-traced soft penumbra shadows (`shadows.rs`).
- **`text/`**: TrueType/OpenType font loading via `fontdue` and `ttf-parser` with embedded Inter / JetBrains Mono + procedural fallback (`font.rs`), Point & Paragraph typography layout, per-character/word/line Text Animators, and `sourceRectAtTime` (`animator.rs`).
- **`puppet/`**: Silhouette-aware triangulated mesh generation, Moving Least Squares (MLS) deformation across all 5 pin kinds (`Position`, `Advanced`, `Bend`, `Starch`, `Overlap`), optional damped harmonic spring follow-through physics, and painter-sorted affine textured triangle rasterization.

### Expressions & Scripting

- **`expr/`**: Hand-written lexer, parser, AST evaluator, and host bridge in pure safe Rust. Supports standard JS syntax, Legacy AE vector arithmetic, deterministic Perlin `wiggle`/`noise`/PRNG, `loopIn`/`loopOut`, `posterizeTime`, `smooth`, `linear`/`ease`/`easeIn`/`easeOut`, `toComp`/`fromComp`/`toWorld`/`fromWorld`, `sampleImage`, `footage().sourceData`, and strict instruction-step & recursion-depth sandboxing so expressions can never hang the host.
- **`script/`**: ExtendScript (`.jsx`) preprocessor (`#include`, `//@include`, `#includepath`, `#target`, `#targetengine`, `#strict`), ExtendScript Object Model (`app.project`, `comp.layers`, callable property groups, `beginUndoGroup`/`endUndoGroup`, `$.evalFile`, `BridgeTalk`, `app.scheduleTask`/`cancelTask`), `IoPolicy`-gated `File`/`Folder` APIs, and serializable `ScriptUI` window/control trees.

### Pure-Rust Export, Interchange & Render Queue

- **`export/`** (Zero FFmpeg, zero C/C++ codec FFI):
  - `video.rs`: Pure-Rust ISO BMFF (`MP4`) writers for H.264 (`avc1`/`avcC` Baseline `I_PCM` intra-frame NAL bitstream), HEVC (`hvc1`/`hvcC`), and AV1 (`av01`/`av1C`); QuickTime (`MOV`) writers for Apple ProRes 422 HQ (`apch`) / 4444 (`ap4h`) and Uncompressed RGB/RGBA (`raw ` + `sowt` PCM); WebM / Matroska EBML writers for VP9 (`V_VP9`) and AV1 (`V_AV1`) + Opus (`A_OPUS`).
  - `exr.rs`: Pure-Rust OpenEXR 2.0 scanline reader/writer (`f16`, `f32`, `u32`; `None`, `Rle`, `Zips`, `Zip`; multi-channel AOVs preserving unclamped HDR).
  - `image_io.rs`, `gif.rs`, `audio_io.rs`, `lut.rs`: PNG, JPEG, TIFF, TGA, BMP, WebP, Radiance HDR, Animated GIF, DPX/Cineon log-to-linear, SVG path import, PSD layer-to-comp import, WAV/AIFF audio I/O, and `.cube` 1D/3D LUTs.
- **`lottie/`**: Bidirectional Lottie JSON (`.json`) and dotLottie (`.lottie` deflated ZIP archive) importer and exporter with Bodymovin blend-mode/mask/matte mapping and conversion warning reports.
- **`aep/`**: Clean-room RIFX binary (`.aep`) and XML (`.aepx`) container reader/writer with a bidirectional AE match-name <-> RattleFX effect mapping table and conversion reporting.
- **`render_queue/`**: Render Source Protection (prevents overwriting source footage or project files), duplicate destination conflict detection, automatic output file numbering, and multi-item queue execution across all 17 output formats.

### Session & 647-Command Architecture

`StudioSession` (`src/session.rs`) owns the active `Project`, labeled undo/redo snapshot stack, active selection, CTI time, preview scale, `IoPolicy`, and ScriptUI windows.

All **647 registered commands** are organized across 6 modules in `src/commands/`:

| Module | File | Domain |
| --- | --- | --- |
| Project & File | `commands/project_cmds.rs` | Project I/O, import/export, footage, folders, undo/redo, preferences, app/window/shortcuts/jobs |
| Composition & View | `commands/comp_cmds.rs` | Comp CRUD, timeline navigation, work area, playback, markers, viewer/grid/guides, flowchart |
| Layers, 3D & Vector | `commands/layer_cmds.rs` | All 10 layer kinds, blend modes, masks, track mattes, layer styles, shapes, text, camera, light, puppet, align |
| Keyframes & Expressions | `commands/key_cmds.rs` | Property get/set, keyframe CRUD, interpolation, Easy Ease, velocity, roving, graph sampling, JS expressions |
| Effects & Presets | `commands/fx_cmds.rs` | Effect add/remove/reorder/copy/param set, catalog introspection, 84 animation presets, ExtendScript execution |
| Render & Queue | `commands/render_cmds.rs` | Frame & contact-sheet rendering, render queue items/conflicts/execution, Lottie/AEP/still export |

Command guarantees (enforced in `commands/mod.rs`):
1. Every mutating command snapshots `session.project` before execution and pushes one labeled undo entry on success.
2. Any failed command rolls `session.project` back completely and leaves undo history and `dirty` untouched.
3. Read-only, inspection, playback, view, and history commands never pollute the undo stack.

## 3. Security Boundaries (`io_policy.rs`, `control.rs`, `mcp/mod.rs`)

- **`IoPolicy` (`src/io_policy.rs`):** Controls every file read and write in the engine, CLI, ExtendScript runtime, and MCP server.
  - Desktop app and default CLI run unrestricted.
  - MCP server (`rattlefx-cli mcp`) and CLI with `--automation-read-root` / `--automation-write-root` run in **confined mode**: reads/writes are canonicalized and checked against explicit root directories, blocking `..` traversal, prefix collisions, symlink escapes, and dangling symlinks.
  - All writes are atomic (unique temp file in target directory, `sync_all`, rename) so partial files are never left behind and target symlinks are replaced rather than followed.
  - Confined sessions refuse `file.runScript` / `file.runScriptFile` / `script.run` / `script.runFile` and `run_script` MCP calls, and disable external process spawning (`allows_external_process() == false`).
- **Loopback TCP Control Channel (`src/control.rs`):**
  - Binds strictly to `127.0.0.1:<port>` (never `0.0.0.0`).
  - Generates a 256-bit cryptographically seeded hex token stored in a `0700` directory / `0600` file.
  - Authenticates every connection via pure-Rust SHA-256 / HMAC-SHA256 challenge-response (`auth.challenge` -> `auth`) using constant-time MAC comparison.
  - Enforces hard caps of `MAX_CONNECTIONS = 16` concurrent TCP clients and `MAX_LINE_BYTES = 4 MiB`, and immediately closes connections sending non-JSON / HTTP smuggling prefixes (`GET `, `POST `, etc.).
- **MCP Server (`src/mcp/mod.rs`):**
  - Strictly rejects unknown parameter/argument keys with JSON-RPC `-32602` (`Invalid params`).
  - Recovers cleanly from malformed JSON lines with `-32700` (`Parse error`) without terminating the server loop.

## 4. Desktop UI (`rune-app/`) & Headless Harness (`tools/ui-harness/`)

- **`rune-app/src/`** implements the complete studio interface using the Rune GPU UI framework: `app.rs` (controller & playback clock), `state.rs` (UI state, 10 workspaces, 18 panels, 16 tools, 15 dialogs), `keymap.rs` (AE shortcut map), `render.rs` (HDR-to-sRGB stage blit & histogram), `scenes.rs` (9 named verification scenes), `shell/` (window regions, docks, tabs, menus, home screen), `panels/` (18 panels), `tools/` (16 interactive stage tools), `dialogs/` (15 dialogs), `widgets/` (Graph Editor, Curves, Levels, Histogram, Gradient, Params), and `ui/` (WCAG-AA design tokens, icons, reusable `Ui` kit, motion curves).
- **`tools/ui-harness/`** is a Cargo workspace (`rune`, `rune-kit`, `app`) providing CPU test doubles matching the Rune API used by `rune-app/src`. It compiles the **exact unchanged files** of `rune-app/src/`, executes unit/integration/contrast tests, and renders all 9 named scenes to PNG files headlessly with zero GPU or display dependency.

## 5. Formal Verification (`verification/`)

`verification/src/` contains **383 formal AnTT theorems** (168 definitions, 465 `omega`, 267 `lemma`, 80 `path`, 0 `grind`, 0 holes, 0 axioms) across 9 domain suites (`Time`, `Geom3D`, `Color38`, `Keyframe`, `Surface`, `Vector`, `Compose`, `Audio`, `RenderSafety`) aggregated in `All.antt` / `Lib.antt`.

- `tools/check_proofs.py --strict-engine` validates syntax, scoping, proof steps, zero-hole compliance, deterministic FNV-1a vectors (`verification/vectors.tsv`), ~11.8M numerical property samples, and confirms all 56 mapped `rt_core::*` functions exist in `rust-engine/src/rt_core/`.
- Note: `tools/check_proofs.py` performs syntactic/audit/numerical verification; full dependent-type kernel checking runs via `tools/verify-antt.sh` when upstream `antt` / `antt-core` is present. See [`verification/VERIFICATION.md`](../verification/VERIFICATION.md).
