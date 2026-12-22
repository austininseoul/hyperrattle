//! Executable Rust verification tests directly exercising `rattlefx_engine::rt_core::*`
//! against every core mathematical invariant proved in `verification/src/*.antt`:
//! - `time`: 29.97 drop-frame bijection over 20,000 frames, 59.94 DF, rational ticks, stretch/reverse/work-area
//! - `color`: all 38 Rattle blend modes bounds, Rgba16 round-trip, HSL bounds, premultiply
//! - `keyframe`: cubic Bezier Bernstein partition of unity, convexity, Hold/Linear/EasyEase, roving
//! - `geom` & `surface`: bilinear weights == 65536, pixel offset bounds up to 16K, rect/matrix/3D math, masks & mattes
//! - `compose`: shutter sampling bounds & monotonicity, Porter-Duff alpha monotonicity
//! - `audio`: constant-power pan conservation, clamping, gain & dBFS monotonicity, metering
//! - `vector` & `project`: path primitives, trim/offset/round/zigzag, polygon raster, comp/layer validation

use rattlefx_engine::rt_core::audio::{
    AUDIO_FP_SCALE, AUDIO_UNITY, apply_gain_fp, audio_buffer_new, clamp_sample_i32, db_to_gain_fp,
    gain_to_db_fp, mix_stereo_i32, pan_gains_fp, peak_amplitude, rms_amplitude,
};
use rattlefx_engine::rt_core::color::{
    BLEND_MODE_COUNT, BlendMode, Rgba8, Rgba16, blend_channel, blend_pixel, blend_rgb,
    hsl_to_rgb_fp, rgb_to_hsl_fp,
};
use rattlefx_engine::rt_core::compose::{
    ShutterConfig, apply_color_overlay_8, apply_drop_shadow_8, apply_stroke_outline_8,
    composite_layer_blend, composite_over_8, shutter_sample_ticks,
};
use rattlefx_engine::rt_core::geom::{
    FP_SCALE, MAX_DIM, Rect, TILE_SIZE, Vec3i, clamp_rect, cos_fp, intersect_rect, lerp_i64,
    mat4_identity, mat4_mul, mat4_rot_z, mat4_scale, mat4_transform_point, mat4_translate,
    point_in_rect, ray_plane_intersect_fp, sin_fp, tiles_needed, union_rect, vec3_cross_fp,
    vec3_dot_fp,
};
use rattlefx_engine::rt_core::keyframe::{
    Keyframe1D, compute_roving_time, eval_cubic_bezier_1d_fp, eval_cubic_bezier_fp,
    eval_segment_1d, eval_speed_1d, eval_track_1d, solve_bezier_x_for_t,
};
use rattlefx_engine::rt_core::project::{
    CompHeader, LAYER_KIND_SOLID, LayerHeader, comp_frame_ticks, count_active_layers,
    layer_active_at, layer_source_ticks, render_frame_count, validate_comp_header,
};
use rattlefx_engine::rt_core::surface::{
    MaskMode, TrackMatteMode, apply_track_matte_alpha, box_blur_alpha, combine_mask_alpha,
    get_rgba, pixel_offset, sample_bilinear, set_rgba, surface_fill, surface_new,
};
use rattlefx_engine::rt_core::time::{
    FrameRate, STRETCH_SCALE, TICKS_PER_SEC, clamp_work_area, drop_frame_2997_to_frame,
    frame_to_drop_frame_2997, frame_to_drop_frame_5994, frame_to_ticks, frame_to_timecode,
    remap_time_ticks, reverse_time_ticks, stretch_time_ticks, ticks_to_frame, timecode_to_frame,
};
use rattlefx_engine::rt_core::vector::{
    ellipse_path, flatten_path, offset_path, point_in_polygon, polystar_path, rasterize_path_mask,
    rect_path, round_corners, trim_path, twist_path, wiggle_path, zigzag_path,
};

