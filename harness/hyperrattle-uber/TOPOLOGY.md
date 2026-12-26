# HyperRattle Full Attack & Runtime Topology (`teal-guitar`)

Baseline commit: `4d9bba9` (`origin/main` after merging `mint-ladder v0.2.0` + `honey-hinge`).
Zero target-app bloat: all harness scripts live strictly under `harness/hyperrattle-uber/` with zero changes to workspace `Cargo.toml` dependencies.

## 1. Surfaces Mapped
- **CLI (`hyperframes` / `hyperrattle`, `hyperframes-cli/`):** 20 subcommands (`init`, `check`/`lint`/`validate`, `info`, `timeline`, `render`, `snapshot`, `effects`, `commands`, `exec`, `patch`, `add`, `export-lottie`, `import-lottie`, `import-aep`, `convert`, `preview`, `browser`, `doctor`, `verify`, `mcp`), `--json` dual output mode, exit codes `0`/`1`/`2`, hidden `*.hf-frames.json` frame-stream mode.
- **Engine CLI (`rattlefx-cli`, `rust-engine/src/bin/rattlefx_cli.rs`):** 15 subcommands (`new`, `showcase`, `info`, `commands`, `effects`, `set`, `get`, `exec`, `render`, `export-lottie`, `import-lottie`, `script`, `control`, `mcp`, hidden `gpu`).
- **MCP Stdio JSON-RPC 2.0 (`hyperframes mcp` + `rattlefx-cli mcp`):** 22 tools (`12` engine + `10` `hf_*`), 8 URI resources, cancellation thread, schema validator.
- **HTTP / WebSocket Live Studio Server (`hyperframes-server/`):** 16 routes (`/api/health`, `/api/project`, `/api/lint`, `/api/html`, `/api/patch`, `/api/command`, `/api/undo`, `/api/redo`, `/api/effects`, `/api/commands`, `/api/frame`, `/api/export`, `/ws`, `/assets/*`, `/*`), Origin/Host guard, 100 ms file watcher, `IoPolicy` confinement.
- **Input Parsers (`hyperframes-bridge/` + `rust-engine/`):** HTML/DOM, CSS & `@font-face`, inline/external SVG (`resvg 0.51` + fallback), GSAP/JS VM, Lottie JSON + `.lottie` ZIP, AEP RIFX + AEPX XML, `.ecproj` schema 1 & 2, `*.hf-frames.json`, `HtmlPatchOp`, DPX/Cineon, OpenEXR, PSD, WAV/AIFF, MP4/MOV, WebM VP9+alpha.
- **Compositor, Effects, Export Codecs & Script (`rust-engine/`):** 38 blend modes, 300+ VFX/audio effects, 3D camera/lights/shadows, 8 export codecs (H.264, HEVC, AV1, ProRes, WebM VP9, GIF89a, PNG/JPEG/EXR, Lottie JSON), ExtendScript runtime, Rattle `rt_core` (537 AnTT theorems).

## 2. Confirmed Defect Buckets Found Before Fix
1. **Panics & Crashes (`SIGABRT` / `exit 101` / Rayon panics):**
   - `rust-engine/src/session.rs:1227,1229,1416,1420`: VBR H.264 `<= 15 fps` `.clamp(32, two_sec)` panic (`min > max`) + `> 144` CPU cores clamp panic.
   - `rust-engine/src/export/craft_codecs.rs:580,703-707`: ProRes `1xN` / `Nx1` Rayon slice-OOB panic.
   - `rust-engine/src/lottie/mod.rs:238,247,263`: `.lottie` ZIP Central Directory slice-OOB panic + unbounded Deflate zip bomb.
   - `rust-engine/src/lottie/import.rs:623-632`: Lottie gradient `"p": u64::MAX` capacity-overflow OOM panic.
   - `rust-engine/src/export/image_io.rs:315-316,1173-1176` & `exr.rs:372-379,432,845-897`: DPX/PSD/EXR pre-validation OOM (`SIGABRT`) + EXR RLE `0x80` (`-128i8`) panic + zlib bomb.
   - `rust-engine/src/text/font.rs:158-159`: TTF `cmap` format-12 `n_groups` unchecked `Vec::reserve` OOM.
   - `rust-engine/src/aep/rifx.rs:106,132,263,369`: Unbounded recursion in `.aep` RIFX & `.aepx` XML.
   - `rust-engine/src/model/kernels.rs:483-505,896-899`, `effects/cat_blur.rs:297`, `effects/cat_utility.rs:499`, `effects/cat_keying.rs:381-866`, `expr/builtins.rs:842,851`, `effects/cat_audio.rs:278-365`: Unbounded blur `usize::MAX + 1` panic, dynamic `.clamp()` NaN/negative-threshold panics, low-sample-rate Biquad panic.
   - `rust-engine/src/script/runtime.rs:264-265`: ExtendScript `#include "` slice `s[1..0]` panic.
   - `rust-engine/src/bin/rattlefx_cli.rs`: `BrokenPipe` panics on `println!` + unvalidated `0x0`/huge/NaN args in `new`.
