# RattleFX Render Performance

RattleFX renders in 32-bit float HDR across three acceleration layers:

1. **Exact CPU engine** — ROI-aware, 4-tap unrolled, rayon-parallel separable convolution; L1-cached 16×16 tile-culled Light Burst; hoisted plane-culled 3D soft shadows; zero-allocation identity warps; transparent-span skipping in all 38 blend modes; and an AE-style viewer RAM cache.
2. **Real `wgpu` GPU compute backend (`rust-engine/src/gpu/`)** — 8 WGSL compute shaders (separable convolution H/V, fused 6-pass single-submit Glow, CC Light Burst / Light Rays, Gradient Ramp, all 38 blend modes, 2D affine warp) with a reusable GPU buffer pool and automatic hardware-GPU dispatch (`RenderBackend::Auto | Gpu | Cpu`, `RATTLEFX_BACKEND`, `--backend`).
3. **Native reduced-resolution preview (`0.5×`, `0.25×`) + opt-in `Draft` quality mode** — evaluates Solids, Shapes, Text, Footage, Precomps, Masks, Layer Styles, and all 308 Effects directly at preview resolution (automatically scaling pixel-unit parameters from the effect registry) rather than rendering 1080p and downsampling at the end.

## TL;DR

Warm frame times on a 4-vCPU cloud VM (no hardware GPU; `RenderBackend::Auto` runs on CPU):

| Showcase | Original (`07fb4ad`) | Full Exact (1080p) | Full Draft (1080p) | Half Preview (0.5×) | Quarter Preview (0.25×) | Quarter + Draft |
|---|---:|---:|---:|---:|---:|---:|
| Animated Title (Glow ×3, Drop Shadow, Text Animator) | 4,353 ms | ~450–530 ms (~9×) | **380 ms** (11×) | **99 ms** (10 fps) | **35 ms** (29 fps) | **32 ms (31 fps)** |
| 3D Particle Burst (Particle World + Light Burst + Glow ×2) | 7,539 ms | ~1,230–1,310 ms (~6×) | **584 ms** (13×) | **202 ms** (5 fps) | **58 ms** (17 fps) | **39 ms (26 fps)** |
| 3D Intersecting Cards + ray-traced soft shadows | 519 ms | **369 ms** (1.4×) | **310 ms** (1.7×) | **76 ms** (13 fps) | **19 ms** (53 fps) | **15 ms (68 fps)** |
| Lottie Badge (1080×1080 vector shapes) | 168 ms | **119 ms** (1.4×) | **113 ms** (1.5×) | **29 ms** (35 fps) | **8.8 ms** (114 fps) | **9.2 ms (109 fps)** |
| Viewer revisit of a cached frame (RAM cache hit) | full render | **9.6 ms** | — | — | — | — |

Measured with `cargo run --release --example render_bench -- all 5` (fat-LTO release builds on a quiet 4-vCPU VM).

**Full Exact output is bit-identical.** Every showcase render at `scale=1.0, quality=full` was
pixel-diffed against the pre-optimisation baseline: **0 differing pixels, max channel delta 0**.
The convolution kernel has a unit test proving exact bit-identity against the naive reference loops.

## Architecture

### 1. `wgpu` GPU Compute Backend (`rust-engine/src/gpu/`)

Compiled under the default-enabled `gpu` Cargo feature (`--no-default-features` builds pure CPU with zero `wgpu` dependency). Preserves `#![forbid(unsafe_code)]` across the entire crate.

| WGSL Compute Shader | Stages Accelerated | Notes |
|---|---|---|
| `CONVOLVE_H_WGSL` + `CONVOLVE_V_WGSL` | All 9 blur / glow / feather call sites | ROI-bounded `[x0..x1, y0..y1)`, 1-channel & 4-channel, Clamp & Zero edges |
| `GLOW_BRIGHT_WGSL` + `GLOW_COMPOSITE_WGSL` | `ec.stylize.glow` | **Fused 6-dispatch single-submit pipeline**: 1 upload → bright-pass → H1/V1 → H2/V2 → HDR composite → 1 readback |
| `LIGHT_BURST_WGSL` | `ec.generate.cclightburst`, `cclightrays` | All radial bilinear taps + alpha-bounds skip on GPU |
| `GRADIENT_RAMP_WGSL` | `ec.generate.gradientramp` | Linear & radial ramp + exact hash scatter + blend with original |
| `BLEND38_WGSL` | All 38 compositor blend modes | Full straight-alpha HDR parity with `blend38.rs` |
| `WARP_2D_WGSL` | 2D affine layer transforms | Inverse-mapped bilinear & nearest warp over transformed bbox |

- **Smart `Auto` selection:** uses the GPU automatically when a **hardware** Vulkan/Metal/DX12 adapter (`DiscreteGpu`, `IntegratedGpu`, `VirtualGpu`) is detected; stays on the rayon CPU backend when only a software Vulkan driver (e.g., Mesa `llvmpipe`/`lavapipe` on headless servers) is present.
- **Reusable buffer pool:** storage and staging buffers are cached by slot and grown only when needed.
- **Verified live on Vulkan:** `tests/gpu_compute.rs` executes every WGSL shader (including all 38 blend modes, fused 6-pass Glow, and a full `AnimatedTitle` showcase render) under `RenderBackend::Gpu` on Mesa Vulkan lavapipe and asserts `< 1e-4` float parity with the CPU reference.