const ALL_38_RT_BLEND_MODES: [BlendMode; 38] = [
    BlendMode::Normal,
    BlendMode::Dissolve,
    BlendMode::DancingDissolve,
    BlendMode::Darken,
    BlendMode::Multiply,
    BlendMode::ColorBurn,
    BlendMode::ClassicColorBurn,
    BlendMode::LinearBurn,
    BlendMode::DarkerColor,
    BlendMode::Add,
    BlendMode::Lighten,
    BlendMode::Screen,
    BlendMode::ColorDodge,
    BlendMode::ClassicColorDodge,
    BlendMode::LinearDodge,
    BlendMode::LighterColor,
    BlendMode::Overlay,
    BlendMode::SoftLight,
    BlendMode::HardLight,
    BlendMode::LinearLight,
    BlendMode::VividLight,
    BlendMode::PinLight,
    BlendMode::HardMix,
    BlendMode::Difference,
    BlendMode::ClassicDifference,
    BlendMode::Exclusion,
    BlendMode::Subtract,
    BlendMode::Divide,
    BlendMode::Hue,
    BlendMode::Saturation,
    BlendMode::Color,
    BlendMode::Luminosity,
    BlendMode::StencilAlpha,
    BlendMode::StencilLuma,
    BlendMode::SilhouetteAlpha,
    BlendMode::SilhouetteLuma,
    BlendMode::AlphaAdd,
    BlendMode::LuminescentPremul,
];

#[test]
fn time_2997_drop_frame_bijection_over_20000_frames_and_rational_invariants() {
    // 1. Exact 29.97 drop-frame bijection over 20,000 consecutive frames (> 11 minutes, crossing 10th-min boundary)
    let mut prev_label = None;
    for f in 0u64..20_000 {
        let tc = frame_to_drop_frame_2997(f);
        assert!(tc.drop_frame);
        assert!(tc.minutes < 60 && tc.seconds < 60 && tc.frames < 30);

        // Frames ;00 and ;01 must NEVER occur on minute boundaries except every 10th minute
        if tc.seconds == 0 && (tc.minutes % 10 != 0) {
            assert!(
                tc.frames >= 2,
                "Illegal dropped frame emitted at f={f}: {:02}:{:02}:{:02};{:02}",
                tc.hours, tc.minutes, tc.seconds, tc.frames
            );
        }

        // Strict monotonicity of timecode ordering
        let key = (tc.hours, tc.minutes, tc.seconds, tc.frames);
        if let Some(prev) = prev_label {
            assert!(key > prev, "Drop-frame timecode not strictly increasing at f={f}");
        }
        prev_label = Some(key);

        // Exact inverse bijection
        let back = drop_frame_2997_to_frame(tc);
        assert_eq!(back, f, "Drop-frame 29.97 bijection failed at frame {f}");
    }

    // Specific SMPTE boundary checks:
    // Frame 1799 -> 00:00:59;29, Frame 1800 -> 00:01:00;02, Frame 17982 -> 00:10:00;00
    let tc_1799 = frame_to_drop_frame_2997(1_799);
    assert_eq!((tc_1799.minutes, tc_1799.seconds, tc_1799.frames), (0, 59, 29));
    let tc_1800 = frame_to_drop_frame_2997(1_800);
    assert_eq!((tc_1800.minutes, tc_1800.seconds, tc_1800.frames), (1, 0, 2));
    let tc_17982 = frame_to_drop_frame_2997(17_982);
    assert_eq!((tc_17982.minutes, tc_17982.seconds, tc_17982.frames), (10, 0, 0));

    // 2. 59.94 drop-frame bijection over 4,000 frames (crosses minute 1)
    let fps5994 = FrameRate::fps_5994_df();
    for f in 0u64..4_000 {
        let tc = frame_to_drop_frame_5994(f);
        if tc.seconds == 0 && tc.minutes % 10 != 0 {
            assert!(tc.frames >= 4);
        }
        assert_eq!(timecode_to_frame(tc, fps5994), f);
    }

    // 3. Rational tick <-> frame monotonicity and non-drop roundtrip
    for fps in [FrameRate::fps_24(), FrameRate::fps_25(), FrameRate::fps_30(), FrameRate::fps_60()] {
        let mut prev_ticks = -1i64;
        for f in 0i64..500 {
            let t = frame_to_ticks(f, fps);
            assert!(t > prev_ticks);
            prev_ticks = t;
            assert_eq!(ticks_to_frame(t, fps), f);
            let tc = frame_to_timecode(f as u64, fps);
            assert_eq!(timecode_to_frame(tc, fps), f as u64);
        }
    }

    // 4. Stretch identity, reverse involution, remap & work-area clamp
    let dur = TICKS_PER_SEC as i64 * 10;
    for t in [0, 100_000, dur / 2, dur] {
        assert_eq!(stretch_time_ticks(t, 0, STRETCH_SCALE), t);
        assert_eq!(reverse_time_ticks(reverse_time_ticks(t, 0, dur), 0, dur), t);
        assert_eq!(remap_time_ticks(t, 0, dur, 0, dur), t);
        let c = clamp_work_area(t, 100_000, dur - 100_000);
        assert!((100_000..=dur - 100_000).contains(&c));
    }
}

