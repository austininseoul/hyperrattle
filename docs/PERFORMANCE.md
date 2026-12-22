# RattleFX Render Performance

RattleFX renders on the CPU in 32-bit float HDR. This page documents how the render path is
optimised, how to measure it, and the before/after numbers for the optimisation pass.

## TL;DR

| Showcase (1080p, warm frame) | Before | After | Speed-up |
|---|---:|---:|---:|
| Animated Title (Glow ×3, Drop Shadow, Text Animator) | 4,353 ms | 423 ms | 10.3× |
| 3D Particle Burst (Particle World + Light Burst + Glow ×2) | 7,539 ms | 1,355 ms | 5.6× |
| 3D Intersecting Cards + ray-traced soft shadows | 519 ms | 488 ms | 1.06× |
| Lottie Badge (1080×1080 vector shapes) | 168 ms | 120 ms | 1.4× |
| Viewer revisit of a cached frame (RAM cache hit) | full render | 6.8 ms | — |

Measured with `cargo run --release --example render_bench` on a 4-vCPU cloud VM (no GPU).
"Before" is commit `07fb4ad`; "after" is the optimisation commit (both fat-LTO release builds,
measured on a quiet machine). Cold first frames: title 4,588 → 791 ms, particles 8,254 → 1,343 ms.
The CLI single-frame title render (`rattlefx-cli showcase title --render`) went from ~4.5 s to ~0.8 s.

**Output is bit-identical.** Every showcase render was pixel-diffed against the pre-optimisation
build: 0 differing pixels, max channel delta 0. The new convolution kernel has a unit test proving
it is bit-identical to the naive loops it replaced, for both edge modes, sparse and dense inputs.

## What changed

### 1. One exact, ROI-aware, parallel separable convolution (`model/kernels.rs`)

Profiling (`RATTLEFX_PROFILE=1`) showed **~85 % of the title frame was Glow**, and every Glow,
Drop Shadow, Gaussian Blur, mask feather, text-animator blur, matte/keying choke and channel blur
had its own single-threaded `for y { for x { for tap … } }` loop over the full frame.

They now all call `kernels::convolve_separable`, which:

- **Skips empty space exactly.** It computes each row's non-zero span, convolves only the
  bounding box grown by the kernel radius, and per row only the columns that span can reach.
  A glow on a 300 px accent bar inside a 1920×1080 layer touches a sliver of the frame.
  Pixels outside are provably zero for both clamp and zero edge modes.
- **Runs rows in parallel** on the rayon pool (horizontal and vertical passes).
- **Vectorises.** Inner loops are `out[..] += row[..] * w` over contiguous slices (padded rows
  for the horizontal pass, whole-row accumulation for the vertical pass), which LLVM turns into
  SIMD.
- **Is bit-identical.** Taps are accumulated in the same ascending order from `0.0`, so every
  output float equals the old code's (`fast_convolution_is_bit_identical_to_naive_…` test).

### 2. Hot effects and compositor stages

| Stage | Change |
|---|---|
| Glow | Row-parallel bright pass and composite (on top of the fast blur). |
| CC Light Burst / Light Rays | Ray parameters hoisted out of the per-pixel loop; samples that fall outside the alpha bounding box (provably zero) skipped; row-parallel. |
| Gradient Ramp | Row-parallel. |
| Layer blend (38 modes) | Skips fully transparent source spans per row (exact for every mode except the 4 stencil/silhouette modes, which still visit every pixel). |
| Integer-offset layer blit | Row-parallel; transparent spans skipped. |
| `ImageF32::filled` (solids) | `[f32; 4]::repeat` memcpy-doubling instead of a per-pixel push loop. |
| Bilinear sampling | Interior fast path: four direct slice reads instead of four bounds-checked lookups. Used by warps, distortions, 3D texture sampling, light rays… |
| Object-ID (Cryptomatte) pass | Parallel; layer buffers are moved into the aux-layer map instead of cloned. |
| Fonts | The global font library is warmed on the pool while lower layers render, so the first text layer no longer stalls the frame on font discovery. |

### 3. Viewer RAM cache (AE-style "green bar")

`StudioSession::render_current_frame` (the interactive viewer path) keeps finished frames in an
LRU keyed by a hash of the **entire serialized project** + comp + time + render options. Any edit
changes the hash, so stale frames can never be shown; revisiting a frame while scrubbing or
looping a RAM preview is a memcpy. Bounded by the existing `memory.ramCacheMb` preference
(default 2048 MB, `0` disables) and cleared by *Edit ▸ Purge*. Export / render-queue paths do
not use it.

### 4. Build profile

`lto = "fat"` and `codegen-units = 1` for release builds of the engine, the Rune app and the UI
harness: whole-program inlining of the image/kernel helpers into the 308 effect loops.

## Measuring

```sh
cd rust-engine
cargo run --release --example render_bench               # all showcases, cold + warm
cargo run --release --example render_bench -- title 10   # one showcase, 10 warm frames
RATTLEFX_PROFILE=1 ./target/release/rattlefx-cli showcase particles --out /tmp/p.ecproj --render /tmp/p.png
```

`RATTLEFX_PROFILE=1` prints a per-stage breakdown (every layer source, effect, warp, layer
style, blend and 3D bin) to stderr; when unset the scopes cost one atomic load.

## Where the time goes now

Profiled warm frames after the pass (`RATTLEFX_PROFILE=1`):

| Frame | Dominant stages |
|---|---|
| Title (~0.42 s) | Glow on *Accent Rings* (~0.28 s — dense ring content, large radius), backdrop layer blit, Gradient Ramp (~25 ms), solids |
| Particles (~1.3 s) | CC Light Burst (~0.63 s — 24 bilinear samples per pixel inside the alpha bounds) and Glow on the particle layer (~0.58 s — dense content fills the ROI) |
| 3D cards (~0.49 s) | Ray-traced multi-sample soft shadows in the trailing 3D bin (~0.38 s, already parallel) |
| Lottie (~0.12 s) | Vector shape rasterisation |

All remaining hot spots are kept **exact** on purpose: no approximated blurs (box-blur cascades,
downsample-and-upscale glows) or reduced shadow sample counts were introduced, because they would
change pixels. Those are the obvious next levers if a lossy "draft" quality mode is ever wanted.

## Honest limits

- Still CPU-only. A GPU compute backend (wgpu) for effects is the next order-of-magnitude step.
- Builds target baseline x86-64 (SSE2) for portability; building with
  `RUSTFLAGS="-C target-cpu=native"` enables AVX2/AVX-512 for the vectorised loops.
- Preview resolution (½, ¼) still evaluates layer sources and effects at full resolution and
  downsamples at the end; true reduced-resolution effect evaluation needs per-effect parameter
  scaling and is not done yet.
