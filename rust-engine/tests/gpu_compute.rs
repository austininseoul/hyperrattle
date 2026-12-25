//! End-to-end verification of the `wgpu` GPU compute backend against the CPU reference kernels.
//!
//! Runs every WGSL compute pipeline (`convolve_separable`, fused 6-pass `glow`, `light_burst`,
//! `gradient_ramp`, all 38 `blend38` modes, `warp_2d`, and a full showcase render) through
//! `RenderBackend::Gpu` (using hardware Vulkan/Metal/DX12 or Mesa lavapipe software Vulkan)
//! and asserts floating-point parity with `RenderBackend::Cpu`.

use std::collections::HashMap;

use rattlefx_engine::compositor::{RenderBackend, RenderOptions, RenderQuality, composite_image_blend};
use rattlefx_engine::effects::{EffectContext, apply_effect, effect_catalog};
use rattlefx_engine::gpu::{adapter_info, gpu_bind_group_stats, gpu_dispatches, gpu_fallbacks, thread_gpu_dispatches, try_warp_2d, with_backend};
use rattlefx_engine::model::kernels::{Edge, convolve_separable, gaussian_weights};
use rattlefx_engine::model::{BlendMode, ImageF32, PropValue, RenderFrame};
use rattlefx_engine::session::StudioSession;
use rattlefx_engine::showcase::ShowcaseKind;

fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0_f32, f32::max)
}

fn synthetic_hdr_image(w: u32, h: u32) -> ImageF32 {
    let mut img = ImageF32::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let cx = x as f32 - w as f32 * 0.5;
            let cy = y as f32 - h as f32 * 0.5;
            let d = (cx * cx + cy * cy).sqrt();
            if d < (w.min(h) as f32) * 0.28 {
                let r = ((x * 7 + y * 3) % 29) as f32 * 0.08;
                let g = ((x * 5 + y * 11) % 23) as f32 * 0.07;
                let b = ((x * 13 + y * 2) % 19) as f32 * 0.09;
                let a = if d < (w.min(h) as f32) * 0.20 { 1.0 } else { 0.55 };
                img.set_pixel(x, y, [r, g, b, a]);
            }
        }
    }
    img
}

#[test]
fn gpu_adapter_is_discoverable() {
    let info = adapter_info();
    eprintln!("Detected GPU adapter: {info:?}");
    #[cfg(feature = "gpu")]
    assert!(info.is_some(), "Expected Vulkan/lavapipe or hardware GPU adapter under `gpu` feature");
}

#[test]
fn gpu_separable_convolution_matches_cpu_exact() {
    let img = synthetic_hdr_image(96, 64);
    let kx = gaussian_weights(3.2, 8);
    let ky = gaussian_weights(2.1, 6);

    let dispatches_before = gpu_dispatches();
    for edge in [Edge::Clamp, Edge::Zero] {
        let cpu = with_backend(RenderBackend::Cpu, || convolve_separable(&img.data, 96, 64, 4, Some(&kx), Some(&ky), edge));
        let gpu = with_backend(RenderBackend::Gpu, || convolve_separable(&img.data, 96, 64, 4, Some(&kx), Some(&ky), edge));
        let diff = max_abs_diff(&cpu, &gpu);
        assert!(diff < 1e-4, "convolve_separable 4ch {edge:?} GPU vs CPU diff={diff}");

        // Single-channel mask convolution too.
        let mask: Vec<f32> = img.data.chunks_exact(4).map(|p| p[3]).collect();
        let cpu1 = with_backend(RenderBackend::Cpu, || convolve_separable(&mask, 96, 64, 1, Some(&kx), Some(&ky), edge));
        let gpu1 = with_backend(RenderBackend::Gpu, || convolve_separable(&mask, 96, 64, 1, Some(&kx), Some(&ky), edge));
        let diff1 = max_abs_diff(&cpu1, &gpu1);
        assert!(diff1 < 1e-4, "convolve_separable 1ch {edge:?} GPU vs CPU diff={diff1}");
    }
    if adapter_info().is_some() {
        assert!(
            gpu_dispatches() >= dispatches_before + 4,
            "expected at least 4 GPU convolve dispatches, got delta {}",
            gpu_dispatches() - dispatches_before
        );
    }
}