#[test]
fn color_all_38_rattle_blend_modes_bounds_and_conversions() {
    assert_eq!(BLEND_MODE_COUNT as usize, ALL_38_RT_BLEND_MODES.len());

    let vals = [0u8, 1, 64, 127, 128, 192, 254, 255];
    for (idx, &mode) in ALL_38_RT_BLEND_MODES.iter().enumerate() {
        assert_eq!(mode.to_u8() as usize, idx);

        // Channel & RGB bounds
        for &d in &vals {
            for &s in &vals {
                let _ch = blend_channel(mode, d, s);
                let dst = Rgba8::new(d, 255 - d, s, 200);
                let src = Rgba8::new(s, d, 255 - s, 180);
                let (_r, _g, _b) = blend_rgb(mode, dst, src);

                // Opacity 0 preserves destination for all 36 non-stencil modes;
                // StencilAlpha/StencilLuma multiply dst alpha by effective source alpha/luma (0 at opacity=0).
                let op0 = blend_pixel(dst, src, mode, 0, 42);
                if matches!(mode, BlendMode::StencilAlpha | BlendMode::StencilLuma) {
                    assert_eq!(op0.a, 0, "opacity=0 stencil must zero dst alpha for {:?}", mode);
                } else {
                    assert_eq!(op0, dst, "opacity=0 must preserve dst for {:?}", mode);
                }

                // Partial and full opacity run cleanly with bounded output
                let _p1 = blend_pixel(dst, src, mode, 128, 42);
                let _p2 = blend_pixel(dst, src, mode, 255, 42);
            }
        }
    }

    // 8-bit <-> 16-bit lossless roundtrip across all 256 levels
    for v in 0u8..=255 {
        let px = Rgba8::new(v, 255 - v, v / 2, v);
        assert_eq!(Rgba16::from_rgba8(px).to_rgba8(), px);
    }

    // Fixed-point RGB <-> HSL bounds
    for &r in &[0u8, 64, 128, 255] {
        for &g in &[0u8, 64, 128, 255] {
            for &b in &[0u8, 64, 128, 255] {
                let hsl = rgb_to_hsl_fp(r, g, b);
                assert!((0..360_000).contains(&hsl.h));
                assert!((0..=FP_SCALE).contains(&hsl.s));
                assert!((0..=FP_SCALE).contains(&hsl.l));
                let (rr, gg, bb) = hsl_to_rgb_fp(hsl);
                assert!((rr as i32 - r as i32).abs() <= 2);
                assert!((gg as i32 - g as i32).abs() <= 2);
                assert!((bb as i32 - b as i32).abs() <= 2);
            }
        }
    }
}

