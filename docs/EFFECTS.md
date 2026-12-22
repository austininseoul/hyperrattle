# RattleFX Built-in Effects & Animation Presets Catalog

RattleFX includes **308 built-in 32-bit float HDR visual & audio effects** across **21 categories** (`rust-engine/src/effects/cat_*.rs`) and **84 built-in animation presets** across **7 categories** (`rust-engine/src/effects/presets.rs`).

- **Total Effects:** 308 (295 visual 32-bit float RGBA HDR + 13 stereo 32-bit float audio DSP)
- **32-bit Float HDR (`supports_32bpc`):** 308 / 308
- **GPU-Eligible Flagged (`supports_gpu`):** 280 / 308 (executed in pure-Rust 32-bit float CPU pipeline with SIMD/Rayon parallelism; flagged for GPU backend compatibility)
- **Audio DSP Effects (`is_audio`):** 13 / 308
- **Animation Presets (`.ecpreset`):** 84 across 7 categories

You can also inspect or filter this catalog live from the CLI or MCP server:

```bash
rattlefx-cli effects
rattlefx-cli effects --category "Color Correction"
rattlefx-cli --json effects --filter glow
```

## Category Summary

| # | Category | Source Module | Effects | GPU-Flagged | 32-bpc HDR | Domain |
| ---: | --- | --- | ---: | ---: | ---: | --- |
| 1 | [3D Channel](#3d-channel) | `rust-engine/src/effects/cat_3d.rs` | 9 | 8 | 9 | Visual HDR |
| 2 | [Audio](#audio) | `rust-engine/src/effects/cat_audio.rs` | 13 | 0 | 13 | Audio DSP |
| 3 | [Blur & Sharpen](#blur--sharpen) | `rust-engine/src/effects/cat_blur.rs` | 16 | 15 | 16 | Visual HDR |
| 4 | [Channel](#channel) | `rust-engine/src/effects/cat_channel.rs` | 13 | 13 | 13 | Visual HDR |
| 5 | [Color Correction](#color-correction) | `rust-engine/src/effects/cat_color.rs` | 40 | 40 | 40 | Visual HDR |
| 6 | [Distort](#distort) | `rust-engine/src/effects/cat_distort.rs` | 39 | 35 | 39 | Visual HDR |
| 7 | [Expression Controls](#expression-controls) | `rust-engine/src/effects/cat_control.rs` | 9 | 9 | 9 | Visual HDR |
| 8 | [Generate](#generate) | `rust-engine/src/effects/cat_generate.rs` | 26 | 25 | 26 | Visual HDR |
| 9 | [Immersive Video](#immersive-video) | `rust-engine/src/effects/cat_vr.rs` | 12 | 12 | 12 | Visual HDR |
| 10 | [Keying](#keying) | `rust-engine/src/effects/cat_keying.rs` | 12 | 12 | 12 | Visual HDR |
| 11 | [Matte](#matte) | `rust-engine/src/effects/cat_matte.rs` | 7 | 4 | 7 | Visual HDR |
| 12 | [Noise & Grain](#noise--grain) | `rust-engine/src/effects/cat_noise.rs` | 13 | 12 | 13 | Visual HDR |
| 13 | [Obsolete](#obsolete) | `rust-engine/src/effects/cat_obsolete.rs` | 9 | 9 | 9 | Visual HDR |
| 14 | [Paint](#paint) | `rust-engine/src/effects/cat_paint.rs` | 1 | 0 | 1 | Visual HDR |
| 15 | [Perspective](#perspective) | `rust-engine/src/effects/cat_perspective.rs` | 10 | 9 | 10 | Visual HDR |
| 16 | [Simulation](#simulation) | `rust-engine/src/effects/cat_sim.rs` | 18 | 18 | 18 | Visual HDR |
| 17 | [Stylize](#stylize) | `rust-engine/src/effects/cat_stylize.rs` | 25 | 25 | 25 | Visual HDR |
| 18 | [Text](#text) | `rust-engine/src/effects/cat_text.rs` | 2 | 2 | 2 | Visual HDR |
| 19 | [Time](#time) | `rust-engine/src/effects/cat_time.rs` | 8 | 8 | 8 | Visual HDR |
| 20 | [Transition](#transition) | `rust-engine/src/effects/cat_transition.rs` | 17 | 17 | 17 | Visual HDR |
| 21 | [Utility](#utility) | `rust-engine/src/effects/cat_utility.rs` | 9 | 7 | 9 | Visual HDR |
| | **Total (21 Categories)** | `rust-engine/src/effects/mod.rs` | **308** | **280** | **308** | **295 Visual + 13 Audio** |

---

## Complete Effect Reference (All 308 Effects)

### 3D Channel

Source: [`rust-engine/src/effects/cat_3d.rs`](../rust-engine/src/effects/cat_3d.rs) — **9 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 1 | `ec.3d.channelextract` | 3D Channel Extract | 6 | Yes | Yes | Visual |
| 2 | `ec.3d.instance3d` | 3D Layer Instance | 1 | No | Yes | Visual |
| 3 | `ec.3d.cryptomatte` | Cryptomatte | 5 | Yes | Yes | Visual |
| 4 | `ec.3d.depthmatte` | Depth Matte | 3 | Yes | Yes | Visual |
| 5 | `ec.3d.depthoffield` | Depth of Field | 4 | Yes | Yes | Visual |
| 6 | `ec.3d.extractor` | EXtractoR | 8 | Yes | Yes | Visual |
| 7 | `ec.3d.fog3d` | Fog 3D | 8 | Yes | Yes | Visual |
| 8 | `ec.3d.idmatte` | ID Matte | 5 | Yes | Yes | Visual |
| 9 | `ec.3d.identifier` | IDentifier | 3 | Yes | Yes | Visual |

### Audio

Source: [`rust-engine/src/effects/cat_audio.rs`](../rust-engine/src/effects/cat_audio.rs) — **13 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 10 | `ec.audio.backwards` | Backwards | 1 | No | Yes | Audio |
| 11 | `ec.audio.basstreble` | Bass & Treble | 2 | No | Yes | Audio |
| 12 | `ec.audio.compressor` | Compressor | 8 | No | Yes | Audio |
| 13 | `ec.audio.delay` | Delay | 5 | No | Yes | Audio |
| 14 | `ec.audio.distortion` | Distortion | 7 | No | Yes | Audio |
| 15 | `ec.audio.flangechorus` | Flange & Chorus | 9 | No | Yes | Audio |
| 16 | `ec.audio.gate` | Gate | 4 | No | Yes | Audio |
| 17 | `ec.audio.highlowpass` | High-Low Pass | 4 | No | Yes | Audio |
| 18 | `ec.audio.modulator` | Modulator | 4 | No | Yes | Audio |
| 19 | `ec.audio.parametriceq` | Parametric EQ | 12 | No | Yes | Audio |
| 20 | `ec.audio.reverb` | Reverb | 6 | No | Yes | Audio |
| 21 | `ec.audio.stereomixer` | Stereo Mixer | 5 | No | Yes | Audio |
| 22 | `ec.audio.tone` | Tone | 7 | No | Yes | Audio |

### Blur & Sharpen

Source: [`rust-engine/src/effects/cat_blur.rs`](../rust-engine/src/effects/cat_blur.rs) — **16 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 23 | `ec.blur.bilateral` | Bilateral Blur | 3 | Yes | Yes | Visual |
| 24 | `ec.blur.cameralens` | Camera Lens Blur | 13 | Yes | Yes | Visual |
| 25 | `ec.blur.camerashakedeblur` | Camera-Shake Deblur | 6 | No | Yes | Visual |
| 26 | `ec.blur.channel` | Channel Blur | 6 | Yes | Yes | Visual |
| 27 | `ec.blur.compound` | Compound Blur | 4 | Yes | Yes | Visual |
| 28 | `ec.blur.cccross` | Cross Blur | 4 | Yes | Yes | Visual |
| 29 | `ec.blur.directional` | Directional Blur | 2 | Yes | Yes | Visual |
| 30 | `ec.blur.fastbox` | Fast Box Blur | 4 | Yes | Yes | Visual |
| 31 | `ec.blur.ccradialfast` | Fast Radial Blur | 3 | Yes | Yes | Visual |
| 32 | `ec.blur.gaussian` | Gaussian Blur | 3 | Yes | Yes | Visual |
| 33 | `ec.blur.radial` | Radial Blur | 5 | Yes | Yes | Visual |
| 34 | `ec.blur.sharpen` | Sharpen | 1 | Yes | Yes | Visual |
| 35 | `ec.blur.smart` | Smart Blur | 3 | Yes | Yes | Visual |
| 36 | `ec.blur.unsharp` | Unsharp Mask | 3 | Yes | Yes | Visual |
| 37 | `ec.blur.ccradial` | Variable Radial Blur | 4 | Yes | Yes | Visual |
| 38 | `ec.blur.ccvector` | Vector Blur | 7 | Yes | Yes | Visual |

### Channel

Source: [`rust-engine/src/effects/cat_channel.rs`](../rust-engine/src/effects/cat_channel.rs) — **13 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 39 | `ec.channel.arithmetic` | Arithmetic | 5 | Yes | Yes | Visual |
| 40 | `ec.channel.blend` | Blend | 4 | Yes | Yes | Visual |
| 41 | `ec.channel.calculations` | Calculations | 9 | Yes | Yes | Visual |
| 42 | `ec.channel.combiner` | Channel Combiner | 6 | Yes | Yes | Visual |
| 43 | `ec.channel.compoundarithmetic` | Compound Arithmetic | 6 | Yes | Yes | Visual |
| 44 | `ec.channel.invert` | Invert | 2 | Yes | Yes | Visual |
| 45 | `ec.channel.minimax` | Minimax | 5 | Yes | Yes | Visual |
| 46 | `ec.channel.removecolormatting` | Remove Color Matting | 2 | Yes | Yes | Visual |
| 47 | `ec.channel.setchannels` | Set Channels | 9 | Yes | Yes | Visual |
| 48 | `ec.channel.setmatte` | Set Matte | 6 | Yes | Yes | Visual |
| 49 | `ec.channel.shiftchannels` | Shift Channels | 4 | Yes | Yes | Visual |
| 50 | `ec.channel.solidcomposite` | Solid Composite | 4 | Yes | Yes | Visual |
| 51 | `ec.channel.cccomposite` | Source Composite | 4 | Yes | Yes | Visual |

### Color Correction

Source: [`rust-engine/src/effects/cat_color.rs`](../rust-engine/src/effects/cat_color.rs) — **40 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 52 | `ec.color.autocolor` | Auto Color | 6 | Yes | Yes | Visual |
| 53 | `ec.color.autocontrast` | Auto Contrast | 5 | Yes | Yes | Visual |
| 54 | `ec.color.autolevels` | Auto Levels | 5 | Yes | Yes | Visual |
| 55 | `ec.color.blackwhite` | Black & White | 8 | Yes | Yes | Visual |
| 56 | `ec.color.brightnesscontrast` | Brightness & Contrast | 3 | Yes | Yes | Visual |
| 57 | `ec.color.broadcast` | Broadcast Colors | 3 | Yes | Yes | Visual |
| 58 | `ec.color.changecolor` | Change Color | 9 | Yes | Yes | Visual |
| 59 | `ec.color.changetocolor` | Change to Color | 9 | Yes | Yes | Visual |
| 60 | `ec.color.channelmixer` | Channel Mixer | 13 | Yes | Yes | Visual |
| 61 | `ec.color.cccoloroffset` | Channel Offset | 7 | Yes | Yes | Visual |
| 62 | `ec.color.colorbalance` | Color Balance | 10 | Yes | Yes | Visual |
| 63 | `ec.color.colorbalancehls` | Color Balance (HLS) | 3 | Yes | Yes | Visual |
| 64 | `ec.color.lumetri` | Color Grading | 19 | Yes | Yes | Visual |
| 65 | `ec.color.colorlink` | Color Link | 5 | Yes | Yes | Visual |
| 66 | `ec.color.cccolorneutralizer` | Color Neutralizer | 7 | Yes | Yes | Visual |
| 67 | `ec.color.colorstabilizer` | Color Stabilizer | 9 | Yes | Yes | Visual |
| 68 | `ec.color.colorama` | Colorama | 10 | Yes | Yes | Visual |
| 69 | `ec.color.cckernel` | Convolution Kernel | 14 | Yes | Yes | Visual |
| 70 | `ec.color.curves` | Curves | 12 | Yes | Yes | Visual |
| 71 | `ec.color.equalize` | Equalize | 2 | Yes | Yes | Visual |
| 72 | `ec.color.exposure` | Exposure | 13 | Yes | Yes | Visual |
| 73 | `ec.color.gammapedestalgain` | Gamma/Pedestal/Gain | 10 | Yes | Yes | Visual |
| 74 | `ec.color.huesaturation` | Hue/Saturation | 26 | Yes | Yes | Visual |
| 75 | `ec.color.leavecolor` | Leave Color | 5 | Yes | Yes | Visual |
| 76 | `ec.color.levels` | Levels | 8 | Yes | Yes | Visual |
| 77 | `ec.color.levelsic` | Levels (Individual Controls) | 27 | Yes | Yes | Visual |
| 78 | `ec.color.cctoner` | Multi-Tone Tint | 7 | Yes | Yes | Visual |
| 79 | `ec.color.ociocdl` | OCIO CDL Transform | 6 | Yes | Yes | Visual |
| 80 | `ec.color.ociocolorspace` | OCIO Color Space Transform | 2 | Yes | Yes | Visual |
| 81 | `ec.color.ociodisplay` | OCIO Display Transform | 5 | Yes | Yes | Visual |
| 82 | `ec.color.ociofile` | OCIO File Transform | 5 | Yes | Yes | Visual |
| 83 | `ec.color.ociolook` | OCIO Look Transform | 4 | Yes | Yes | Visual |
| 84 | `ec.color.psarbitrarymap` | PS Arbitrary Map | 5 | Yes | Yes | Visual |
| 85 | `ec.color.photofilter` | Photo Filter | 4 | Yes | Yes | Visual |
| 86 | `ec.color.selectivecolor` | Selective Color | 37 | Yes | Yes | Visual |
| 87 | `ec.color.shadowhighlight` | Shadow/Highlight | 12 | Yes | Yes | Visual |
| 88 | `ec.color.tint` | Tint | 3 | Yes | Yes | Visual |
| 89 | `ec.color.tritone` | Tritone | 4 | Yes | Yes | Visual |
| 90 | `ec.color.vibrance` | Vibrance | 2 | Yes | Yes | Visual |
| 91 | `ec.color.videolimiter` | Video Limiter | 5 | Yes | Yes | Visual |

### Distort

Source: [`rust-engine/src/effects/cat_distort.rs`](../rust-engine/src/effects/cat_distort.rs) — **39 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 92 | `ec.distort.bezierwarp` | Bezier Warp | 13 | Yes | Yes | Visual |
| 93 | `ec.distort.bulge` | Bulge | 6 | Yes | Yes | Visual |
| 94 | `ec.distort.cornerpin` | Corner Pin | 4 | Yes | Yes | Visual |
| 95 | `ec.distort.ccsmear` | Directional Smear | 4 | Yes | Yes | Visual |
| 96 | `ec.distort.displacementmap` | Displacement Map | 7 | Yes | Yes | Visual |
| 97 | `ec.distort.ccflomotion` | Dual Lens Warp | 6 | Yes | Yes | Visual |
| 98 | `ec.distort.ccsplit2` | Dual Split Warp | 4 | Yes | Yes | Visual |
| 99 | `ec.distort.ccbender` | Flexible Bend | 5 | Yes | Yes | Visual |
| 100 | `ec.distort.cclens` | Lens Distortion | 3 | Yes | Yes | Visual |
| 101 | `ec.distort.liquify` | Liquify | 7 | Yes | Yes | Visual |
| 102 | `ec.distort.magnify` | Magnify | 9 | Yes | Yes | Visual |
| 103 | `ec.distort.meshwarp` | Mesh Warp | 8 | Yes | Yes | Visual |
| 104 | `ec.distort.mirror` | Mirror | 2 | Yes | Yes | Visual |
| 105 | `ec.distort.offset` | Offset | 2 | Yes | Yes | Visual |
| 106 | `ec.distort.opticscompensation` | Optics Compensation | 5 | Yes | Yes | Visual |
| 107 | `ec.distort.ccblobbylize` | Organic Displacement | 11 | Yes | Yes | Visual |
| 108 | `ec.distort.ccpageturn` | Page Curl | 9 | Yes | Yes | Visual |
| 109 | `ec.distort.ccpowerpin` | Perspective Pin | 10 | Yes | Yes | Visual |
| 110 | `ec.distort.polar` | Polar Coordinates | 2 | Yes | Yes | Visual |
| 111 | `ec.distort.ccripplepulse` | Pulsed Ripple | 6 | Yes | Yes | Visual |
| 112 | `ec.distort.reshape` | Reshape | 7 | Yes | Yes | Visual |
| 113 | `ec.distort.ripple` | Ripple | 7 | Yes | Yes | Visual |
| 114 | `ec.distort.cctiler` | Scaled Tiles | 3 | Yes | Yes | Visual |
| 115 | `ec.distort.ccslant` | Slant | 3 | Yes | Yes | Visual |
| 116 | `ec.distort.smear` | Smear | 5 | Yes | Yes | Visual |
| 117 | `ec.distort.spherize` | Spherize | 2 | Yes | Yes | Visual |
| 118 | `ec.distort.ccsplit` | Split Warp | 3 | Yes | Yes | Visual |
| 119 | `ec.distort.ccgriddler` | Tile Grid | 5 | Yes | Yes | Visual |
| 120 | `ec.distort.transform` | Transform | 10 | Yes | Yes | Visual |
| 121 | `ec.distort.turbulentdisplace` | Turbulent Displace | 8 | Yes | Yes | Visual |
| 122 | `ec.distort.twirl` | Twirl | 3 | Yes | Yes | Visual |
| 123 | `ec.distort.twirllegacy` | Twirl (Legacy) | 3 | Yes | Yes | Visual |
| 124 | `ec.distort.ccbendit` | Two-Point Bend | 5 | Yes | Yes | Visual |
| 125 | `ec.distort.warp` | Warp | 5 | Yes | Yes | Visual |
| 126 | `ec.distort.wavewarp` | Wave Warp | 7 | Yes | Yes | Visual |
| 127 | `ec.distort.upscale` | Detail-preserving Upscale | 4 | No | Yes | Visual |
| 128 | `ec.distort.puppet` | Puppet | 11 | No | Yes | Visual |
| 129 | `ec.distort.rollingshutterrepair` | Rolling Shutter Repair | 5 | No | Yes | Visual |
| 130 | `ec.distort.warpstabilizer` | Warp Stabilizer | 6 | No | Yes | Visual |

### Expression Controls

Source: [`rust-engine/src/effects/cat_control.rs`](../rust-engine/src/effects/cat_control.rs) — **9 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 131 | `ec.control.point3d` | 3D Point Control | 1 | Yes | Yes | Visual |
| 132 | `ec.control.angle` | Angle Control | 1 | Yes | Yes | Visual |
| 133 | `ec.control.checkbox` | Checkbox Control | 1 | Yes | Yes | Visual |
| 134 | `ec.control.color` | Color Control | 1 | Yes | Yes | Visual |
| 135 | `ec.control.dropdown` | Dropdown Menu Control | 1 | Yes | Yes | Visual |
| 136 | `ec.control.layer` | Layer Control | 1 | Yes | Yes | Visual |
| 137 | `ec.control.point` | Point Control | 1 | Yes | Yes | Visual |
| 138 | `ec.control.slider` | Slider Control | 1 | Yes | Yes | Visual |
| 139 | `ec.control.stereo3d` | Stereo 3D Controls | 5 | Yes | Yes | Visual |

### Generate

Source: [`rust-engine/src/effects/cat_generate.rs`](../rust-engine/src/effects/cat_generate.rs) — **26 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 140 | `ec.generate.fourcolor` | 4-Color Gradient | 12 | Yes | Yes | Visual |
| 141 | `ec.generate.advancedlightning` | Advanced Lightning | 11 | Yes | Yes | Visual |
| 142 | `ec.generate.audiospectrum` | Audio Spectrum | 9 | Yes | Yes | Visual |
| 143 | `ec.generate.audiowaveform` | Audio Waveform | 8 | Yes | Yes | Visual |
| 144 | `ec.generate.beam` | Beam | 10 | Yes | Yes | Visual |
| 145 | `ec.generate.cellpattern` | Cell Pattern | 6 | Yes | Yes | Visual |
| 146 | `ec.generate.checkerboard` | Checkerboard | 7 | Yes | Yes | Visual |
| 147 | `ec.generate.circle` | Circle | 9 | Yes | Yes | Visual |
| 148 | `ec.generate.ellipse` | Ellipse | 8 | Yes | Yes | Visual |
| 149 | `ec.generate.eyedropperfill` | Eyedropper Fill | 4 | Yes | Yes | Visual |
| 150 | `ec.generate.fill` | Fill | 5 | Yes | Yes | Visual |
| 151 | `ec.generate.fractal` | Fractal | 8 | No | Yes | Visual |
| 152 | `ec.generate.gradientramp` | Gradient Ramp | 7 | Yes | Yes | Visual |
| 153 | `ec.generate.grid` | Grid | 9 | Yes | Yes | Visual |
| 154 | `ec.generate.lensflare` | Lens Flare | 4 | Yes | Yes | Visual |
| 155 | `ec.generate.cclightrays` | Light Rays | 6 | Yes | Yes | Visual |
| 156 | `ec.generate.cclightsweep` | Light Sweep | 8 | Yes | Yes | Visual |
| 157 | `ec.generate.ccgluegun` | Paint Beads | 6 | Yes | Yes | Visual |
| 158 | `ec.generate.paintbucket` | Paint Bucket | 6 | Yes | Yes | Visual |
| 159 | `ec.generate.cclightburst` | Radial Light Burst | 5 | Yes | Yes | Visual |
| 160 | `ec.generate.radiowaves` | Radio Waves | 9 | Yes | Yes | Visual |
| 161 | `ec.generate.scribble` | Scribble | 9 | Yes | Yes | Visual |
| 162 | `ec.generate.stroke` | Stroke | 7 | Yes | Yes | Visual |
| 163 | `ec.generate.vegas` | Vegas | 8 | Yes | Yes | Visual |
| 164 | `ec.generate.ccthreads` | Woven Threads | 6 | Yes | Yes | Visual |
| 165 | `ec.generate.writeon` | Write-on | 7 | Yes | Yes | Visual |

### Immersive Video

Source: [`rust-engine/src/effects/cat_vr.rs`](../rust-engine/src/effects/cat_vr.rs) — **12 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 166 | `ec.vr.blur` | VR Blur | 4 | Yes | Yes | Visual |
| 167 | `ec.vr.chromaticaberrations` | VR Chromatic Aberrations | 5 | Yes | Yes | Visual |
| 168 | `ec.vr.colorgradients` | VR Color Gradients | 5 | Yes | Yes | Visual |
| 169 | `ec.vr.converter` | VR Converter | 5 | Yes | Yes | Visual |
| 170 | `ec.vr.denoise` | VR De-Noise | 3 | Yes | Yes | Visual |
| 171 | `ec.vr.digitalglitch` | VR Digital Glitch | 5 | Yes | Yes | Visual |
| 172 | `ec.vr.fractalnoise` | VR Fractal Noise | 6 | Yes | Yes | Visual |
| 173 | `ec.vr.glow` | VR Glow | 5 | Yes | Yes | Visual |
| 174 | `ec.vr.planetosphere` | VR Plane to Sphere | 5 | Yes | Yes | Visual |
| 175 | `ec.vr.rotatesphere` | VR Rotate Sphere | 4 | Yes | Yes | Visual |
| 176 | `ec.vr.sharpen` | VR Sharpen | 2 | Yes | Yes | Visual |
| 177 | `ec.vr.spheretoplane` | VR Sphere to Plane | 4 | Yes | Yes | Visual |

### Keying

Source: [`rust-engine/src/effects/cat_keying.rs`](../rust-engine/src/effects/cat_keying.rs) — **12 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 178 | `ec.key.advancedspill` | Advanced Spill Suppressor | 8 | Yes | Yes | Visual |
| 179 | `ec.key.colordifference` | Color Difference Key | 10 | Yes | Yes | Visual |
| 180 | `ec.key.colorrange` | Color Range | 8 | Yes | Yes | Visual |
| 181 | `ec.key.differencematte` | Difference Matte | 6 | Yes | Yes | Visual |
| 182 | `ec.key.extract` | Extract | 6 | Yes | Yes | Visual |
| 183 | `ec.key.innerouter` | Inner/Outer Key | 9 | Yes | Yes | Visual |
| 184 | `ec.key.keycleaner` | Key Cleaner | 4 | Yes | Yes | Visual |
| 185 | `ec.key.ccsimplewireremoval` | Line Removal | 7 | Yes | Yes | Visual |
| 186 | `ec.key.linearcolor` | Linear Color Key | 6 | Yes | Yes | Visual |
| 187 | `ec.keying.keylight` | Screen Color Key | 15 | Yes | Yes | Visual |
| 188 | `ec.key.screen` | Screen Key | 9 | Yes | Yes | Visual |
| 189 | `ec.key.unmult` | Unmult | 6 | Yes | Yes | Visual |

### Matte

Source: [`rust-engine/src/effects/cat_matte.rs`](../rust-engine/src/effects/cat_matte.rs) — **7 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 190 | `ec.matte.mattechoker` | Matte Choker | 7 | Yes | Yes | Visual |
| 191 | `ec.matte.objectmatte` | Object Matte | 9 | No | Yes | Visual |
| 192 | `ec.matte.refinehard` | Refine Hard Matte | 9 | Yes | Yes | Visual |
| 193 | `ec.matte.refinesoft` | Refine Soft Matte | 10 | Yes | Yes | Visual |
| 194 | `ec.matte.rotobrush` | Roto Brush & Refine Edge | 11 | No | Yes | Visual |
| 195 | `ec.matte.simplechoker` | Simple Choker | 2 | Yes | Yes | Visual |
| 196 | `ec.obsolete.mochashape` | Tracked Shape Matte | 6 | No | Yes | Visual |

### Noise & Grain

Source: [`rust-engine/src/effects/cat_noise.rs`](../rust-engine/src/effects/cat_noise.rs) — **13 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 197 | `ec.noise.addgrain` | Add Grain | 7 | Yes | Yes | Visual |
| 198 | `ec.noise.curlnoise` | Curl Noise | 7 | Yes | Yes | Visual |
| 199 | `ec.noise.dustscratches` | Dust & Scratches | 3 | Yes | Yes | Visual |
| 200 | `ec.noise.fractal` | Fractal Noise | 12 | Yes | Yes | Visual |
| 201 | `ec.noise.matchgrain` | Match Grain | 4 | No | Yes | Visual |
| 202 | `ec.noise.median` | Median | 2 | Yes | Yes | Visual |
| 203 | `ec.noise.medianlegacy` | Median (Legacy) | 2 | Yes | Yes | Visual |
| 204 | `ec.noise.noise` | Noise | 3 | Yes | Yes | Visual |
| 205 | `ec.noise.noisealpha` | Noise Alpha | 4 | Yes | Yes | Visual |
| 206 | `ec.noise.noisehls` | Noise HLS | 6 | Yes | Yes | Visual |
| 207 | `ec.noise.noisehlsauto` | Noise HLS Auto | 6 | Yes | Yes | Visual |
| 208 | `ec.noise.removegrain` | Remove Grain | 4 | Yes | Yes | Visual |
| 209 | `ec.noise.turbulent` | Turbulent Noise | 12 | Yes | Yes | Visual |

### Obsolete

Source: [`rust-engine/src/effects/cat_obsolete.rs`](../rust-engine/src/effects/cat_obsolete.rs) — **9 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 210 | `ec.obsolete.basic3d` | Basic 3D | 5 | Yes | Yes | Visual |
| 211 | `ec.obsolete.basictext` | Basic Text | 6 | Yes | Yes | Visual |
| 212 | `ec.key.colorkey` | Color Key | 4 | Yes | Yes | Visual |
| 213 | `ec.obsolete.gaussianlegacy` | Gaussian Blur (Legacy) | 2 | Yes | Yes | Visual |
| 214 | `ec.obsolete.lightning` | Lightning | 10 | Yes | Yes | Visual |
| 215 | `ec.key.luma` | Luma Key | 5 | Yes | Yes | Visual |
| 216 | `ec.obsolete.pathtext` | Path Text | 8 | Yes | Yes | Visual |
| 217 | `ec.blur.reduceflicker` | Reduce Interlace Flicker | 1 | Yes | Yes | Visual |
| 218 | `ec.key.spill` | Spill Suppressor | 3 | Yes | Yes | Visual |

### Paint

Source: [`rust-engine/src/effects/cat_paint.rs`](../rust-engine/src/effects/cat_paint.rs) — **1 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 219 | `ec.paint.paint` | Paint | 11 | No | Yes | Visual |

### Perspective

Source: [`rust-engine/src/effects/cat_perspective.rs`](../rust-engine/src/effects/cat_perspective.rs) — **10 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 220 | `ec.perspective.cameratracker` | 3D Camera Tracker | 4 | No | Yes | Visual |
| 221 | `ec.perspective.3dglasses` | 3D Glasses | 6 | Yes | Yes | Visual |
| 222 | `ec.perspective.bevelalpha` | Bevel Alpha | 4 | Yes | Yes | Visual |
| 223 | `ec.perspective.beveledges` | Bevel Edges | 4 | Yes | Yes | Visual |
| 224 | `ec.perspective.cccylinder` | Cylinder Wrap | 12 | Yes | Yes | Visual |
| 225 | `ec.perspective.dropshadow` | Drop Shadow | 6 | Yes | Yes | Visual |
| 226 | `ec.perspective.ccenvironment` | Environment Map | 5 | Yes | Yes | Visual |
| 227 | `ec.perspective.radialshadow` | Radial Shadow | 6 | Yes | Yes | Visual |
| 228 | `ec.perspective.ccsphere` | Sphere Wrap | 14 | Yes | Yes | Visual |
| 229 | `ec.perspective.ccspotlight` | Surface Spotlight | 8 | Yes | Yes | Visual |

### Simulation

Source: [`rust-engine/src/effects/cat_sim.rs`](../rust-engine/src/effects/cat_sim.rs) — **18 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 230 | `ec.sim.ccballaction` | Ball Grid | 7 | Yes | Yes | Visual |
| 231 | `ec.sim.ccbubbles` | Bubbles | 7 | Yes | Yes | Visual |
| 232 | `ec.sim.carddance` | Card Dance | 6 | Yes | Yes | Visual |
| 233 | `ec.sim.caustics` | Caustics | 8 | Yes | Yes | Visual |
| 234 | `ec.sim.foam` | Foam | 6 | Yes | Yes | Visual |
| 235 | `ec.sim.ccmrmercury` | Liquid Particles | 8 | Yes | Yes | Visual |
| 236 | `ec.sim.ccparticlesystems2` | Particle Emitter 2D | 13 | Yes | Yes | Visual |
| 237 | `ec.sim.ccparticleworld` | Particle Emitter 3D | 22 | Yes | Yes | Visual |
| 238 | `ec.sim.particleplayground` | Particle Playground | 9 | Yes | Yes | Visual |
| 239 | `ec.sim.ccscatterize` | Pixel Scatter | 4 | Yes | Yes | Visual |
| 240 | `ec.sim.ccpixelpolly` | Pixel Shatter | 7 | Yes | Yes | Visual |
| 241 | `ec.sim.ccrainfall` | Rainfall | 8 | Yes | Yes | Visual |
| 242 | `ec.sim.shatter` | Shatter | 8 | Yes | Yes | Visual |
| 243 | `ec.sim.ccsnowfall` | Snowfall | 8 | Yes | Yes | Visual |
| 244 | `ec.sim.ccstarburst` | Starfield | 7 | Yes | Yes | Visual |
| 245 | `ec.sim.cchair` | Surface Fibers | 6 | Yes | Yes | Visual |
| 246 | `ec.sim.ccdrizzle` | Water Ripples | 6 | Yes | Yes | Visual |
| 247 | `ec.sim.waveworld` | Wave World | 7 | Yes | Yes | Visual |

### Stylize

Source: [`rust-engine/src/effects/cat_stylize.rs`](../rust-engine/src/effects/cat_stylize.rs) — **25 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 248 | `ec.stylize.ccblockload` | Block Reveal | 4 | Yes | Yes | Visual |
| 249 | `ec.stylize.brushstrokes` | Brush Strokes | 6 | Yes | Yes | Visual |
| 250 | `ec.stylize.cartoon` | Cartoon | 7 | Yes | Yes | Visual |
| 251 | `ec.stylize.ccthreshold` | Channel Threshold | 4 | Yes | Yes | Visual |
| 252 | `ec.stylize.coloremboss` | Color Emboss | 4 | Yes | Yes | Visual |
| 253 | `ec.stylize.ccrepetile` | Edge Tile Repeat | 6 | Yes | Yes | Visual |
| 254 | `ec.stylize.emboss` | Emboss | 4 | Yes | Yes | Visual |
| 255 | `ec.stylize.ccburnfilm` | Film Burn | 3 | Yes | Yes | Visual |
| 256 | `ec.stylize.findedges` | Find Edges | 2 | Yes | Yes | Visual |
| 257 | `ec.stylize.ccglass` | Glass Relief | 8 | Yes | Yes | Visual |
| 258 | `ec.stylize.glow` | Glow | 9 | Yes | Yes | Visual |
| 259 | `ec.stylize.cchextile` | Hexagonal Tiles | 5 | Yes | Yes | Visual |
| 260 | `ec.stylize.cckaleida` | Kaleidoscope | 5 | Yes | Yes | Visual |
| 261 | `ec.stylize.mosaic` | Mosaic | 3 | Yes | Yes | Visual |
| 262 | `ec.stylize.motiontile` | Motion Tile | 8 | Yes | Yes | Visual |
| 263 | `ec.stylize.ccmrsmoothie` | Palette Map | 6 | Yes | Yes | Visual |
| 264 | `ec.stylize.ccplastic` | Plastic Shading | 8 | Yes | Yes | Visual |
| 265 | `ec.stylize.posterize` | Posterize | 1 | Yes | Yes | Visual |
| 266 | `ec.stylize.ccthresholdrgb` | RGB Threshold | 5 | Yes | Yes | Visual |
| 267 | `ec.stylize.roughenedges` | Roughen Edges | 6 | Yes | Yes | Visual |
| 268 | `ec.stylize.scatter` | Scatter | 3 | Yes | Yes | Visual |
| 269 | `ec.stylize.strobe` | Strobe Light | 7 | Yes | Yes | Visual |
| 270 | `ec.stylize.texturize` | Texturize | 4 | Yes | Yes | Visual |
| 271 | `ec.stylize.threshold` | Threshold | 1 | Yes | Yes | Visual |
| 272 | `ec.stylize.ccvignette` | Vignette | 4 | Yes | Yes | Visual |

### Text

Source: [`rust-engine/src/effects/cat_text.rs`](../rust-engine/src/effects/cat_text.rs) — **2 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 273 | `ec.text.numbers` | Numbers | 14 | Yes | Yes | Visual |
| 274 | `ec.text.timecode` | Timecode | 12 | Yes | Yes | Visual |

### Time

Source: [`rust-engine/src/effects/cat_time.rs`](../rust-engine/src/effects/cat_time.rs) — **8 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 275 | `ec.time.echo` | Echo | 5 | Yes | Yes | Visual |
| 276 | `ec.time.pixelmotionblur` | Pixel Motion Blur | 4 | Yes | Yes | Visual |
| 277 | `ec.time.posterizetime` | Posterize Time | 1 | Yes | Yes | Visual |
| 278 | `ec.time.ccwidetime` | Temporal Blend | 3 | Yes | Yes | Visual |
| 279 | `ec.time.ccforcemotionblur` | Temporal Motion Blur | 5 | Yes | Yes | Visual |
| 280 | `ec.time.timedifference` | Time Difference | 5 | Yes | Yes | Visual |
| 281 | `ec.time.timedisplacement` | Time Displacement | 4 | Yes | Yes | Visual |
| 282 | `ec.time.timewarp` | Timewarp | 9 | Yes | Yes | Visual |

### Transition

Source: [`rust-engine/src/effects/cat_transition.rs`](../rust-engine/src/effects/cat_transition.rs) — **17 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 283 | `ec.transition.blockdissolve` | Block Dissolve | 5 | Yes | Yes | Visual |
| 284 | `ec.transition.cardwipe` | Card Wipe | 7 | Yes | Yes | Visual |
| 285 | `ec.transition.ccglasswipe` | Glass Wipe | 5 | Yes | Yes | Visual |
| 286 | `ec.transition.gradientwipe` | Gradient Wipe | 5 | Yes | Yes | Visual |
| 287 | `ec.transition.ccgridwipe` | Grid Wipe | 5 | Yes | Yes | Visual |
| 288 | `ec.transition.iriswipe` | Iris Wipe | 7 | Yes | Yes | Visual |
| 289 | `ec.transition.cclightwipe` | Light Wipe | 6 | Yes | Yes | Visual |
| 290 | `ec.transition.cclinesweep` | Line Sweep | 5 | Yes | Yes | Visual |
| 291 | `ec.transition.linearwipe` | Linear Wipe | 3 | Yes | Yes | Visual |
| 292 | `ec.transition.ccimagewipe` | Luminance Image Wipe | 4 | Yes | Yes | Visual |
| 293 | `ec.transition.ccradialscalewipe` | Radial Scale Wipe | 3 | Yes | Yes | Visual |
| 294 | `ec.transition.radialwipe` | Radial Wipe | 5 | Yes | Yes | Visual |
| 295 | `ec.transition.ccscalewipe` | Scale Wipe | 3 | Yes | Yes | Visual |
| 296 | `ec.transition.ccjaws` | Serrated Wipe | 6 | Yes | Yes | Visual |
| 297 | `ec.transition.cctwister` | Twist Wipe | 4 | Yes | Yes | Visual |
| 298 | `ec.transition.venetian` | Venetian Blinds | 4 | Yes | Yes | Visual |
| 299 | `ec.transition.ccwarpomatic` | Warp Dissolve | 5 | Yes | Yes | Visual |

### Utility

Source: [`rust-engine/src/effects/cat_utility.rs`](../rust-engine/src/effects/cat_utility.rs) — **9 effects**

| # | Effect ID | Name | Params | GPU Flag | 32-bpc | Type |
| ---: | --- | --- | ---: | :---: | :---: | --- |
| 300 | `ec.utility.applylut` | Apply Color LUT | 3 | Yes | Yes | Visual |
| 301 | `ec.utility.cineon` | Cineon Converter | 7 | Yes | Yes | Visual |
| 302 | `ec.utility.colorprofileconverter` | Color Profile Converter | 7 | Yes | Yes | Visual |
| 303 | `ec.utility.facemeasurements` | Face Measurements | 5 | No | Yes | Visual |
| 304 | `ec.utility.facetrackpoints` | Face Track Points | 5 | No | Yes | Visual |
| 305 | `ec.utility.growbounds` | Grow Bounds | 1 | Yes | Yes | Visual |
| 306 | `ec.utility.hdrcompander` | HDR Compander | 3 | Yes | Yes | Visual |
| 307 | `ec.utility.hdrcompression` | HDR Highlight Compression | 2 | Yes | Yes | Visual |
| 308 | `ec.utility.ccoverbrights` | Out-of-Range Display | 2 | Yes | Yes | Visual |

---

## Built-in Animation Presets (84 Presets)

Source: [`rust-engine/src/effects/presets.rs`](../rust-engine/src/effects/presets.rs) — each preset bundles effect chains, parameter defaults, expressions, and/or keyframe templates.

| Category | Presets |
| --- | ---: |
| Text Animators | 12 |
| Transitions | 18 |
| Backgrounds | 16 |
| Behaviors | 14 |
| Color Looks | 10 |
| Particle Bursts | 8 |
| Image Utilities | 6 |
| **Total** | **84** |

### Text Animators (12)

| # | Preset ID | Name | Description |
| ---: | --- | --- | --- |
| 1 | `preset.text.fade_up_words` | Fade Up Words | Smoothly fades and rises each word into place with Easy Ease timing. |
| 2 | `preset.text.typewriter` | Typewriter Reveal | Crisp per-character typewriter reveal driven by linear wipe sweep. |
| 3 | `preset.text.cinematic_tracking_in` | Cinematic Tracking In | Wide letter-spaced title gently contracts with subtle HDR bloom. |
| 4 | `preset.text.kinetic_pop` | Kinetic Overshoot Pop | Snappy motion-graphics scale pop with spring overshoot expression. |
| 5 | `preset.text.neon_flicker_in` | Neon Flicker Sign | Electric neon sign ignition with HDR dual-radius cyan/magenta glow. |
| 6 | `preset.text.glitch_decode` | Cyberpunk Glitch Decode | Chromatic digital glitch burst settling into crisp typography. |
| 7 | `preset.text.blur_by_word` | Focus Pull Title | Cinematic optical rack-focus reveal from soft bokeh blur to razor sharp. |
| 8 | `preset.text.light_sweep_shine` | Metallic Light Sweep Title | Specular diagonal light sweep gliding across metallic hero typography. |
| 9 | `preset.text.drop_shadow_float` | Floating Drop Shadow Title | Elevates title with soft depth shadow and subtle floating hover. |
| 10 | `preset.text.echo_trails` | Kinetic Echo Trails | Multi-frame decayed echo ghosting for high-energy motion titles. |
| 11 | `preset.text.scribble_handdrawn` | Hand-Drawn Scribble Title | Animated sketchy marker fill with boiling edge roughness. |
| 12 | `preset.text.lower_third_slide` | Broadcast Lower Third Slide | Clean broadcast wipe-in lower third with crisp edge mask. |

### Transitions (18)

| # | Preset ID | Name | Description |
| ---: | --- | --- | --- |
| 13 | `preset.trans.linear_wipe_soft` | Soft Linear Wipe | Smooth diagonal linear wipe with 90px feathered edge. |
| 14 | `preset.trans.clock_wipe` | Clock Radial Wipe | 360-degree clockwise radial sweep with soft feathering. |
| 15 | `preset.trans.venetian_horizontal` | Venetian Blinds Horizontal | Classic broadcast slatted blinds dissolve. |
| 16 | `preset.trans.block_dissolve_digital` | Digital Block Dissolve | Pixelated random square block dissolve out. |
| 17 | `preset.trans.card_flip_wave` | 3D Card Wipe Wave | Matrix of 3D cards flipping sequentially across the frame. |
| 18 | `preset.trans.iris_hex_out` | Hexagonal Iris Wipe | 6-sided cinema iris aperture transition. |
| 19 | `preset.trans.glass_refract_wipe` | Refractive Glass Wipe | Prismatic glass refraction wave sweeping across the shot. |
| 20 | `preset.trans.light_burn_wipe` | HDR Light Wipe | Glowing HDR light edge dissolving the scene from the center. |
| 21 | `preset.trans.grid_shutter` | Grid Shutter Wipe | Synchronized square grid apertures closing across frame. |
| 22 | `preset.trans.luma_dissolve` | Luminance Gradient Wipe | Organic matte wipe driven by scene luminance values. |
| 23 | `preset.trans.line_sweep_tech` | Tech Scanline Sweep | Staggered high-tech horizontal scanline wipe. |
| 24 | `preset.trans.radial_zoom_out` | Radial Scale Pull Wipe | Elastic radial stretch opening from frame center. |
| 25 | `preset.trans.scale_stretch_wipe` | Anamorphic Scale Wipe | Directional pixel-stretch wipe with dynamic smear. |
| 26 | `preset.trans.serrated_jaws` | Serrated Jaws Split | Zigzag toothed jaws opening horizontally across the layer. |
| 27 | `preset.trans.twist_ribbon` | 3D Ribbon Twist Wipe | Twisting ribbon page-turn flip transition. |
| 28 | `preset.trans.warp_liquid_dissolve` | Liquid Warp Dissolve | Sinusoidal fluid warp melting the shot away. |
| 29 | `preset.trans.film_burn_out` | 35mm Celluloid Film Burn | Glowing amber-orange celluloid burn consuming the frame. |
| 30 | `preset.trans.pixel_shatter_out` | Explosive Pixel Shatter | Shatters the frame into spinning 3D polygon tiles. |

### Backgrounds (16)

| # | Preset ID | Name | Description |
| ---: | --- | --- | --- |
| 31 | `preset.bg.aurora_fourcolor` | Aurora 4-Color Silk | Lush teal, violet, magenta, and gold 4-color gradient canvas. |
| 32 | `preset.bg.deep_space_nebula` | Deep Space Nebula | Turbulent cosmic clouds mapped to a rich indigo-magenta palette plus starfield. |
| 33 | `preset.bg.ocean_caustics` | Sunlit Ocean Caustics | Animated refracted underwater caustic light webs. |
| 34 | `preset.bg.mandelbrot_electric` | Electric Mandelbrot Fractal | Double-precision deep fractal canvas with cycling electric palette. |
| 35 | `preset.bg.julia_ocean` | Bioluminescent Julia Set | Hypnotic swirling Julia set fractal in deep ocean hues. |
| 36 | `preset.bg.voronoi_crystals` | Crystalline Voronoi Mesh | Animated Worley cellular crystal ridges with HDR glow. |
| 37 | `preset.bg.curl_smoke` | Fluid Curl Smoke | Divergence-free curl noise fluid filaments. |
| 38 | `preset.bg.cyber_grid` | Synthwave Cyber Grid | Glowing retro-futuristic neon grid over midnight gradient. |
| 39 | `preset.bg.radio_sonar` | Pulsing Sonar Waves | Concentric glowing radar rings expanding from center. |
| 40 | `preset.bg.plasma_storm` | Electric Plasma Arc | Crackling high-voltage lightning bolts with HDR blue aura. |
| 41 | `preset.bg.warp_starfield` | Hyperspace Starfield | Fast 3D warp-speed starfield over deep black void. |
| 42 | `preset.bg.studio_sweep` | Soft Studio Radial Backdrop | Clean commercial studio vignette gradient backdrop. |
| 43 | `preset.bg.checker_matte` | Technical Checkerboard | Clean geometric checkerboard alignment background. |
| 44 | `preset.bg.kaleidoscope_bloom` | Mandala Kaleidoscope | 12-fold mirrored fractal mandala with luminous palette. |
| 45 | `preset.bg.woven_fabric` | Woven Carbon Fiber | Interlaced metallic warp-and-weft textured surface. |
| 46 | `preset.bg.audio_visualizer` | Dual Audio Spectrum Stage | Reactive HDR spectrum bars + glowing waveform stage. |

### Behaviors (14)

| # | Preset ID | Name | Description |
| ---: | --- | --- | --- |
| 47 | `preset.beh.wiggle_position` | Wiggle - Position | Organic handheld camera shake via wiggle(2, 24) expression. |
| 48 | `preset.beh.wiggle_rotation` | Wiggle - Rotation | Subtle organic rotational sway via wiggle(1.5, 8). |
| 49 | `preset.beh.wiggle_scale` | Wiggle - Gelatin Scale | Elastic pulsating scale via wiggle(3, 12). |
| 50 | `preset.beh.continuous_spin` | Autoscroll - Continuous Spin | Constant 45 deg/sec clockwise rotation. |
| 51 | `preset.beh.pendulum_swing` | Pendulum Swing | Harmonic sinusoidal pendulum sway. |
| 52 | `preset.beh.breathing_pulse` | Breathing Scale Pulse | Gentle meditative scale breathing cycle. |
| 53 | `preset.beh.floating_bob` | Zero-G Hover Float | Weightless vertical floating motion. |
| 54 | `preset.beh.orbit_circle` | Circular Orbit | Smooth circular orbital path around anchor. |
| 55 | `preset.beh.fade_in_out_frames` | Fade In + Out (Frames) | Automatic 0.5s fade in at layer start and 0.5s fade out at end. |
| 56 | `preset.beh.opacity_flash` | Beacon Opacity Flash | Rhythmic smooth beacon pulse on opacity. |
| 57 | `preset.beh.stop_motion_12fps` | Stop-Motion 12 FPS | Quantizes temporal cadence to tactile 12fps animation. |
| 58 | `preset.beh.shutter_motion_blur` | Cinematic 180° Motion Blur | Optical-flow pixel motion blur with 180-degree shutter. |
| 59 | `preset.beh.tile_scroll_loop` | Seamless Tile Scroll | Endless mirrored motion-tile conveyor backdrop. |
| 60 | `preset.beh.slow_mo_timewarp` | Smooth 50% Optical Slow-Mo | Pixel-motion optical-flow retiming at half speed. |

### Color Looks (10)

| # | Preset ID | Name | Description |
| ---: | --- | --- | --- |
| 61 | `preset.look.teal_orange_blockbuster` | Teal & Orange Blockbuster | Modern theatrical teal-shadow / warm-highlight grade + subtle vignette. |
| 62 | `preset.look.kodak_2383_cinema` | Kodak 2383 35mm Print | Classic 2383 film print LUT with subtle organic 35mm grain. |
| 63 | `preset.look.fuji_eterna_soft` | Fuji Eterna Soft Cinema | Pastel low-contrast Japanese cinema film emulation. |
| 64 | `preset.look.bleach_bypass_gritty` | Gritty Bleach Bypass | Desaturated high-contrast thriller look with crisp grain. |
| 65 | `preset.look.film_noir` | Classic Film Noir | Dramatic high-contrast monochrome with deep lens vignette. |
| 66 | `preset.look.golden_hour_bloom` | Golden Hour Dream Bloom | Warm amber sunlight LUT with dreamy highlight halation. |
| 67 | `preset.look.cyberpunk_neon` | Cyberpunk Neon Night | Magenta/cyan split grade with strong HDR specular glow. |
| 68 | `preset.look.aces_hdr_master` | ACES Filmic HDR Tone Map | Academy Color Encoding System filmic highlight rolloff. |
| 69 | `preset.look.cel_anime` | Anime Cel Shader | Quantized cel shading with crisp Sobel ink contours. |
| 70 | `preset.look.anamorphic_flare_grade` | Anamorphic Sci-Fi Flare | Horizontal blue anamorphic streak flare + ACES tone map. |

### Particle Bursts (8)

| # | Preset ID | Name | Description |
| ---: | --- | --- | --- |
| 71 | `preset.vfx.golden_sparks_3d` | 3D Golden Sparks Burst | Bouncing HDR golden sparks emitted in 3D perspective with floor collision. |
| 72 | `preset.vfx.magic_vortex_3d` | Arcane Vortex Particles | Swirling violet-cyan 3D magic vortex particles. |
| 73 | `preset.vfx.storm_rain` | Cinematic Downpour Rain | Wind-driven multi-depth parallax rainfall overlay. |
| 74 | `preset.vfx.winter_snow` | Cozy Winter Snowfall | Soft drifting multi-depth bokeh snowflakes. |
| 75 | `preset.vfx.soap_bubbles` | Iridescent Floating Bubbles | Rising specular soap bubbles with Fresnel rainbow sheen. |
| 76 | `preset.vfx.liquid_chrome` | Liquid Chrome Mercury | Refractive metaball mercury droplets with specular highlights. |
| 77 | `preset.vfx.raindrop_ripples` | Pond Raindrop Ripples | Concentric refractive water ripples with specular crest highlights. |
| 78 | `preset.vfx.god_rays_burst` | Volumetric God Rays | Radiating light burst beams streaming from bright layer regions. |

### Image Utilities (6)

| # | Preset ID | Name | Description |
| ---: | --- | --- | --- |
| 79 | `preset.util.burnin_timecode` | SMPTE Burn-In Timecode | Broadcast lower-center SMPTE timecode overlay with translucent box. |
| 80 | `preset.util.hdr_overbright_zebra` | HDR Overbright Zebra Scope | Highlights super-white (>1.0) and negative (<0.0) float values with animated zebras. |
| 81 | `preset.util.cineon_log_to_lin` | Cineon Log to Linear | Standard 10-bit Kodak Cineon Log-to-Linear conversion (95/685). |
| 82 | `preset.util.denoise_cleanplate` | Clean Plate Denoiser | Edge-preserving bilateral noise reduction + dust/scratches cleanup. |
| 83 | `preset.util.anaglyph_3d` | Red-Cyan 3D Anaglyph | Stereoscopic red/cyan anaglyph glasses view. |
| 84 | `preset.util.planet_globe_3d` | 3D Spinning Globe Sphere | Wraps layer around an illuminated 3D sphere with continuous Y rotation. |