#[test]
fn gpu_fused_glow_light_burst_and_ramp_match_cpu() {
    let img = synthetic_hdr_image(96, 64);
    let dummy_frame = RenderFrame::new(96, 64);
    let empty_aux = HashMap::new();
    let ctx = EffectContext {
        time: 1.0,
        fps: 30.0,
        comp_width: 96,
        comp_height: 64,
        layer_index: 0,
        frame: &dummy_frame,
        aux_layers: &empty_aux,
        prev_frames: &[],
        seed: 7,
    };

    let dispatches_before = gpu_dispatches();

    // 1. Fused 6-pass GPU Glow across all 3 bright-pass modes & blend ops
    for &(based_on, color_mode, op) in &[(0, 0, 0), (0, 1, 1), (1, 0, 2)] {
        let mut params = HashMap::new();
        params.insert("glow_based_on".into(), PropValue::Enum(based_on));
        params.insert("glow_colors".into(), PropValue::Enum(color_mode));
        params.insert("glow_operation".into(), PropValue::Enum(op));
        params.insert("glow_threshold".into(), PropValue::Scalar(40.0));
        params.insert("glow_radius".into(), PropValue::Scalar(14.0));
        params.insert("glow_intensity".into(), PropValue::Scalar(1.3));
        let cpu = with_backend(RenderBackend::Cpu, || apply_effect("ec.stylize.glow", &params, &img, &ctx));
        let gpu = with_backend(RenderBackend::Gpu, || apply_effect("ec.stylize.glow", &params, &img, &ctx));
        let diff = max_abs_diff(&cpu.data, &gpu.data);
        assert!(diff < 1e-4, "Glow ({based_on},{color_mode},{op}) GPU vs CPU diff={diff}");
    }

    // 2. CC Light Burst
    let mut lb_params = HashMap::new();
    lb_params.insert("center".into(), PropValue::Vec2([0.45, 0.52]));
    lb_params.insert("intensity".into(), PropValue::Scalar(120.0));
    lb_params.insert("ray_length".into(), PropValue::Scalar(55.0));
    let cpu_lb = with_backend(RenderBackend::Cpu, || apply_effect("ec.generate.cclightburst", &lb_params, &img, &ctx));
    let gpu_lb = with_backend(RenderBackend::Gpu, || apply_effect("ec.generate.cclightburst", &lb_params, &img, &ctx));
    let diff_lb = max_abs_diff(&cpu_lb.data, &gpu_lb.data);
    assert!(diff_lb < 1e-4, "CC Light Burst GPU vs CPU diff={diff_lb}");

    // 3. Gradient Ramp (linear & radial + scatter)
    for shape in [0, 1] {
        let mut r_params = HashMap::new();
        r_params.insert("start_of_ramp".into(), PropValue::Vec2([0.1, 0.2]));
        r_params.insert("end_of_ramp".into(), PropValue::Vec2([0.9, 0.8]));
        r_params.insert("start_color".into(), PropValue::Color([0.1, 0.2, 0.8, 1.0]));
        r_params.insert("end_color".into(), PropValue::Color([1.4, 0.5, 0.2, 1.0]));
        r_params.insert("ramp_shape".into(), PropValue::Enum(shape));
        r_params.insert("ramp_scatter".into(), PropValue::Scalar(8.0));
        r_params.insert("blend_with_original".into(), PropValue::Scalar(25.0));
        let cpu_r = with_backend(RenderBackend::Cpu, || apply_effect("ec.generate.gradientramp", &r_params, &img, &ctx));
        let gpu_r = with_backend(RenderBackend::Gpu, || apply_effect("ec.generate.gradientramp", &r_params, &img, &ctx));
        let diff_r = max_abs_diff(&cpu_r.data, &gpu_r.data);
        assert!(diff_r < 1e-4, "Gradient Ramp shape={shape} GPU vs CPU diff={diff_r}");
    }
    if adapter_info().is_some() {
        assert!(
            gpu_dispatches() >= dispatches_before + 6,
            "expected at least 6 GPU effect dispatches, got delta {}",
            gpu_dispatches() - dispatches_before
        );
    }
}