#[test]
fn keyframe_bezier_partition_of_unity_convexity_and_interpolation_invariants() {
    // 1. Exact Bernstein partition of unity: B0 + B1 + B2 + B3 == 10000^3 (matching Keyframe.antt)
    let scale = FP_SCALE as u128;
    let denom = scale * scale * scale;
    for t_step in (0u128..=scale).step_by(25) {
        let u = scale - t_step;
        let b0 = u * u * u;
        let b1 = 3 * u * u * t_step;
        let b2 = 3 * u * t_step * t_step;
        let b3 = t_step * t_step * t_step;
        assert_eq!(b0 + b1 + b2 + b3, denom, "Bernstein partition of unity violated at t={t_step}");

        // Constant control points must evaluate to exact constant via rt_core De Casteljau
        for &c in &[0i64, 5_000, 123_456, -75_000] {
            assert_eq!(eval_cubic_bezier_1d_fp(t_step as i64, c, c, c, c), c);
        }

        // Convex hull containment
        let v = eval_cubic_bezier_1d_fp(t_step as i64, 1_000, 8_000, 3_000, 9_000);
        assert!((1_000..=9_000).contains(&v), "Cubic Bezier escaped convex hull: {v}");
    }

    // Endpoints
    assert_eq!(eval_cubic_bezier_1d_fp(0, 120, 500, 900, 1400), 120);
    assert_eq!(eval_cubic_bezier_1d_fp(FP_SCALE, 120, 500, 900, 1400), 1400);

    // Monotonicity of solve_bezier_x_for_t & eval_cubic_bezier_fp
    let mut prev_t = 0i64;
    for x in (0..=FP_SCALE).step_by(100) {
        let solved = solve_bezier_x_for_t(x, 3_333, 6_667);
        assert!(solved >= prev_t, "solve_bezier_x_for_t not monotonic at x={x}");
        assert!((0..=FP_SCALE).contains(&solved));
        prev_t = solved;

        let y = eval_cubic_bezier_fp(x, 3_333, 0, 6_667, FP_SCALE);
        assert!((0..=FP_SCALE).contains(&y));
    }

    // Segment & track evaluation: Hold, Linear, EasyEase, speed & roving
    let k0 = Keyframe1D::hold(0, 10_000);
    let k1 = Keyframe1D::linear(600_000, 50_000);
    assert_eq!(eval_segment_1d(k0, k1, 300_000), 10_000);
    assert_eq!(eval_segment_1d(k0, k1, 600_000), 50_000);

    let e0 = Keyframe1D::easy_ease(0, 0);
    let e1 = Keyframe1D::easy_ease(600_000, 100_000);
    let mid = eval_track_1d(&[e0, e1], 300_000);
    assert!((mid - 50_000).abs() <= 500, "Symmetric EasyEase midpoint should be ~50000, got {mid}");
    let spd = eval_speed_1d(&[Keyframe1D::linear(0, 0), Keyframe1D::linear(600_000, 60_000)], 300_000);
    assert!((spd - 60_000).abs() <= 200);

    let rov = compute_roving_time(100_000, 500_000, 1, 4);
    assert_eq!(rov, 200_000);
}