### 2. Native Reduced-Resolution Preview (`resolution_scale < 1.0`)

Previously, `0.5×` and `0.25×` preview evaluated every layer and effect at full 1080p and downsampled during the final warp. Now, when `resolution_scale < 1.0`:

- **Layer sources** render natively at preview resolution: Solids (`w*s × h*s`), Shapes (`render_shape_layer_scaled` with scaled root transform + strokes), Text (`render_text_layer_auto_scaled`), Footage (pre-downsampled once before masks/effects), and nested Precomps (propagate `resolution_scale` instead of resetting to `1.0`).
- **Masks & Layer Styles** scale vertices, expansion, feather, shadow distance, and blur/stroke sizes by `scale`.
- **All 308 Effects** automatically scale `unit == "px"` scalar parameters and absolute-pixel `Point2D`/`Point3D` parameters via `scale_effect_params_for_resolution` using the registry's `EffectParamSpec` metadata (leaving normalized `[0..1]` points untouched).
- **3D Cards** render their textures/styles at preview scale while preserving full-resolution 3D world geometry.
- **At `scale == 1.0`**, the pipeline takes the unmodified full-res path (0 changed pixels).

### 3. Exact CPU Optimisations + Opt-in `Draft` Quality

**Exact CPU (0 changed pixels at `RenderQuality::Full`):**
- **4-tap unrolled separable convolution (`model/kernels.rs`):** accumulates 4 taps in exact ascending order per loop iteration in both horizontal and vertical passes, cutting output row load/store traffic by 4× while staying bit-identical; Glow shares `row_extents` across both halo passes.
- **16×16 L1-resident occupancy tiles + analytical ray-AABB clip (`cat_generate.rs`):** Light Burst / Light Rays clips each pixel's ray to the alpha bounding box in O(1) and skips bilinear fetches over empty 16×16 tiles (dilated by 1 px for exact 2×2 bilinear footprints).
- **Hoisted local origins + plane-side culling + tight alpha bounds (`render3d/shadows.rs`):** transforms the shadow ray origin into each occluder's local space once per pixel (instead of 9×), skips card occluders when origin and the entire light disk lie strictly on the same side of the plane, and rejects rays outside tight non-zero alpha bounds (**519 ms → 369 ms** at 1080p exact).
- **Zero-allocation identity warp (`compositor/pipeline.rs`):** full-comp zero-offset layers sanitize alpha in-place instead of allocating a second 33 MB buffer.
- **Transparent-span skipping** in the 38-mode blender and integer blit, plus async font warm-up and move-semantics for `aux_layers`.

**Opt-in `RenderQuality::Draft` (explicit fast preview — never default for export):**
- **ROI-aware pyramid blur:** downsamples the active ROI 2× (radius ≥ 6) or 4× (radius ≥ 18), blurs, and bilinear-upsamples back.
- **10-tap Light Burst / Light Rays** (instead of 24 taps).
- **3-sample 3D soft shadows** (instead of 9 samples; `draft_3d` still uses 1).

### 4. Viewer RAM Cache (AE-style "green bar")

`StudioSession::render_current_frame` keeps finished frames in an LRU keyed by a hash of the serialized project + footage dims + comp + time + render options (including `resolution_scale`, `quality`, and `backend`). Bounded by `memory.ramCacheMb` (default 2048 MB, `0` disables) and cleared by *Edit ▸ Purge*.

## Measuring & Using

```sh
cd rust-engine

# Check detected GPU adapter and active backend
./target/release/rattlefx-cli gpu

# Benchmark Full Exact, Full Draft, Half, Quarter, Quarter+Draft, and RAM cache hit
cargo run --release --example render_bench -- all 5

# Render with preview scale, Draft quality, or forced GPU/CPU backend
./target/release/rattlefx-cli showcase particles --out /tmp/p.ecproj --render /tmp/p.png --scale 0.5 --quality draft
./target/release/rattlefx-cli render /tmp/p.ecproj --out /tmp/out.png --backend gpu

# Profile every layer & effect stage to stderr
RATTLEFX_PROFILE=1 ./target/release/rattlefx-cli showcase title --out /tmp/t.ecproj --render /tmp/t.png
```

## Honest limits

- **Hardware GPU benchmarks not measured on this VM:** this cloud VM has no physical GPU, so the `wgpu` WGSL pipelines were verified on Mesa's software Vulkan driver (`llvmpipe`/`lavapipe`). Real hardware GPU speed-ups require a physical Vulkan, Metal, or DX12 GPU.
- **GPU data transfers:** GPU-accelerated effects currently upload and read back per effect call (except Glow, which fuses all 6 stages into 1 upload + 1 readback). Keeping full layer textures resident on the GPU across the entire effect stack + compositor is the next architectural step for hardware GPUs.
- **Not all 308 effects have WGSL shaders yet:** the 8 WGSL compute shaders cover the dominant bottlenecks (all blurs/glows/feathers, Light Burst/Rays, Gradient Ramp, all 38 blend modes, 2D affine warp); the other effects fall back seamlessly to the CPU implementation.
- **Portable CPU target:** release builds target baseline x86-64 (SSE2); compiling locally with `RUSTFLAGS="-C target-cpu=native"` unlocks AVX2/AVX-512 auto-vectorisation.
