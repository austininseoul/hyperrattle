# RattleFX Feature & Parity Matrix

This document inventories every subsystem in RattleFX against professional motion-graphics / compositing workflows (After Effects / EffectCraft parity targets). Every count and status entry below is verified directly against the RattleFX source tree.

- **Complete:** Implemented end-to-end in `rattlefx-engine` / `rattlefx-app` with no known functional gap relative to the stated scope.
- **Partial:** Implemented and working, with the exact current limitation explicitly documented.

## Verified Codebase Metrics

| Metric | Verified Count | Source Location |
| --- | ---: | --- |
| Pure Rattle `.rt` crates | **11** (4,413 lines) | `crates/` (`crates.txt`, `BUILD.bazel`) |
| Transpiled `rt_core` library crates | **9** (10 Rust files) | `rust-engine/src/rt_core/` |
| Formal AnTT theorems | **383** (0 holes, 0 axioms) | `verification/src/*.antt` (`tools/check_proofs.py`) |
| Built-in 32-bit float HDR effects | **308** across **21 categories** | `rust-engine/src/effects/cat_*.rs` |
| Built-in animation presets | **84** across **7 categories** | `rust-engine/src/effects/presets.rs` |
| HDR float blend modes | **38** | `rust-engine/src/model/layer.rs`, `compositor/blend38.rs` |
| Layer kinds | **10** | `rust-engine/src/model/layer.rs` (`LayerKind`) |
| Layer styles | **9** + Global Light | `rust-engine/src/model/layer.rs`, `compositor/styles.rs` |
| Mask modes & Track matte modes | **7** mask / **5** track matte | `rust-engine/src/compositor/masks.rs` |
| Output formats (Zero FFmpeg) | **17** | `rust-engine/src/model/project.rs` (`OutputFormat`) |
| Registered engine commands | **647** across **30 menus** | `rust-engine/src/commands/` |
| CLI subcommands | **14** | `rust-engine/src/bin/rattlefx_cli.rs` |
| MCP tools & resources | **12** tools / **4** resources | `rust-engine/src/mcp/mod.rs` |
| Rune desktop studio panels | **18** | `rune-app/src/panels/mod.rs` |
| Interactive stage tools | **16** | `rune-app/src/tools/catalog.rs` |
| Modal & utility dialogs | **15** | `rune-app/src/dialogs/mod.rs` |
| Studio workspaces | **10** | `rune-app/src/state.rs` (`WorkspaceKind`) |
| WCAG-AA verified UI palettes | **4** (Dark, Medium, Gray, Light) | `rune-app/src/ui/tokens.rs` |
| After Effects label colors | **16** | `rune-app/src/ui/tokens.rs` (`LABEL_COLORS`) |
| Named headless UI scenes | **9** | `rune-app/src/scenes.rs` |
| Flagship procedural showcases | **4** (`title`, `particles`, `3d`, `lottie`) | `rust-engine/src/showcase.rs` |

---

## Subsystem Parity Matrix

### 1. Core Architecture, Memory Safety & Formal Verification

| Capability | RattleFX Implementation | Status |
| --- | --- | --- |
| Safe Rust engine (`#![forbid(unsafe_code)]`) | Enforced on `rattlefx-engine` and `rattlefx-cli` | Complete |
| Deterministic Rattle core (`crates/*.rt`) | 11 pure-Rattle crates (4,413 lines); 9 library crates 1:1 transpiled into `rt_core/` | Complete |
| Formal verification suite | 383 AnTT theorems across 9 suites + `All`/`Lib` (0 holes, 0 axioms, 0 open `grind`), ~11.8M numerical samples, 56 verified `rt_core` symbol links | Partial: `tools/check_proofs.py` verifies syntax, zero holes, vectors, and samples; full dependent-type kernel verification requires upstream `antt` via `tools/verify-antt.sh`. Theorems cover core integer/fixed-point formulas rather than the entire Rust codebase. |
| Atomic undo/redo & command rollback | Every mutating command pushes one labeled undo snapshot; failed commands roll back `project` and leave history untouched | Complete |

### 2. Layers, Compositing & Color Pipeline