2. **Security, Confinement & Protocol Integrity:**
   - `hyperframes-server/src/store.rs:534-554` & `hyperframes-bridge/src/parser/document.rs:270-314`: `file:/...` single-slash URI mismatch + `data-composition-src` read during `parse_html` before `check_assets`.
   - `rust-engine/src/commands/project_cmds.rs:573-586` & `render_cmds.rs:847-880`: `file.runScript` / `script.run` lack `session.io.is_confined()` check.
   - `hyperframes-cli/src/commands/init.rs:159-164`: `init --force` follows symlinks outside project dir.
   - `hyperframes-cli/src/mcp.rs:93,189-193` & `rust-engine/src/mcp/mod.rs:65,450-503`: Unbounded stdio line read (OOM), `rattlefx-cli mcp` aborts on invalid UTF-8, mutating `tools/call` notifications execute side effects, `render_preview` `u64->u32` truncation & uncapped `times.len()`.
   - `hyperframes-bridge/src/frame_stream.rs:70-72,414-422` & `rust-engine/src/model/project.rs:889-939`: Unclamped `frame_stream` width/height OOM, `.ecproj` schema 1 bypasses `IoPolicy` & dims + `max_id + 1` overflow.
3. **Merge Seams (`6e6e923`), Codec Corruption, Temp Leaks & Perf:**
   - `rust-engine/src/compositor/pipeline.rs:1649-1699`: `bottom_covers_all` ignores WebM VP9+alpha (`yuv.a.is_some()`), dropping comp background or ghosting `reuse_buf`.
   - `rust-engine/src/text/font.rs:867-878,834,1147-1165,746-791`: `heaviest_weight` omits `system_faces` & `family_aliases`; `"serif"` mismatch; `@font-face` re-registration no-op & eviction index shift cache poisoning.
   - `hyperframes-bridge/src/parser/document.rs:566` & `resvg_render.rs:119-145`: Eager `@font-face` `fontdb` parsing regressed `cli:info` from `~4 ms` to `36–83 ms`.
   - `rust-engine/src/export/craft_codecs.rs:837-841,947-951,1010-1014` & `export/video.rs:1574-1724`: Odd-width HEVC/AV1/VP9 row shear & `1xN` blackout; WebM `>32.767s` single-cluster `i16` timestamp freeze.
   - `hyperframes-cli/src/commands/media.rs:541-576`: `render_frame_stream_cmd` writes H.264 MP4 bytes into `.gif`/`.webm`/`.exr`.
   - `hyperframes-bridge/src/media/assets.rs:174-189`: Non-exclusive uncleaned `/tmp/hyperframes-bridge/*` temp file leak on `data:` URIs.
   - `hyperframes-server/src/http.rs:316-320`: Watcher stalls permanently on `lock-timeout`.
   - `rust-engine/src/script/mod.rs:257,275` & `script/runtime.rs:151`: Pre-existing Windows CI failure (`\\?\C:\...` unescaped in JS string literal, plus `#includepath` splitting on `:`).