#[test]
fn gpu_all_38_blend_modes_match_cpu() {
    let base = synthetic_hdr_image(48, 32);
    let mut top = ImageF32::new(48, 32);
    for y in 0..32 {
        for x in 0..48 {
            top.set_pixel(
                x,
                y,
                [(x as f32) / 47.0 * 1.2, (y as f32) / 31.0, ((x + y) % 17) as f32 / 16.0, if (x + y) % 5 == 0 { 0.0 } else { 0.65 }],
            );
        }
    }

    let dispatches_before = gpu_dispatches();
    for &mode in BlendMode::all() {
        let mut cpu_dst = base.clone();
        let mut gpu_dst = base.clone();
        with_backend(RenderBackend::Cpu, || {
            composite_image_blend(&mut cpu_dst, &top, mode, 0.8, 12345);
        });
        with_backend(RenderBackend::Gpu, || {
            composite_image_blend(&mut gpu_dst, &top, mode, 0.8, 12345);
        });
        let diff = max_abs_diff(&cpu_dst.data, &gpu_dst.data);
        assert!(diff < 1e-4, "BlendMode::{mode:?} GPU vs CPU diff={diff}");
    }
    if adapter_info().is_some() {
        assert!(
            gpu_dispatches() >= dispatches_before + BlendMode::all().len() as u64,
            "expected at least {} GPU blend dispatches, got delta {}",
            BlendMode::all().len(),
            gpu_dispatches() - dispatches_before
        );
    }
}

#[test]
fn gpu_full_showcase_render_matches_cpu() {
    let sess = StudioSession::with_showcase(ShowcaseKind::AnimatedTitle);
    let comp_id = sess.active_comp().unwrap().id;
    let t = ShowcaseKind::AnimatedTitle.default_preview_time();

    let cpu_opts = RenderOptions { resolution_scale: 0.25, quality: RenderQuality::Full, backend: RenderBackend::Cpu, ..RenderOptions::default() };
    let gpu_opts = RenderOptions { backend: RenderBackend::Gpu, ..cpu_opts.clone() };

    let cpu_frame = sess.render_frame_at(comp_id, t, &cpu_opts).unwrap();
    let dispatches_before = gpu_dispatches();
    let gpu_frame = sess.render_frame_at(comp_id, t, &gpu_opts).unwrap();

    let diff = max_abs_diff(&cpu_frame.color.data, &gpu_frame.color.data);
    assert!(diff < 2e-3, "Full AnimatedTitle GPU vs CPU render diff={diff}");
    if adapter_info().is_some() {
        assert!(gpu_dispatches() > dispatches_before, "expected full AnimatedTitle GPU render to dispatch on GPU");
    }
}

#[test]
fn explicit_gpu_backend_records_fallback_when_exceeding_binding_limit() {
    let src = synthetic_hdr_image(4, 4);
    let fallbacks_before = gpu_fallbacks();
    let out =
        with_backend(RenderBackend::Gpu, || try_warp_2d(&src, 100_000, 100_000, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], [0, 0, 100_000, 100_000], true));
    assert!(out.is_none(), "oversized GPU output must fall back instead of panicking");
    assert!(gpu_fallbacks() > fallbacks_before, "explicit RenderBackend::Gpu fallback must increment gpu_fallbacks()");
}