| Capability | RattleFX Implementation | Status |
| --- | --- | --- |
| 32-bit float HDR compositing | Unclamped `ImageF32` RGBA framebuffer; 8/16/32 bpc project depth; sRGB, Linear, ACEScg, Rec.709 color spaces | Complete |
| Layer kinds (10) | `Solid`, `Shape`, `Text`, `Footage`, `Precomp`, `Null`, `Adjustment`, `Camera`, `Light`, `Guide` | Complete |
| Blend modes (38) | Normal, Dissolve, Dancing Dissolve, Darken/Multiply/Color Burn/Classic Color Burn/Linear Burn/Darker Color, Add/Lighten/Screen/Color Dodge/Classic Color Dodge/Linear Dodge/Lighter Color, Overlay/Soft Light/Hard Light/Linear Light/Vivid Light/Pin Light/Hard Mix, Difference/Classic Difference/Exclusion/Subtract/Divide, Hue/Saturation/Color/Luminosity, Stencil Alpha/Luma, Silhouette Alpha/Luma, Alpha Add, Luminescent Premul | Complete |
| Layer styles (9 + Global Light) | Drop Shadow, Inner Shadow, Outer Glow, Inner Glow, Bevel & Emboss (5 styles, 3 techniques), Satin, Color Overlay, Gradient Overlay, Stroke (Outside/Inside/Center) | Complete |
| Bezier masks & track mattes | 7 mask modes (`None`, `Add`, `Subtract`, `Intersect`, `Lighten`, `Darken`, `Difference`) with feather/expansion/opacity/inverted; 5 track mattes (`None`, `Alpha`, `AlphaInverted`, `Luma`, `LumaInverted`) | Complete |
| Parenting, precomps & time remapping | Layer parenting chains, nested precompositions, collapse transformations, time stretch/reverse, motion blur shutter sampling | Complete |
| Color LUTs (`.cube`) | 1D & 3D `.cube` LUT parsing, trilinear interpolation, and `ec.utility.applylut` | Complete |

### 3. Effects & Animation Presets

| Capability | RattleFX Implementation | Status |
| --- | --- | --- |
| Built-in visual & audio effects | **308 effects across 21 categories** (295 visual 32-bit float HDR + 13 stereo audio DSP); legacy parameter name aliasing | Complete (see [`docs/EFFECTS.md`](EFFECTS.md)) |
| Animation presets (`.ecpreset`) | **84 built-in presets** across 7 categories (Text Animators, Transitions, Backgrounds, Behaviors, Color Looks, Particle Bursts, Image Utilities) | Complete |
| GPU execution of effects | 280 of 308 effects carry `supports_gpu: true` metadata for GPU backend dispatch | Partial: Current engine executes all 308 effects on CPU in 32-bit float with Rayon parallelism rather than GPU compute shaders. |

### 4. Keyframes, Graph Editor & Expressions

| Capability | RattleFX Implementation | Status |
| --- | --- | --- |
| Keyframe interpolation | Linear, Bezier (cubic speed/influence handles), Hold, Auto Bezier, Continuous Bezier, Roving keyframes, Easy Ease / Easy Ease In / Easy Ease Out (`F9`) | Complete |
| Graph Editor (Value & Speed) | Inline Graph Editor widget (`widgets/graph_editor.rs`) with multi-axis X/Y/Z curves, Bezier handle rendering, and value/speed mode switching | Complete |
| Sandboxed JS expression engine | Pure-Rust lexer/parser/evaluator (`src/expr/`): JS syntax, AE vector array arithmetic, Perlin `wiggle`/`noise`/PRNG, `loopIn`/`loopOut`, `smooth`, `posterizeTime`, `linear`/`ease`, 2D/3D coordinate transforms, `sampleImage`, `footage().sourceData`, step & recursion limits | Complete |
| ExtendScript (`.jsx`) & ScriptUI | Preprocessor (`#include`, `#includepath`, `#target`, `#targetengine`, `#strict`), ExtendScript DOM, undo groups, `$.evalFile`, `BridgeTalk`, scheduled tasks, `IoPolicy`-gated `File`/`Folder`, serializable ScriptUI descriptors | Partial: Implements core AE/ExtendScript DOM and ScriptUI model in pure Rust; host OS native ExtendScript plugins (`.aex` / CEP panels) are not supported. |

### 5. Vector Shapes, Typography & Puppet Deformation

| Capability | RattleFX Implementation | Status |
| --- | --- | --- |
| Vector shape layers (19 items) | Groups, Rectangle, Ellipse, Polystar (Star/Polygon), Bezier Path, Fill, Stroke (dashes, caps, joins), Gradient Fill/Stroke, Merge Paths (5 modes), Offset Paths, Pucker & Bloat, Repeater, Round Corners, Trim Paths (Simultaneously/Individually), Twist, Wiggle Paths, Wiggle Transform, Zig Zag | Complete |
| Typography & Text Animators | TrueType/OpenType rasterization (`fontdue` / `ttf-parser`) + procedural fallback, Point & Paragraph layout (7 alignments), per-character/word/line Text Animators with 6 range selector shapes & 6 modes, stroke/fill, `sourceRectAtTime` | Partial: Complex script shaping (Arabic/Indic/vertical CJK layout) is not yet implemented. |
| Puppet mesh deformation | Auto-triangulated silhouette mesh, Moving Least Squares deformation across all 5 pin kinds (`Position`, `Advanced`, `Bend`, `Starch`, `Overlap`), optional damped harmonic spring follow-through physics | Complete |

