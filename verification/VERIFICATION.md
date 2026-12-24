# RattleFX Formal Verification Suite (AnTT)

**537 formal AnTT theorems in 12 suites — 0 holes, 0 `sorry`/`admit`, 0 axioms.**

`tools/verify-antt.sh` checks all of them with the real `antt` and `antt-core --kernel both --allow-native-ext nat`. The numerical checker cannot derive 1 `grind` step (`tl_ramp_delta_zero`) and only samples it; the real AnTT accepts it.

Every theorem is mechanically checked for AnTT syntax, scoping, alphabetical imports, Presburger/omega + lemma proof derivations, and exhaustive + critical-grid + randomized numerical verification by [`tools/check_proofs.py`](../tools/check_proofs.py). All 537 theorems are wired into a single master record `rattlefx.All.rattlefx_verified_suite` so `antt-core` verifies the entire proof dependency graph in one pass.

## Suite Summary

| Suite | File | Definitions | Theorems | Omega | Lemma | Path | Grind (Open) | Coverage |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 1 | [`Time.antt`](src/Time.antt) | 15 | 55 | 92 | 54 | 2 | 0 (0) | Division lemmas, rational tick conversions (24/25/30/48/50/60/120/23.976/29.97/59.94 fps), frame monotonicity & zero drift, 29.97 & 59.94 drop-frame bijection/skip invariants, clock round-trip, work-area clamping, time stretch & time-reverse bounds, shutter sampling bounds |
| 2 | [`Geom3D.antt`](src/Geom3D.antt) | 18 | 47 | 61 | 34 | 11 | 0 (0) | Fixed-point clamping & order laws, rect containment & intersection, 256px tile grid coverage, bilinear weight conservation (`= 65536`) & convexity, nearest-neighbor coordinate bounds, 3D frustum/depth normalization & NDC projection bounds, matrix identity & scale invariants |
| 3 | [`Color38.antt`](src/Color38.antt) | 38 | 82 | 81 | 35 | 7 | 13 (0) | 8-bit/16-bit channel bounds & round-trip, luma & invert involutions, premultiply `<= alpha`, opacity lerp conservation (`opacity=0 => dst`, `opacity=255 => blended`), blend mode invariants across all 38 RattleFX blend modes (Normal, Dissolve, Darken/Lighten/Multiply/Screen/Add/Subtract/Divide/Difference/Exclusion/Overlay/SoftLight/HardLight/LinearLight/VividLight/PinLight/HardMix/HSL/Stencil/Silhouette/AlphaAdd/LuminescentPremul) |
| 4 | [`Keyframe.antt`](src/Keyframe.antt) | 15 | 37 | 61 | 61 | 49 | 0 (0) | Linear interpolation endpoints, convexity & monotonicity, cubic Bezier Bernstein polynomial partition of unity (`b0+b1+b2+b3 == 10000^3`) & convex hull bounds, hold keyframe constancy, roving keyframe monotonicity & bounds, Easy Ease influence bounds (`1..=10000`) & segment progress |
| 5 | [`Surface.antt`](src/Surface.antt) | 19 | 37 | 34 | 25 | 2 | 0 (0) | Pixel buffer size & byte offset bounds (`4 * (y * w + x) + 3 < 4 * w * h`), 16K no-overflow, row alignment, coordinate recovery & flip involutions, track matte alpha clamping (`Alpha`, `AlphaInv`, `Luma`, `LumaInv`), all 7 mask modes (`None`, `Add`, `Subtract`, `Intersect`, `Lighten`, `Darken`, `Difference`), 1D & 2D box blur kernel weight conservation |
| 6 | [`Vector.antt`](src/Vector.antt) | 18 | 30 | 28 | 2 | 2 | 0 (0) | Trim Paths start/end clamping, span & offset wrap bounds, polygon winding bounds & edge/vertex counts, bounding box inclusion & union algebra, repeater count & opacity bounds, stroke width & round-corner radius clamping |
| 7 | [`Compose.antt`](src/Compose.antt) | 14 | 32 | 35 | 32 | 1 | 0 (0) | Porter-Duff `over` alpha monotonicity (`dst_a <= out_a <= 255`), commutativity, identity elements & 3-layer associative bounds, effective/masked/triple opacity bounds, all 9 layer style spread/choke/glow/bevel/satin/overlay/gradient/stroke bounds, shutter sample average conservation |
| 8 | [`Audio.antt`](src/Audio.antt) | 16 | 28 | 24 | 13 | 5 | 0 (0) | Stereo mix clamping & averaging, pan gain conservation (`left + right == 10000`), gain/dBFS attenuation & monotonicity, peak meter bounds, delay ring-buffer index wrap bounds (`idx % len < len`), sample frame count & interleaved buffer indexing bounds |
| 9 | [`RenderSafety.antt`](src/RenderSafety.antt) | 16 | 35 | 36 | 11 | 1 | 0 (0) | Render queue source-protection disjointness & progress bounds, frame range count (`last >= first => count == last - first + 1`) & step bounds, EXR/MP4/ProRes/WAV header size & alignment bounds, 4K RGBA f32 memory budget & cache bounds, undo/redo history stack conservation & capacity monotonicity |
| 10 | [`HyperFramesTimeline.antt`](src/HyperFramesTimeline.antt) | 33 | 65 | 115 | 47 | 15 | 4 (1) | Derived clip ends, reference offsets clamped at 0, reference depth counter, 30 ms split boundary with exact sum of the halves, rate clamp `[100, 5000]`, monotonic & bounded source time, linear speed-ramp integral, nested composition time, host-slot cuts, lane packing without overlap |
| 11 | [`HyperFramesLayout.antt`](src/HyperFramesLayout.antt) | 25 | 50 | 85 | 64 | 0 | 0 (0) | `contain` is the largest fit and `cover` the smallest, both touch an axis, even 4:2:0 sizes, centering & cropping, action-safe and title-safe nesting, flex offsets for start/center/end/space-between, stage coordinate mapping, clamp to stage |
| 12 | [`HyperFramesPatch.antt`](src/HyperFramesPatch.antt) | 10 | 39 | 20 | 0 | 0 | 19 (0) | Span validity & disjointness, length conservation for one and two patches, monotonic offset remapping, identity for patches that keep the length, inverse patches, order of later spans |
| — | [`All.antt`](src/All.antt) & [`Lib.antt`](src/Lib.antt) | — | — | — | — | — | — | Aggregator: re-exports the 12 suites and binds all 537 theorems into `RattleFXProofSuite` / `rattlefx_verified_suite` |
| **Total** | **14 files** | **237** | **537** | **672** | **378** | **95** | **36 (1)** | **0 holes, 0 axioms, ~16.5M numerical samples** |