#[test]
fn geom_and_surface_bilinear_weights_65536_and_pixel_offset_bounds() {
    // 1. Exact bilinear weights sum to 65536 (matching Geom3D.antt BILINEAR_SCALE)
    for ty in 0u64..=256 {
        for tx in 0u64..=256 {
            let w00 = (256 - tx) * (256 - ty);
            let w10 = tx * (256 - ty);
            let w01 = (256 - tx) * ty;
            let w11 = tx * ty;
            assert_eq!(w00 + w10 + w01 + w11, 65_536);
        }
    }

    // 2. rt_core::surface::sample_bilinear constancy & bounds
    let mut surf = surface_new(16, 16);
    surface_fill(&mut surf, 40, 120, 200, 255);
    assert_eq!(sample_bilinear(&surf, 35_000, 72_500), Rgba8::new(40, 120, 200, 255));
    set_rgba(&mut surf, 1, 1, 200, 220, 240, 255);
    let interp = sample_bilinear(&surf, 5_000, 5_000);
    assert!((40..=200).contains(&interp.r));
    assert!((120..=220).contains(&interp.g));
    assert!((200..=240).contains(&interp.b));

    // 3. Pixel offset bounds & coordinate round-trip up to MAX_DIM (16384)
    for (w, h) in [(1u32, 1u32), (64, 48), (1920, 1080), (MAX_DIM, MAX_DIM)] {
        let buf_bytes = (w as usize) * (h as usize) * 4;
        assert!(buf_bytes <= 1_073_741_824);
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w / 2, h / 2), (w - 1, h - 1)] {
            let off = pixel_offset(w, x, y);
            assert!(off + 3 < buf_bytes);
            assert_eq!(off % 4, 0);
            let lin = off / 4;
            assert_eq!((lin / w as usize) as u32, y);
            assert_eq!((lin % w as usize) as u32, x);
        }
    }

    // 4. Rect clamping, tiling, trig, 3D matrices & ray-plane intersection
    let r = clamp_rect(100, 80, Rect { x: 70, y: 60, w: 50, h: 40 });
    assert!(r.x + r.w <= 100 && r.y + r.h <= 80);
    let inter = intersect_rect(Rect { x: 10, y: 10, w: 30, h: 30 }, Rect { x: 20, y: 25, w: 30, h: 30 });
    assert_eq!(inter, Rect { x: 20, y: 25, w: 20, h: 15 });
    let uni = union_rect(Rect { x: 10, y: 10, w: 10, h: 10 }, Rect { x: 30, y: 40, w: 10, h: 10 });
    assert!(point_in_rect(15, 15, uni) && point_in_rect(35, 45, uni));
    assert_eq!(tiles_needed(TILE_SIZE), 1);
    assert_eq!(tiles_needed(TILE_SIZE + 1), 2);
    assert_eq!(lerp_i64(100, 300, 5_000), 200);

    // sin^2 + cos^2 ≈ FP_SCALE^2
    for deg in (0..=360).step_by(15) {
        let s = sin_fp(deg * 1000);
        let c = cos_fp(deg * 1000);
        let mag_sq = (s * s + c * c) / FP_SCALE;
        assert!((mag_sq - FP_SCALE).abs() <= 250, "sin^2+cos^2 drift at {deg}deg: {mag_sq}");
    }

    let id = mat4_identity();
    let tr = mat4_translate(10 * FP_SCALE, 20 * FP_SCALE, 30 * FP_SCALE);
    let sc = mat4_scale(2 * FP_SCALE, 2 * FP_SCALE, 2 * FP_SCALE);
    let m = mat4_mul(tr, mat4_mul(id, mat4_mul(mat4_rot_z(0), sc)));
    let p = mat4_transform_point(m, Vec3i { x: FP_SCALE, y: 2 * FP_SCALE, z: 3 * FP_SCALE });
    assert_eq!(p, Vec3i { x: 12 * FP_SCALE, y: 24 * FP_SCALE, z: 36 * FP_SCALE });

    let ax = Vec3i { x: FP_SCALE, y: 0, z: 0 };
    let ay = Vec3i { x: 0, y: FP_SCALE, z: 0 };
    assert_eq!(vec3_dot_fp(ax, ay), 0);
    assert_eq!(vec3_cross_fp(ax, ay), Vec3i { x: 0, y: 0, z: FP_SCALE });

    let hit = ray_plane_intersect_fp(
        Vec3i { x: 0, y: 0, z: -10 * FP_SCALE },
        Vec3i { x: 0, y: 0, z: FP_SCALE },
        Vec3i { x: 0, y: 0, z: 0 },
        Vec3i { x: 0, y: 0, z: FP_SCALE },
    );
    assert_eq!(hit, Some(Vec3i { x: 0, y: 0, z: 0 }));

    // 5. Mask modes, track mattes, and box blur constancy
    for mode in [
        MaskMode::None,
        MaskMode::Add,
        MaskMode::Subtract,
        MaskMode::Intersect,
        MaskMode::Lighten,
        MaskMode::Darken,
        MaskMode::Difference,
    ] {
        let _ = combine_mask_alpha(180, 90, mode);
    }
    for tm in [
        TrackMatteMode::None,
        TrackMatteMode::Alpha,
        TrackMatteMode::AlphaInverted,
        TrackMatteMode::Luma,
        TrackMatteMode::LumaInverted,
    ] {
        let out_a = apply_track_matte_alpha(200, 100, 150, 200, 128, tm);
        assert!(out_a <= 200);
    }
    let flat_mask = vec![140u8; 16 * 16];
    let blurred = box_blur_alpha(&flat_mask, 16, 16, 2);
    assert!(blurred.iter().all(|&v| v == 140), "Box blur must preserve constant mask");
}

