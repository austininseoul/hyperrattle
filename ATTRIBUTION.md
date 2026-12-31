# Sources and Licenses

The packages in this repository (`rattlefx-engine`, `rattlefx-app`, `crates/*`, and `verification/*`) are licensed under the **Apache License, Version 2.0** ([`LICENSE`](LICENSE)). This page documents the third-party assets, crates, public specifications, and related projects referenced by RattleFX.

## Public Specifications

RattleFX implements its compositing, codecs, interchange formats, and protocols from public specifications and standard references:

- **Compositing & Blend Modes:** W3C Compositing and Blending Level 1, Porter-Duff alpha compositing, and ISO 32000 (PDF) blend formulas, extended to all 38 RattleFX / motion-graphics blend modes (including Stencil, Silhouette, Alpha Add, and Luminescent Premul).
- **Timecode & Broadcast Frame Rates:** SMPTE ST 12-1 non-drop-frame and 29.97 / 59.94 drop-frame timecode conventions.
- **OpenEXR 2.0:** Academy Software Foundation OpenEXR 2.0 scanline specification (IEEE-754 binary16 `f16` / `f32` / `u32`, `None`/`Rle`/`Zips`/`Zip` scanline compression, multi-channel AOVs).
- **Video Containers & Bitstreams (Pure Rust, Zero FFmpeg):**
  - ISO/IEC 14496-12 (ISO BMFF / MP4) and QuickTime File Format (`MOV`).
  - ITU-T H.264 / ISO/IEC 14496-10 (`avc1` / `avcC`), ITU-T H.265 / HEVC (`hvc1` / `hvcC`), Alliance for Open Media AV1 (`av01` / `av1C`), Apple ProRes (`apch` / `ap4h`), and WebM / Matroska EBML (`VP9` / `AV1` / `Opus`).
- **Still Image, Audio & Color LUT Formats:**
  - PNG / zlib / DEFLATE (ISO/IEC 15948, RFC 1950, RFC 1951), JPEG, TIFF, TGA, BMP, WebP, GIF89a, Radiance RGBE (`.hdr`), SMPTE 268M DPX / Kodak Cineon, SVG 1.1 path syntax, Adobe Photoshop PSD layer structure, Adobe `.cube` 1D/3D LUT format.
  - RIFF/WAVE (PCM 16/24/32-bit float) and IFF/AIFF audio containers.
- **Motion Interchange:**
  - Lottie JSON (Bodymovin schema) and dotLottie (`.lottie` ZIP archive specification).
  - Clean-room RIFX binary container and XML representation for `.aep` / `.aepx` project interchange.
- **Typography:** OpenType / TrueType outline specification and Unicode text layout.
- **3D Meshes & Optics:** Wavefront `.obj` / `.mtl` and Binary/ASCII `.stl` geometry formats; thin-lens circle-of-confusion depth-of-field and Blinn-Phong lighting models.
- **Automation & Security:**
  - Model Context Protocol (MCP, protocol version `2024-11-05`) and JSON-RPC 2.0.
  - FIPS 180-4 (SHA-256) and RFC 2104 (HMAC-SHA256) for the loopback TCP control channel handshake.

## Fonts

The bundled fonts in `assets/fonts/` are licensed under the **SIL Open Font License 1.1**:

- `Inter-Regular.ttf`, `Inter-Medium.ttf`, `Inter-SemiBold.ttf` — see [`assets/fonts/OFL-Inter.txt`](assets/fonts/OFL-Inter.txt).
- `JetBrainsMono-Regular.ttf` — see [`assets/fonts/OFL-JetBrainsMono.txt`](assets/fonts/OFL-JetBrainsMono.txt).

## Icons

Vector stroke icons in [`rune-app/src/ui/icons.rs`](rune-app/src/ui/icons.rs) follow the clean minimalist stroke style inspired by Lucide (ISC / MIT licenses) and are authored directly as inline SVG path descriptors for the Rune canvas renderer.

## Web Studio Example Media

- `web-studio/public/sfx/*.wav` and `web-studio/public/demo/slow-keys.wav`: synthesized for this project (sound effects by `web-studio/scripts/make-sfx.mjs`).
- `web-studio/public/demo/voice-take.wav`: synthetic speech made with Piper, voice `en_US-bryce-medium` (public domain dataset).
- `web-studio/public/demo/take-01.jpg`: AI-generated picture of a person who does not exist.
- `web-studio/public/demo/aperture.png`: drawn for this project.

## Rust Crates

`rattlefx-engine` (`rust-engine/Cargo.toml`) uses the following direct crates (each under its own license, pinned in `rust-engine/Cargo.lock`):

- `image` (0.25 — PNG, JPEG, WebP, BMP, TGA, GIF, TIFF, Radiance HDR)
- `fontdue` (0.9) and `ttf-parser` (0.25)
- `serde` (1) and `serde_json` (1)
- `rayon` (1)
- `flate2` (1)
- `craft-video`, `craft-audio`, `craft-media` from [`storytold/craft-libs`](https://github.com/storytold/craft-libs) (MIT OR Apache-2.0 — clean-room pure-Rust H.264/HEVC/AV1/VP9/ProRes video codecs, AAC/Opus audio codecs, and ISO BMFF MP4/MOV muxing/demuxing)

`rattlefx-app` (`rune-app/Cargo.toml`) additionally links `rune` and `rune-kit` from an adjacent `../rune-upstream` checkout (plus `wasm-bindgen`, `js-sys`, and `web-sys` on `wasm32` targets).

## Related Projects

- **Rattle & AnTT (`anthropics/rattle`):** The systems language used in `crates/*.rt` and the dependent-type proof language used in `verification/src/*.antt`. This repository does not vendor Rattle or AnTT compiler source code.
- **Rune (`anomalyco/rune`, MIT license):** The GPU UI framework used by `rune-app/`. This repository does not vendor Rune source code. [`tools/ui-harness/rune`](tools/ui-harness/rune) and [`tools/ui-harness/rune-kit`](tools/ui-harness/rune-kit) provide CPU test doubles written against the public surface used by `rune-app/src` so headless UI tests and scene screenshots run without a GPU or display server.
- **EffectCraft / Adobe After Effects:** Inspired the motion-graphics workflow, layer model, keyboard shortcuts, 16 label colors, effect category taxonomy, expression helpers, and ExtendScript object model conventions. RattleFX is a clean-room implementation in Rattle and Rust.