### 6. 3D Engine & Ray-Traced Soft Shadows

| Capability | RattleFX Implementation | Status |
| --- | --- | --- |
| 3D Cameras & Depth of Field | One-Node and Two-Node cameras, orbit/pan/dolly controls, thin-lens circle-of-confusion DoF bokeh with 9 iris aperture shapes, Active/Front/Left/Top/Back/Right/Bottom/Custom views | Complete |
| 3D Lights & Materials | Parallel, Spot, Point, and Ambient lights; None/Smooth/Inverse-Square-Clamped falloff; Blinn-Phong + metallic specular shading, ambient/diffuse/specular/shininess/metal material options | Complete |
| Intersecting 3D layer cards & shadows | Per-pixel Z-buffered intersecting 3D layer cards with multi-sample ray-traced soft penumbra shadows (`render3d/shadows.rs`) | Complete |
| 3D Mesh import | Wavefront `.obj`/`.mtl` and Binary/ASCII `.stl` mesh loading and software rasterization (`render3d/mesh.rs`) | Partial: glTF/GLB, FBX, and USD skeletal animations are not yet implemented. |

### 7. Pure-Rust Codecs, Project Interchange & Render Queue

| Capability | RattleFX Implementation | Status |
| --- | --- | --- |
| Pure-Rust video export (Zero FFmpeg) | MP4 (H.264 `avc1`, HEVC `hvc1`, AV1 `av01`), QuickTime MOV (ProRes 422 HQ `apch` / 4444 `ap4h`, Uncompressed RGB/RGBA + PCM), WebM (VP9 / AV1 + Opus) | Partial: Video encoders write valid intra-frame bitstreams/containers in pure Rust without inter-frame motion estimation (larger file sizes than x264/x265/SVT-AV1). Video decoding of arbitrary external compressed MP4/MOV streams is limited compared to FFmpeg. |
| OpenEXR 2.0 multi-channel HDR | Pure-Rust scanline reader & writer (`f16`, `f32`, `u32`; `None`, `Rle`, `Zips`, `Zip`; `R`/`G`/`B`/`A`/`Z`/`CryptoObject`/`N.X`/`N.Y`/`N.Z`/custom AOVs) | Complete |
| Still images, sequences & audio | PNG, JPEG, TIFF, TGA, BMP, WebP, Radiance HDR, Animated GIF, DPX/Cineon log-to-linear, SVG paths, PSD layer-to-comp import, WAV (16/24/32f) & AIFF | Complete |
| Lottie & dotLottie | Bidirectional Lottie JSON (`.json`) and dotLottie (`.lottie` ZIP) import/export with warning diagnostics | Complete |
| `.aep` / `.aepx` project interchange | Clean-room RIFX binary (`.aep`) and XML (`.aepx`) import/export with built-in AE match-name effect mapping table and conversion reports | Partial: Maps core project structure, comps, layers, transforms, keyframes, and the built-in `BUILTIN_AEP_EFFECTS` table; unmapped third-party AE effects are preserved in conversion warnings. |
| Render Queue & Source Protection | Multi-item queue, Render Source Protection (prevents clobbering source footage/projects), duplicate destination checks, automatic output numbering | Complete |

### 8. Desktop Studio UI, CLI & Agent Automation

| Capability | RattleFX Implementation | Status |
| --- | --- | --- |
| Rune GPU desktop studio (`rune-app/`) | 18 panels, 16 stage tools, 15 modal dialogs, 10 workspaces, 4 WCAG-AA verified palettes, 16 AE label colors, AE keyboard shortcuts (`keymap.rs`), 9 named verification scenes | Partial: Tested headlessly via `tools/ui-harness` (CPU test doubles); live GPU display execution requires an adjacent `../rune-upstream` checkout. |
| CLI (`rattlefx-cli`) | 14 subcommands (`new`, `showcase`, `info`, `commands`, `effects`, `set`, `get`, `exec`, `render`, `export-lottie`, `import-lottie`, `script`, `control`, `mcp`) with `--json` and confinement flags | Complete |
| Loopback TCP control server | `127.0.0.1` only, 256-bit token file (`0700`/`0600`), HMAC-SHA256 challenge-response, 16-connection / 4 MiB line caps, HTTP smuggling rejection | Complete |
| MCP stdio server | JSON-RPC 2.0 (`2024-11-05`), 12 tools (including single-frame & contact-sheet `render_preview`), 4 resources, strict `-32602` key validation, `-32700` parse recovery, `IoPolicy` confinement | Complete |