#[test]
fn gpu_bind_group_cache_reuses_entries_across_steady_state_dispatches() {
    if adapter_info().is_none() {
        return;
    }
    let img = synthetic_hdr_image(48, 32);
    let kx = gaussian_weights(2.0, 5);
    let ky = gaussian_weights(2.0, 5);
    let dummy_frame = RenderFrame::new(48, 32);
    let empty_aux = HashMap::new();
    let ctx = EffectContext {
        time: 0.5,
        fps: 30.0,
        comp_width: 48,
        comp_height: 32,
        layer_index: 0,
        frame: &dummy_frame,
        aux_layers: &empty_aux,
        prev_frames: &[],
        seed: 11,
    };
    let mut glow_params = HashMap::new();
    glow_params.insert("glow_threshold".into(), PropValue::Scalar(35.0));
    glow_params.insert("glow_radius".into(), PropValue::Scalar(8.0));
    glow_params.insert("glow_intensity".into(), PropValue::Scalar(1.2));

    let mut ramp_params = HashMap::new();
    ramp_params.insert("start_of_ramp".into(), PropValue::Vec2([0.0, 0.0]));
    ramp_params.insert("end_of_ramp".into(), PropValue::Vec2([1.0, 1.0]));

    // Warm up every cached BindGroup slot at 48x32.
    with_backend(RenderBackend::Gpu, || {
        let _ = convolve_separable(&img.data, 48, 32, 4, Some(&kx), Some(&ky), Edge::Clamp);
        let _ = apply_effect("ec.stylize.glow", &glow_params, &img, &ctx);
        let _ = apply_effect("ec.generate.gradientramp", &ramp_params, &img, &ctx);
        let mut dst = img.clone();
        composite_image_blend(&mut dst, &img, BlendMode::Screen, 0.7, 9);
    });

    let (_, hits_before) = gpu_bind_group_stats();
    with_backend(RenderBackend::Gpu, || {
        for _ in 0..3 {
            let _ = convolve_separable(&img.data, 48, 32, 4, Some(&kx), Some(&ky), Edge::Clamp);
            let _ = apply_effect("ec.stylize.glow", &glow_params, &img, &ctx);
            let _ = apply_effect("ec.generate.gradientramp", &ramp_params, &img, &ctx);
            let mut dst = img.clone();
            composite_image_blend(&mut dst, &img, BlendMode::Screen, 0.7, 9);
        }
    });
    let (_, hits_after) = gpu_bind_group_stats();
    assert!(
        hits_after >= hits_before + 30,
        "expected >= 30 BindGroup cache hits across 3x (conv 2 + glow 6 + ramp 1 + blend 1), got delta {}",
        hits_after - hits_before
    );
}

#[test]
fn gpu_concurrent_multi_thread_dispatches_and_batch_render_match_cpu() {
    if adapter_info().is_none() {
        return;
    }
    let img = std::sync::Arc::new(synthetic_hdr_image(64, 48));
    let kx = std::sync::Arc::new(gaussian_weights(2.4, 6));
    let ky = std::sync::Arc::new(gaussian_weights(1.8, 5));

    let cpu_conv =
        std::sync::Arc::new(with_backend(RenderBackend::Cpu, || convolve_separable(&img.data, 64, 48, 4, Some(&kx), Some(&ky), Edge::Clamp)));
    let mut cpu_blend = (*img).clone();
    with_backend(RenderBackend::Cpu, || {
        composite_image_blend(&mut cpu_blend, &img, BlendMode::Overlay, 0.75, 42);
    });
    let cpu_blend = std::sync::Arc::new(cpu_blend);

    let dispatches_before = gpu_dispatches();
    let handles: Vec<_> = (0..8)
        .map(|tid| {
            let img = std::sync::Arc::clone(&img);
            let kx = std::sync::Arc::clone(&kx);
            let ky = std::sync::Arc::clone(&ky);
            let cpu_conv = std::sync::Arc::clone(&cpu_conv);
            let cpu_blend = std::sync::Arc::clone(&cpu_blend);
            std::thread::spawn(move || {
                for iter in 0..3 {
                    let gpu_conv = with_backend(RenderBackend::Gpu, || convolve_separable(&img.data, 64, 48, 4, Some(&kx), Some(&ky), Edge::Clamp));
                    let conv_diff = max_abs_diff(&cpu_conv, &gpu_conv);
                    assert!(conv_diff < 1e-4, "thread {tid} iter {iter} conv diff={conv_diff}");

                    let mut gpu_blend = (*img).clone();
                    with_backend(RenderBackend::Gpu, || {
                        composite_image_blend(&mut gpu_blend, &img, BlendMode::Overlay, 0.75, 42);
                    });
                    let blend_diff = max_abs_diff(&cpu_blend.data, &gpu_blend.data);
                    assert!(blend_diff < 1e-4, "thread {tid} iter {iter} blend diff={blend_diff}");
                }
            })
        })
        .collect();
    for h in handles {
        h.join().expect("concurrent GPU worker thread panicked");
    }
    assert!(
        gpu_dispatches() >= dispatches_before + 48,
        "expected at least 48 concurrent GPU dispatches, got delta {}",
        gpu_dispatches() - dispatches_before
    );

    // Parallel Rayon batch frame render under RenderBackend::Gpu must match CPU parity.
    let sess = StudioSession::with_showcase(ShowcaseKind::AnimatedTitle);
    let comp_id = sess.active_comp().unwrap().id;
    let times = [0.2, 0.5, 0.8, 1.1];
    let cpu_opts = RenderOptions { resolution_scale: 0.25, quality: RenderQuality::Full, backend: RenderBackend::Cpu, ..RenderOptions::default() };
    let gpu_opts = RenderOptions { backend: RenderBackend::Gpu, ..cpu_opts.clone() };
    let cpu_frames = sess.render_frames_batch(comp_id, &times, &cpu_opts, None).unwrap();
    let gpu_frames = sess.render_frames_batch(comp_id, &times, &gpu_opts, None).unwrap();
    assert_eq!(cpu_frames.len(), gpu_frames.len());
    for (i, (cf, gf)) in cpu_frames.iter().zip(&gpu_frames).enumerate() {
        let diff = max_abs_diff(&cf.color.data, &gf.color.data);
        assert!(diff < 2e-3, "parallel batch frame {i} GPU vs CPU diff={diff}");
    }
}