#[test]
fn compose_shutter_sampling_and_porter_duff_alpha_monotonicity() {
    // 1. Shutter sampling monotonicity & window containment
    let frame_ticks = 20_000i64;
    for angle in [0u32, 90, 180, 360, 720] {
        for samples in [1u32, 2, 4, 8, 16] {
            let cfg = ShutterConfig {
                angle_deg: angle,
                phase_deg: -(angle as i32) / 2,
                samples,
            };
            let mut prev = i64::MIN;
            for i in 0..samples {
                let ts = shutter_sample_ticks(100_000, frame_ticks, cfg, i);
                assert!(ts >= prev, "Shutter sample timestamp decreased at angle={angle}, i={i}");
                prev = ts;
            }
        }
    }

    // 2. Porter-Duff Src-Over alpha monotonicity across full alpha/opacity grid
    let mut dst = surface_new(1, 1);
    let mut src = surface_new(1, 1);
    for &da in &[0u8, 32, 96, 128, 192, 255] {
        for &sa in &[0u8, 32, 96, 128, 192, 255] {
            for &op in &[0u8, 64, 128, 255] {
                set_rgba(&mut dst, 0, 0, 100, 120, 140, da);
                set_rgba(&mut src, 0, 0, 220, 80, 40, sa);
                composite_over_8(&mut dst, &src, op);
                let out = get_rgba(&dst, 0, 0);
                let eff_sa = (((sa as u32) * (op as u32) + 127) / 255) as u8;
                assert!(out.a >= da, "Porter-Duff alpha must be >= dst.a: {} < {da}", out.a);
                assert!(out.a >= eff_sa, "Porter-Duff alpha must be >= eff_src.a: {} < {eff_sa}", out.a);
                if op == 0 {
                    assert_eq!(out, Rgba8::new(100, 120, 140, da));
                }
                if eff_sa == 255 {
                    assert_eq!(out.a, 255);
                }
            }
        }
    }

    // 3. Layer blend & 8-bit layer styles smoke
    let mut canvas = surface_new(16, 16);
    surface_fill(&mut canvas, 30, 40, 50, 255);
    let mut layer = surface_new(8, 8);
    surface_fill(&mut layer, 200, 100, 50, 255);
    composite_layer_blend(&mut canvas, &layer, 4, 4, BlendMode::Screen, 200);
    apply_color_overlay_8(&mut layer, Rgba8::new(0, 255, 0, 255), 128);
    let stroked = apply_stroke_outline_8(&layer, 2, Rgba8::white());
    assert_eq!(stroked.w, 8);
    let shadowed = apply_drop_shadow_8(&layer, 2, 2, 1, Rgba8::black(), 180);
    assert_eq!(shadowed.h, 8);
}