## What Is Not Proved

The theorems are about natural-number definitions. `vectors.tsv` compares each linked HyperFrames definition with its engine function; this is a test, not a proof. Unit tests in `crates/hf_*/tests/` cover the code that has no AnTT definition: slice loops (`resolve_ref_chain`, `pack_lanes`, `flex_layout`, `apply_patches`, `remap_through`), signed offsets and saturation.

## Companion Artifacts

- [`antt-project.json`](antt-project.json) — AnTT project manifest (`name: "rattlefx"`, `native-extensions: ["nat"]`).
- [`links.txt`](links.txt) — Maps AnTT definitions across all 12 suites to their corresponding pure Rattle / `rt_core` implementations in `crates/*.rt` and `rust-engine/src/rt_core/`.
- [`vectors.tsv`](vectors.tsv) — Concrete deterministic numerical test vectors and exhaustive FNV-1a table hashes covering every suite, generated and checked by `tools/check_proofs.py`.

## Running the Checkers

Run the standalone syntax, proof-step, zero-hole audit, numerical property verifier, and vector checker:

```bash
python3 tools/check_proofs.py
```

Run with strict Rust engine symbol verification (verifies every linked `rt_core::*` function exists):

```bash
python3 tools/check_proofs.py --strict-engine
```

Regenerate `verification/vectors.tsv` after updating `verification/links.txt`:

```bash
python3 tools/check_proofs.py --write-vectors
```

When `antt` and `antt-core` are installed from Rattle upstream, run the full AnTT kernel checker:

```bash
cargo build --release --manifest-path /path/to/rattle/antt/Cargo.toml
RATTLE_UPSTREAM=/path/to/rattle ./tools/verify-antt.sh
```