#[test]
fn gpu_accelerated_catalog_flags_match_live_gpu_dispatches_for_all_308_effects() {
    if adapter_info().is_none() {
        return;
    }
    let img = synthetic_hdr_image(24, 24);
    let mut frame = RenderFrame::from_image(img.clone());
    frame.object_ids = Some(vec![1u32; (img.width * img.height) as usize]);
    let mut aux_layers = HashMap::new();
    aux_layers.insert(1u64, synthetic_hdr_image(24, 24));
    let ctx = EffectContext {
        time: 0.5,
        fps: 30.0,
        comp_width: img.width,
        comp_height: img.height,
        layer_index: 0,
        frame: &frame,
        aux_layers: &aux_layers,
        prev_frames: &[],
        seed: 19,
    };

    let mut false_positives = Vec::new();
    let mut false_negatives = Vec::new();

    for spec in effect_catalog() {
        if spec.is_audio {
            assert!(!spec.gpu_accelerated, "audio effect '{}' must not claim gpu_accelerated", spec.id);
            continue;
        }
        let mut params = HashMap::new();
        for p in &spec.params {
            params.insert(p.id.clone(), p.default.clone());
        }
        // Enable non-zero blur/feather/softness on effects whose default disables their separable blur stage.
        match spec.id.as_str() {
            "ec.blur.channel" => {
                params.insert("red_blurriness".into(), PropValue::Scalar(4.0));
            }
            "ec.blur.gaussian" => {
                params.insert("blurriness".into(), PropValue::Scalar(4.0));
            }
            "ec.blur.cccross" => {
                params.insert("radius_x".into(), PropValue::Scalar(4.0));
                params.insert("radius_y".into(), PropValue::Scalar(4.0));
            }
            "ec.3d.cryptomatte" | "ec.3d.idmatte" => {
                params.insert("feather".into(), PropValue::Scalar(2.0));
            }
            "ec.key.differencematte" => {
                params.insert("blur_before_diff".into(), PropValue::Scalar(2.0));
            }
            "ec.keying.keylight" => {
                params.insert("screen_softness".into(), PropValue::Scalar(2.0));
            }
            "ec.key.screen" => {
                params.insert("edge_feather".into(), PropValue::Scalar(2.0));
            }
            "ec.perspective.dropshadow" | "ec.perspective.radialshadow" => {
                params.insert("softness".into(), PropValue::Scalar(4.0));
            }
            _ => {}
        }

        let before = thread_gpu_dispatches();
        let _ = with_backend(RenderBackend::Gpu, || apply_effect(&spec.id, &params, &img, &ctx));
        let dispatched = thread_gpu_dispatches() > before;

        if spec.gpu_accelerated && !dispatched {
            false_positives.push(spec.id.as_str());
        } else if !spec.gpu_accelerated && dispatched {
            false_negatives.push(spec.id.as_str());
        }
    }

    assert!(false_positives.is_empty(), "effects marked gpu_accelerated=true did not dispatch to GPU: {false_positives:?}");
    assert!(false_negatives.is_empty(), "effects marked gpu_accelerated=false actually dispatched to GPU: {false_negatives:?}");
}