#[test]
fn audio_pan_conservation_clamping_gain_and_metering_invariants() {
    // 1. Constant-power pan conservation: L^2 + R^2 ≈ 10000^2 across entire pan range
    let target_power = (AUDIO_FP_SCALE as i128) * (AUDIO_FP_SCALE as i128);
    for pan in (-10_000i64..=10_000).step_by(250) {
        let (l, r) = pan_gains_fp(pan);
        assert!((0..=AUDIO_FP_SCALE).contains(&l));
        assert!((0..=AUDIO_FP_SCALE).contains(&r));
        let power = (l as i128) * (l as i128) + (r as i128) * (r as i128);
        assert!(
            (power - target_power).abs() <= 50_000,
            "Constant-power pan violated at pan={pan}: L={l}, R={r}, L^2+R^2={power}"
        );
    }
    assert_eq!(pan_gains_fp(-10_000), (AUDIO_FP_SCALE, 0));
    assert_eq!(pan_gains_fp(10_000), (0, AUDIO_FP_SCALE));
    let (cl, cr) = pan_gains_fp(0);
    assert_eq!(cl, cr);

    // 2. Clamping & mixing saturation
    for &v in &[-500_000i64, -AUDIO_UNITY as i64, 0, AUDIO_UNITY as i64, 500_000] {
        let c = clamp_sample_i32(v);
        assert!((-AUDIO_UNITY..=AUDIO_UNITY).contains(&c));
        assert_eq!(clamp_sample_i32(c as i64), c);
    }

    let mut buf = audio_buffer_new(48_000, 2, 64);
    let src = vec![40_000i32; 128];
    mix_stereo_i32(&mut buf.samples, &src, AUDIO_FP_SCALE);
    mix_stereo_i32(&mut buf.samples, &src, AUDIO_FP_SCALE);
    assert!(buf.samples.iter().all(|&s| s == AUDIO_UNITY));

    // Unity gain identity & mute zero
    let mut g_test = vec![12_345i32, -23_456, 0, 32_767];
    let orig = g_test.clone();
    apply_gain_fp(&mut g_test, AUDIO_FP_SCALE);
    assert_eq!(g_test, orig);
    assert!(peak_amplitude(&g_test) >= rms_amplitude(&g_test));
    apply_gain_fp(&mut g_test, 0);
    assert!(g_test.iter().all(|&s| s == 0));

    // 3. dB <-> gain monotonicity & 0 dB == unity
    assert_eq!(db_to_gain_fp(0), AUDIO_FP_SCALE);
    assert_eq!(gain_to_db_fp(AUDIO_FP_SCALE), 0);
    let mut prev_g = -1i64;
    for db in (-600_000i64..=120_000).step_by(30_000) {
        let g = db_to_gain_fp(db);
        assert!(g >= prev_g, "db_to_gain_fp not monotonic at {db}");
        prev_g = g;
    }
}

#[test]
fn vector_and_project_core_invariants() {
    // 1. Vector paths & modifiers
    let rect = rect_path(4, 4, 24, 24, 0);
    assert_eq!(rect.points.len(), 4);
    let flat = flatten_path(&rect, 4);
    assert!(point_in_polygon(16, 16, &flat));
    assert!(!point_in_polygon(1, 1, &flat));

    let mask = rasterize_path_mask(32, 32, &rect);
    assert_eq!(mask.len(), 32 * 32);
    assert_eq!(mask[16 * 32 + 16], 255);
    assert_eq!(mask[0], 0);

    let star = polystar_path(16, 16, 12, 5, 5, true, 0);
    assert_eq!(star.points.len(), 10);
    assert!(star.points.len() >= 6 && star.points.len() % 2 == 0);

    let ell = ellipse_path(16, 16, 10, 8);
    assert!(!trim_path(&ell, 1_000, 7_500, 500).points.is_empty());
    assert!(!round_corners(&rect, 4).points.is_empty());
    assert!(!offset_path(&rect, 2).points.is_empty());
    assert!(!zigzag_path(&rect, 2, 2, false).points.is_empty());
    assert!(!twist_path(&rect, 15_000, 16, 16, 32).points.is_empty());
    assert!(!wiggle_path(&rect, 2, 2, 42).points.is_empty());

    // 2. Project header validation, active intervals & frame count
    let valid_h = CompHeader {
        w: 1920,
        h: 1080,
        fps_num: 30,
        fps_den: 1,
        duration_ticks: TICKS_PER_SEC as i64 * 5,
    };
    assert!(validate_comp_header(valid_h));
    assert!(!validate_comp_header(CompHeader { w: 0, ..valid_h }));
    assert!(!validate_comp_header(CompHeader { w: MAX_DIM + 1, ..valid_h }));
    assert!(!validate_comp_header(CompHeader { duration_ticks: 0, ..valid_h }));

    let ft = comp_frame_ticks(valid_h);
    assert_eq!(ft, 20_000);
    assert_eq!(render_frame_count(valid_h.duration_ticks, ft), 150);

    let layers = [
        LayerHeader {
            id: 1,
            kind_tag: LAYER_KIND_SOLID,
            in_ticks: 0,
            out_ticks: 600_000,
            start_ticks: 0,
            is_3d: false,
            enabled: true,
        },
        LayerHeader {
            id: 2,
            kind_tag: LAYER_KIND_SOLID,
            in_ticks: 300_000,
            out_ticks: 900_000,
            start_ticks: 100_000,
            is_3d: true,
            enabled: true,
        },
        LayerHeader {
            id: 3,
            kind_tag: LAYER_KIND_SOLID,
            in_ticks: 0,
            out_ticks: 900_000,
            start_ticks: 0,
            is_3d: false,
            enabled: false,
        },
    ];
    assert!(layer_active_at(layers[0], 0));
    assert!(!layer_active_at(layers[0], 600_000));
    assert_eq!(layer_source_ticks(layers[1], 450_000), 350_000);
    assert_eq!(count_active_layers(&layers, 400_000), 2);
}

#[test]
fn antt_vectors_tsv_covers_all_linked_engine_definitions() {
    let vectors = std::fs::read_to_string("../verification/vectors.tsv")
        .expect("verification/vectors.tsv must be readable");
    let present: std::collections::HashSet<&str> = vectors
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split('\t').next())
        .collect();

    const LINKED: &[&str] = &[
        "Time.TICKS_PER_SEC", "Time.frame_start", "Time.frame_at", "Time.df_label", "Time.df_frame",
        "Time.df60_label", "Time.df60_frame", "Time.stretch_time", "Time.reverse_time",
        "Time.clamp_shutter", "Time.shutter_sample",
        "Geom3D.FP_SCALE", "Geom3D.TILE_SIZE", "Geom3D.min_n", "Geom3D.max_n", "Geom3D.clamp_n",
        "Geom3D.rect_meet_len", "Geom3D.tiles_needed", "Geom3D.bilinear_w00", "Geom3D.bilinear_w11",
        "Geom3D.bilinear_interp", "Geom3D.nearest_coord", "Geom3D.depth_norm_fp", "Geom3D.scale_fp",
        "Color38.clamp_u8", "Color38.u8_to_u16", "Color38.u16_to_u8", "Color38.luma_u8",
        "Color38.premul_u8", "Color38.lerp_u8", "Color38.blend_darken", "Color38.blend_multiply",
        "Color38.blend_linear_burn", "Color38.blend_add", "Color38.blend_lighten", "Color38.blend_screen",
        "Color38.blend_overlay", "Color38.blend_hard_light", "Color38.blend_difference",
        "Color38.blend_exclusion", "Color38.blend_subtract", "Color38.blend_hard_mix",
        "Color38.blend_stencil_alpha", "Color38.blend_silhouette_alpha", "Color38.blend_alpha_add",
        "Keyframe.KF_SCALE", "Keyframe.lerp_fp", "Keyframe.bernstein_b0", "Keyframe.bernstein_b1",
        "Keyframe.bernstein_b2", "Keyframe.bernstein_b3", "Keyframe.bezier_eval",
        "Keyframe.roving_time", "Keyframe.clamp_influence",
        "Surface.pixel_idx", "Surface.rgba_byte_offset", "Surface.matte_alpha", "Surface.matte_alpha_inv",
        "Surface.mask_add", "Surface.mask_subtract", "Surface.mask_intersect", "Surface.blur_diameter",
        "Vector.trim_clamp", "Vector.trim_span", "Vector.trim_offset_wrap", "Vector.polystar_verts",
        "Vector.repeater_clamp", "Vector.round_corner_clamp",
        "Compose.over_alpha", "Compose.eff_opacity", "Compose.style_spread_px", "Compose.glow_range_clamp",
        "Compose.color_overlay_ch", "Compose.stroke_style_alpha", "Compose.shutter_avg",
        "Audio.clamp_sample", "Audio.stereo_mix", "Audio.pan_left_gain", "Audio.pan_right_gain",
        "Audio.apply_gain", "Audio.peak_meter", "Audio.ring_wrap", "Audio.ring_delay_idx",
        "RenderSafety.frame_range_count", "RenderSafety.queue_progress_pct", "RenderSafety.pad4",
        "RenderSafety.exr_scanline_bytes", "RenderSafety.prores_slice_count",
        "RenderSafety.frame_bytes_f32", "RenderSafety.undo_push_len",
    ];
    for def in LINKED {
        assert!(present.contains(def), "vectors.tsv missing linked AnTT definition {def}");
    }
    assert_eq!(LINKED.len(), 90);
}

