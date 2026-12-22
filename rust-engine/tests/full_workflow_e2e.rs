//! Comprehensive end-to-end workflow integration test suite for RattleFX:
//! - All 4 flagship showcases rendered to valid non-blank PNGs
//! - `.ecproj` save/reload round-trip
//! - OpenEXR 2.0 32-bit float HDR + Z depth + CryptoObject round-trip
//! - Pure-Rust video & audio export magic bytes (ZERO FFmpeg)
//! - Bidirectional Lottie JSON & `.lottie` round-trip
//! - Clean-room `.aep` RIFX & `.aepx` XML export + round-trip import
//! - JS Expressions + ExtendScript `.jsx` & ScriptUI
//! - Render Queue execution, Render Source Protection, and duplicate destination rejection
//! - All 38 blend modes, 9 layer styles, 7 mask modes, 4 track mattes, Puppet deformation, 3D soft shadows

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rattlefx_engine::aep::{export_aep, export_aep_rifx, import_aep, import_aepx, write_aepx};
use rattlefx_engine::compositor::{
    RenderOptions, apply_layer_styles, apply_masks_to_image, apply_track_matte,
    composite_image_blend,
};
use rattlefx_engine::effects::instantiate_effect;
use rattlefx_engine::export::{
    EXR_MAGIC, ExrCompression, ExrPixelType, ExrWriteOptions, GifOptions, WavSampleFormat,
    decode_gif, decode_image_with_ext, encode_gif, encode_png, encode_video, read_aiff,
    read_exr_frame, read_wav, write_aiff, write_exr_frame, write_wav,
};
use rattlefx_engine::expr::evaluate_expression;
use rattlefx_engine::io_policy::IoPolicy;
use rattlefx_engine::lottie::{
    export_comp_to_dotlottie, export_comp_to_lottie, import_dotlottie, import_lottie_json,
};
use rattlefx_engine::model::{
    AudioClip, BevelStyle, BevelTechnique, BezierPath, BlendMode, ColorSpace, FolderItem,
    FootageItem, FootageKind, FrameRate, GlobalLight, GlowSource, GlowTechnique, GradientKind,
    GradientStop, ImageF32, Layer, LayerKind, LayerStyle, Marker, Mask, MaskMode, OutputFormat,
    Project, ProjectItem, PropValue, Property, PuppetMesh, PuppetPin, PuppetPinKind, RenderFrame,
    RenderQueueItem, RenderStatus, StrokePosition, TrackMatteType,
};
use rattlefx_engine::puppet::{deform_image_with_puppet, generate_mesh_from_image};
use rattlefx_engine::render_queue::{RenderQueueOptions, check_queue_conflicts, run_render_queue};
use rattlefx_engine::script::run_script;
use rattlefx_engine::session::StudioSession;
use rattlefx_engine::showcase::{ShowcaseKind, build_showcase};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn fresh_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rfx_e2e_{tag}_{}_{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn image_rgb_variance(img: &ImageF32) -> f64 {
    let n = img.pixel_count().max(1) as f64;
    let mut sum = [0.0f64; 3];
    for px in img.data.chunks_exact(4) {
        sum[0] += px[0].clamp(0.0, 4.0) as f64;
        sum[1] += px[1].clamp(0.0, 4.0) as f64;
        sum[2] += px[2].clamp(0.0, 4.0) as f64;
    }
    let mean = [sum[0] / n, sum[1] / n, sum[2] / n];
    let mut var = 0.0f64;
    for px in img.data.chunks_exact(4) {
        let dr = px[0].clamp(0.0, 4.0) as f64 - mean[0];
        let dg = px[1].clamp(0.0, 4.0) as f64 - mean[1];
        let db = px[2].clamp(0.0, 4.0) as f64 - mean[2];
        var += dr * dr + dg * dg + db * db;
    }
    var / (n * 3.0)
}

#[test]
fn flagship_showcases_render_rich_non_blank_frames_and_write_valid_pngs() {
    let tmp = fresh_temp_dir("showcases");
    for kind in ShowcaseKind::ALL {
        let mut session = StudioSession::with_showcase(kind);
        session.resolution_scale = 0.25; // 480x270 (or 270x270) fast high-fidelity render
        session.current_time = kind.default_preview_time();

        let frame = session
            .render_current_frame()
            .unwrap_or_else(|e| panic!("Failed rendering showcase {}: {e}", kind.display_name()));

        assert!(frame.color.width >= 100 && frame.color.height >= 100);
        assert!(
            frame.color.data.iter().all(|v| v.is_finite()),
            "Showcase {} rendered non-finite pixels",
            kind.display_name()
        );

        let var = image_rgb_variance(&frame.color);
        assert!(
            var > 0.001,
            "Showcase {} looks blank/flat (variance = {var:.6})",
            kind.display_name()
        );

        let png = encode_png(&frame.color).expect("encode_png failed");
        assert!(png.len() > 128);
        assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n", "Invalid PNG magic for {}", kind.display_name());

        let out_path = tmp.join(format!("showcase_{}.png", kind.slug()));
        fs::write(&out_path, &png).expect("write PNG failed");

        let disk_bytes = fs::read(&out_path).expect("read PNG back");
        let decoded = decode_image_with_ext(&disk_bytes, "png").expect("decode written PNG");
        assert_eq!(decoded.width, frame.color.width);
        assert_eq!(decoded.height, frame.color.height);
    }
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn ecproj_save_and_reload_roundtrip_preserves_layers_keyframes_effects_expressions_markers() {
    let tmp = fresh_temp_dir("ecproj");
    let proj_path = tmp.join("master_project.ecproj");

    let mut proj = Project::new("Roundtrip Master");
    proj.bits_per_channel = 32;
    proj.color_space = ColorSpace::AcesCg;
    let comp_id = proj.create_comp("Main Comp", 1920, 1080, FrameRate::FPS_30, 8.0);

    let mut solid = Layer::new_solid(proj.alloc_uid(), "Hero Plate", 1920, 1080, [0.2, 0.5, 0.9, 1.0], 8.0);
    solid.transform.position.add_keyframe(0.0, PropValue::Vec3([400.0, 540.0, 0.0]));
    solid.transform.position.add_keyframe(2.0, PropValue::Vec3([1520.0, 540.0, 0.0]));
    solid.transform.position.easy_ease(0);
    solid.transform.position.easy_ease(1);
    solid.transform.opacity.expression = Some("wiggle(2, 15)".to_string());
    solid.transform.opacity.expression_enabled = true;
    solid.markers.push(Marker::new(1.5, "Layer Cue"));

    let eff_uid = proj.alloc_uid();
    let mut next_p = proj.next_uid;
    let mut blur = instantiate_effect(eff_uid, &mut next_p, "ec.blur.gaussian").unwrap();
    proj.next_uid = next_p;
    if let Some(p) = blur.param_by_name_mut("blurriness") {
        p.value = PropValue::Scalar(28.5);
    }
    solid.effects.push(blur);

    let text = Layer::new_text(proj.alloc_uid(), "Title", "RATTLEFX", 1920, 1080, 8.0);

    if let Some(comp) = proj.comp_by_id_mut(comp_id) {
        comp.markers.push(Marker::new(0.0, "Start"));
        comp.markers.push(Marker::new(4.0, "Beat Drop"));
        comp.layers = vec![text, solid];
    }

    let json = proj.save_ecproj_str().expect("save_ecproj_str");
    let io = IoPolicy::unrestricted();
    io.write_string(&proj_path, &json).expect("write .ecproj");

    let disk_json = io.read_to_string(&proj_path).expect("read .ecproj");
    let reloaded = Project::load_ecproj_str(&disk_json).expect("load_ecproj_str");

    assert_eq!(reloaded.name, "Roundtrip Master");
    assert_eq!(reloaded.bits_per_channel, 32);
    assert_eq!(reloaded.color_space, ColorSpace::AcesCg);

    let rcomp = reloaded.comp_by_name("Main Comp").expect("Main Comp missing");
    assert_eq!(rcomp.layers.len(), 2);
    assert_eq!(rcomp.markers.len(), 2);
    assert_eq!(rcomp.markers[1].comment, "Beat Drop");

    let rsolid = rcomp.layer_by_name("Hero Plate").expect("Hero Plate missing");
    assert_eq!(rsolid.transform.position.keyframes.len(), 2);
    assert_eq!(rsolid.transform.opacity.expression.as_deref(), Some("wiggle(2, 15)"));
    assert!(rsolid.transform.opacity.expression_enabled);
    assert_eq!(rsolid.markers.len(), 1);
    assert_eq!(rsolid.markers[0].comment, "Layer Cue");
    assert_eq!(rsolid.effects.len(), 1);
    assert_eq!(rsolid.effects[0].effect_id, "ec.blur.gaussian");
    assert_eq!(
        rsolid.effects[0].param_by_name("blurriness").unwrap().value,
        PropValue::Scalar(28.5)
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn openexr_2_0_32bit_float_hdr_roundtrip_preserves_overbright_depth_and_crypto_object() {
    let w = 24u32;
    let h = 16u32;
    let mut frame = RenderFrame::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let r = 0.25 + (x as f32) * 0.4; // exceeds 1.0 up to ~9.45
            let g = 1.5 + (y as f32) * 0.25; // overbright HDR
            let b = -0.15 + (x as f32) * 0.05; // negative extended-range float
            let a = if (x + y) % 5 == 0 { 0.5 } else { 1.0 };
            frame.color.set_pixel(x, y, [r, g, b, a]);
        }
    }
    {
        let z = frame.ensure_depth();
        for (i, d) in z.iter_mut().enumerate() {
            *d = 12.5 + (i as f32) * 0.75;
        }
    }
    {
        let ids = frame.ensure_object_ids();
        for (i, oid) in ids.iter_mut().enumerate() {
            *oid = 1000 + (i % 7) as u32;
        }
    }

    let opts = ExrWriteOptions {
        compression: ExrCompression::Zip,
        pixel_type: ExrPixelType::Float,
        ..ExrWriteOptions::default()
    };
    let exr_bytes = write_exr_frame(&frame, &opts).expect("write_exr_frame failed");
    assert_eq!(&exr_bytes[0..4], &EXR_MAGIC, "Invalid OpenEXR 2.0 magic");

    let decoded = read_exr_frame(&exr_bytes).expect("read_exr_frame failed");
    assert_eq!(decoded.header.width, w);
    assert_eq!(decoded.header.height, h);
    assert!(decoded.header.channels.iter().any(|c| c.name == "Z"));
    assert!(decoded.header.channels.iter().any(|c| c.name == "CryptoObject"));

    // Verify unclamped HDR > 1.0 & negative values preserved losslessly
    let p_bright = decoded.frame.color.get_pixel(23, 15);
    assert!(p_bright[0] > 9.0, "Overbright R lost: {}", p_bright[0]);
    assert!(p_bright[1] > 5.0, "Overbright G lost: {}", p_bright[1]);
    for (orig, dec) in frame.color.data.iter().zip(decoded.frame.color.data.iter()) {
        assert!((orig - dec).abs() < 1e-5, "EXR float mismatch: orig={orig}, dec={dec}");
    }

    // Verify Z depth & CryptoObject round-trip
    let dec_depth = decoded.frame.depth.as_ref().expect("Z depth channel missing");
    let orig_depth = frame.depth.as_ref().unwrap();
    for (a, b) in orig_depth.iter().zip(dec_depth.iter()) {
        assert!((a - b).abs() < 1e-5, "Z depth mismatch: {a} vs {b}");
    }

    let dec_ids = decoded.frame.object_ids.as_ref().expect("CryptoObject channel missing");
    assert_eq!(dec_ids, frame.object_ids.as_ref().unwrap());
}

#[test]
fn pure_rust_video_and_audio_export_produces_valid_magic_bytes_without_ffmpeg() {
    let mut frames = Vec::new();
    for i in 0..4u32 {
        let mut img = ImageF32::new(32, 32);
        let shift = i as f32 * 0.2;
        for y in 0..32 {
            for x in 0..32 {
                let r = ((x as f32 / 31.0) + shift) % 1.0;
                let g = y as f32 / 31.0;
                let b = 0.35 + 0.15 * i as f32;
                img.set_pixel(x, y, [r, g, b, 1.0]);
            }
        }
        frames.push(img);
    }

    let sr = 48_000u32;
    let audio_frames = 4_800usize;
    let mut samples = Vec::with_capacity(audio_frames * 2);
    for i in 0..audio_frames {
        let t = i as f32 / sr as f32;
        let s = (t * 440.0 * std::f32::consts::TAU).sin() * 0.5;
        samples.push(s);
        samples.push(s * 0.8);
    }
    let audio = AudioClip {
        sample_rate: sr,
        channels: 2,
        samples,
    };

    // ISO BMFF / QuickTime containers: `ftyp` box at bytes 4..8
    for fmt in [
        OutputFormat::H264Mp4,
        OutputFormat::HevcMp4,
        OutputFormat::Av1Mp4,
        OutputFormat::ProResMov,
        OutputFormat::UncompressedMov,
    ] {
        let bytes = encode_video(fmt, &frames, Some(&audio), 30.0)
            .unwrap_or_else(|e| panic!("encode_video failed for {}: {e}", fmt.name()));
        assert!(bytes.len() > 128, "{} output suspiciously short", fmt.name());
        assert_eq!(
            &bytes[4..8],
            b"ftyp",
            "{} missing ISO BMFF/QT 'ftyp' box header",
            fmt.name()
        );
    }

    // WebM VP9: EBML magic 0x1A 0x45 0xDF 0xA3
    let webm = encode_video(OutputFormat::WebmVp9, &frames, Some(&audio), 30.0)
        .expect("WebmVp9 encode failed");
    assert!(webm.len() > 64);
    assert_eq!(&webm[0..4], &[0x1A, 0x45, 0xDF, 0xA3], "WebM missing EBML magic");

    // Animated GIF89a
    let gif_bytes = encode_gif(
        &frames,
        &GifOptions {
            fps: 15.0,
            repeat_count: None,
            speed: 10,
        },
    )
    .expect("GIF encode failed");
    assert_eq!(&gif_bytes[0..6], b"GIF89a", "Animated GIF missing GIF89a header");
    let (dec_gif_frames, delays) = decode_gif(&gif_bytes).expect("decode_gif failed");
    assert_eq!(dec_gif_frames.len(), frames.len());
    assert_eq!(delays.len(), frames.len());

    // WAV (RIFF/WAVE)
    let wav_bytes = write_wav(&audio, WavSampleFormat::Pcm16).expect("write_wav failed");
    assert_eq!(&wav_bytes[0..4], b"RIFF", "WAV missing RIFF magic");
    assert_eq!(&wav_bytes[8..12], b"WAVE", "WAV missing WAVE marker");
    let dec_wav = read_wav(&wav_bytes).expect("read_wav failed");
    assert_eq!(dec_wav.sample_rate, sr);
    assert_eq!(dec_wav.channels, 2);
    assert_eq!(dec_wav.frame_count(), audio_frames);

    // AIFF (FORM/AIFF)
    let aiff_bytes = write_aiff(&audio).expect("write_aiff failed");
    assert_eq!(&aiff_bytes[0..4], b"FORM", "AIFF missing FORM magic");
    assert_eq!(&aiff_bytes[8..12], b"AIFF", "AIFF missing AIFF marker");
    let dec_aiff = read_aiff(&aiff_bytes).expect("read_aiff failed");
    assert_eq!(dec_aiff.sample_rate, sr);
    assert_eq!(dec_aiff.channels, 2);
    assert_eq!(dec_aiff.frame_count(), audio_frames);
}

#[test]
fn bidirectional_lottie_json_and_dotlottie_roundtrip() {
    let proj = build_showcase(ShowcaseKind::LottieBadge);
    let comp = proj.active_comp().expect("LottieBadge comp");

    // 1. Lottie JSON export -> warnings check -> re-import
    let export_rep = export_comp_to_lottie(comp, Some(&proj));
    let parsed: serde_json::Value =
        serde_json::from_str(&export_rep.json).expect("Exported Lottie is not valid JSON");
    assert_eq!(parsed["w"], comp.width);
    assert_eq!(parsed["h"], comp.height);
    assert_eq!(parsed["layers"].as_array().unwrap().len(), comp.layers.len());
    // Pure vector LottieBadge should produce clean export with minimal/zero warnings
    assert!(
        export_rep.warnings.len() <= 2,
        "Unexpected Lottie warnings: {:?}",
        export_rep.warnings
    );

    let import_rep = import_lottie_json(&export_rep.json, 500).expect("import_lottie_json failed");
    assert_eq!(import_rep.comp.width, comp.width);
    assert_eq!(import_rep.comp.height, comp.height);
    assert_eq!(import_rep.comp.layers.len(), comp.layers.len());

    // Confirm keyframes survived round-trip (e.g., Center Emblem scale keyframes + Radial Petals rotation)
    let total_kfs: usize = import_rep
        .comp
        .layers
        .iter()
        .map(|l| {
            l.transform.scale.keyframes.len()
                + l.transform.z_rotation.keyframes.len()
                + l.transform.position.keyframes.len()
        })
        .sum();
    assert!(total_kfs >= 4, "Expected animated keyframes preserved in Lottie round-trip, got {total_kfs}");

    // 2. dotLottie (`.lottie` ZIP) export -> re-import
    let (zip_bytes, _warnings) =
        export_comp_to_dotlottie(comp, Some(&proj)).expect("export_comp_to_dotlottie failed");
    assert_eq!(&zip_bytes[0..4], b"PK\x03\x04", "dotLottie archive missing ZIP magic");

    let dot_rep = import_dotlottie(&zip_bytes, 900).expect("import_dotlottie failed");
    assert_eq!(dot_rep.comp.layers.len(), comp.layers.len());
    assert_eq!(dot_rep.comp.width, comp.width);
}

#[test]
fn clean_room_aep_rifx_and_aepx_xml_export_and_roundtrip_import() {
    let mut proj = Project::new("AEP Exchange Show");
    proj.bits_per_channel = 16;
    proj.color_space = ColorSpace::Rec709;

    let folder_id = proj.alloc_uid();
    proj.add_item(ProjectItem::Folder(FolderItem {
        id: folder_id,
        name: "Comps".to_string(),
        children: Vec::new(),
        comment: String::new(),
        label: 2,
    }));

    let comp_id = proj.create_comp("Exchange Comp", 1280, 720, FrameRate::FPS_24, 5.0);
    let mut solid = Layer::new_solid(proj.alloc_uid(), "Plate", 1280, 720, [0.3, 0.5, 0.8, 1.0], 5.0);
    solid.transform.position.add_keyframe(0.0, PropValue::Vec3([320.0, 360.0, 0.0]));
    solid.transform.position.add_keyframe(2.5, PropValue::Vec3([960.0, 360.0, 0.0]));

    let eff_uid = proj.alloc_uid();
    let mut next_p = proj.next_uid;
    let glow = instantiate_effect(eff_uid, &mut next_p, "ec.stylize.glow").unwrap();
    proj.next_uid = next_p;
    solid.effects.push(glow);

    let title = Layer::new_text(proj.alloc_uid(), "Title", "AE EXCHANGE", 1280, 720, 5.0);
    if let Some(c) = proj.comp_by_id_mut(comp_id) {
        c.markers.push(Marker::new(1.0, "Section A"));
        c.layers = vec![title, solid];
    }

    // 1. Binary `.aep` RIFX round-trip
    let aep_exp = export_aep(&proj);
    assert_eq!(&aep_exp.bytes[0..4], b"RIFX", "Binary .aep must start with RIFX");
    assert_eq!(&aep_exp.bytes[8..12], b"Egg!", "Binary .aep must declare Egg! form type");
    assert!(aep_exp.converted_layers >= 2);
    assert!(aep_exp.converted_effects >= 1);

    let aep_imp = import_aep(&aep_exp.bytes).expect("import_aep failed");
    assert_eq!(aep_imp.project.name, "AEP Exchange Show");
    assert_eq!(aep_imp.project.bits_per_channel, 16);
    let imp_comp = aep_imp.project.comp_by_name("Exchange Comp").expect("Comp missing after .aep import");
    assert_eq!(imp_comp.width, 1280);
    assert_eq!(imp_comp.height, 720);
    assert_eq!(imp_comp.layers.len(), 2);
    let imp_plate = imp_comp.layer_by_name("Plate").expect("Plate missing");
    assert_eq!(imp_plate.effects.len(), 1);
    assert_eq!(imp_plate.effects[0].effect_id, "ec.stylize.glow");

    // 2. XML `.aepx` round-trip
    let (rifx_tree, _) = export_aep_rifx(&proj);
    let xml = write_aepx(&rifx_tree);
    assert!(xml.contains("RIFX") || xml.contains("AfterEffectsProject"));

    let aepx_imp = import_aepx(&xml).expect("import_aepx failed");
    assert_eq!(aepx_imp.project.name, "AEP Exchange Show");
    let xml_comp = aepx_imp.project.comp_by_name("Exchange Comp").expect("Comp missing after .aepx import");
    assert_eq!(xml_comp.layers.len(), 2);
    assert_eq!(aepx_imp.converted_effects, 1);
}

#[test]
fn js_expressions_and_extendscript_jsx_with_scriptui() {
    let mut proj = Project::new("Expression Lab");
    let comp_id = proj.create_comp("Expr Comp", 1920, 1080, FrameRate::FPS_30, 6.0);

    let mut driver = Layer::new_solid(proj.alloc_uid(), "Driver", 400, 400, [1.0, 0.2, 0.2, 1.0], 6.0);
    driver.transform.opacity.value = PropValue::Scalar(77.0);

    let mut target = Layer::new_solid(proj.alloc_uid(), "Target", 400, 400, [0.2, 0.8, 1.0, 1.0], 6.0);
    target.transform.position.value = PropValue::Vec3([100.0, 200.0, 0.0]);
    target.transform.opacity.add_keyframe(0.0, PropValue::Scalar(0.0));
    target.transform.opacity.add_keyframe(1.0, PropValue::Scalar(100.0));

    if let Some(c) = proj.comp_by_id_mut(comp_id) {
        c.layers = vec![target.clone(), driver];
    }

    let comp = proj.comp_by_id(comp_id).unwrap();
    let layer = comp.layer_by_name("Target").unwrap();

    // 1. wiggle(freq, amp)
    let w1 = evaluate_expression("wiggle(3, 25)", &proj, comp, layer, &layer.transform.position, 0.5)
        .expect("wiggle failed");
    let w2 = evaluate_expression("wiggle(3, 25)", &proj, comp, layer, &layer.transform.position, 1.25)
        .expect("wiggle failed");
    let w1_repeat = evaluate_expression("wiggle(3, 25)", &proj, comp, layer, &layer.transform.position, 0.5)
        .expect("wiggle deterministic repeat");
    assert_eq!(w1, w1_repeat, "wiggle must be deterministic at same time");
    assert_ne!(w1, w2, "wiggle should animate across time");

    // 2. loopOut("cycle") & loopOut("pingpong")
    let cyc = evaluate_expression(r#"loopOut("cycle")"#, &proj, comp, layer, &layer.transform.opacity, 1.25)
        .expect("loopOut cycle failed");
    assert!((cyc.as_f64().unwrap() - 25.0).abs() < 1.0, "Expected ~25.0 at t=1.25 cycle, got {cyc:?}");

    let pp = evaluate_expression(r#"loopOut("pingpong")"#, &proj, comp, layer, &layer.transform.opacity, 1.25)
        .expect("loopOut pingpong failed");
    assert!((pp.as_f64().unwrap() - 75.0).abs() < 1.0, "Expected ~75.0 at t=1.25 pingpong, got {pp:?}");

    // 3. value + [10, 20]
    let vec_add = evaluate_expression("value + [10, 20]", &proj, comp, layer, &layer.transform.position, 0.0)
        .expect("value + [10, 20] failed");
    let v = vec_add.as_vec3().unwrap();
    assert!((v[0] - 110.0).abs() < 1e-6 && (v[1] - 220.0).abs() < 1e-6);

    // 4. thisComp.layer("Driver").transform.opacity
    let cross = evaluate_expression(
        r#"thisComp.layer("Driver").transform.opacity"#,
        &proj,
        comp,
        layer,
        &layer.transform.opacity,
        0.5,
    )
    .expect("thisComp.layer lookup failed");
    assert!((cross.as_f64().unwrap() - 77.0).abs() < 1e-6);

    // 5. propertyGroup
    let pg = evaluate_expression(
        "thisProperty.propertyGroup(1).name == 'Transform' ? 42 : 0",
        &proj,
        comp,
        layer,
        &layer.transform.opacity,
        0.5,
    )
    .expect("propertyGroup failed");
    assert!((pg.as_f64().unwrap() - 42.0).abs() < 1e-6);

    // 6. linear & ease
    let lin = evaluate_expression("linear(time, 0, 2, 0, 100)", &proj, comp, layer, &layer.transform.opacity, 1.0)
        .expect("linear failed");
    assert!((lin.as_f64().unwrap() - 50.0).abs() < 1e-6);

    let eas = evaluate_expression("ease(time, 0, 2, 0, 100)", &proj, comp, layer, &layer.transform.opacity, 0.5)
        .expect("ease failed");
    let eas_val = eas.as_f64().unwrap();
    assert!(eas_val > 5.0 && eas_val < 25.0, "Expected smoothstep ease < linear(25), got {eas_val}");

    // 7. ExtendScript `.jsx` creating layers & ScriptUI windows
    let jsx = r#"
        app.beginUndoGroup("JSX E2E Rig");
        var c = app.project.items.addComp("JSX Comp", 1280, 720, 1.0, 4.0, 30);
        c.layers.addSolid([0.1, 0.3, 0.6], "JSX BG", 1280, 720, 1.0, 4.0);
        c.layers.addText("JSX Headline");
        c.layers.addNull(4.0);

        var pal = new Window("palette", "E2E Rig Panel", undefined, { resizeable: true });
        var btn = pal.add("button", undefined, "Build");
        var clicks = 0;
        btn.onClick = function() { clicks += 1; };
        pal.show();
        btn.notify("onClick");

        var dlg = new Window("dialog { text: 'Confirm', ok: Button { text: 'OK' } }");
        dlg.show();
        app.endUndoGroup();
        JSON.stringify({ layers: c.numLayers, clicks: clicks });
    "#;
    let io = IoPolicy::unrestricted();
    let sres = run_script(jsx, &mut proj, &io, None).expect("run_script failed");
    let parsed: serde_json::Value = serde_json::from_str(sres.return_value.as_str().unwrap()).unwrap();
    assert_eq!(parsed["layers"], 3.0);
    assert_eq!(parsed["clicks"], 1.0);
    assert_eq!(sres.windows.len(), 2);
    assert_eq!(sres.windows[0].title, "E2E Rig Panel");
    assert!(proj.comp_by_name("JSX Comp").is_some());
    assert_eq!(proj.comp_by_name("JSX Comp").unwrap().layers.len(), 3);
}

#[test]
fn render_queue_execution_source_protection_and_duplicate_destination_rejection() {
    let tmp = fresh_temp_dir("render_queue");
    let proj_file = tmp.join("project.ecproj");
    let footage_file = tmp.join("plate_source.png");
    fs::write(&proj_file, b"{}").unwrap();
    fs::write(&footage_file, b"fake_source").unwrap();

    let mut proj = Project::new("RQ Safety");
    proj.file_path = Some(proj_file.clone());
    let foot_id = proj.alloc_uid();
    proj.add_item(ProjectItem::Footage(FootageItem::new(
        foot_id,
        "Plate Source",
        &footage_file,
        FootageKind::Still,
    )));
    let comp_id = proj.create_comp("RQ Comp", 64, 64, FrameRate::FPS_30, 0.1);
    let solid = Layer::new_solid(proj.alloc_uid(), "Red", 64, 64, [0.9, 0.2, 0.1, 1.0], 0.1);
    proj.comp_by_id_mut(comp_id).unwrap().layers.push(solid);

    // 1. Refuse overwriting footage file & project file
    let rq_hit_footage = RenderQueueItem::new(proj.alloc_uid(), comp_id, &footage_file, OutputFormat::H264Mp4);
    let rq_hit_proj = RenderQueueItem::new(proj.alloc_uid(), comp_id, &proj_file, OutputFormat::H264Mp4);
    let id_foot = rq_hit_footage.id;
    let id_proj = rq_hit_proj.id;
    proj.render_queue.push(rq_hit_footage);
    proj.render_queue.push(rq_hit_proj);

    // 2. Duplicate destination across two items
    let dup_out = tmp.join("duplicate_out.mp4");
    let rq_dup_a = RenderQueueItem::new(proj.alloc_uid(), comp_id, &dup_out, OutputFormat::H264Mp4);
    let rq_dup_b = RenderQueueItem::new(proj.alloc_uid(), comp_id, &dup_out, OutputFormat::H264Mp4);
    let id_dup_b = rq_dup_b.id;
    proj.render_queue.push(rq_dup_a);
    proj.render_queue.push(rq_dup_b);

    // 3. Clean valid output item
    let clean_out = tmp.join("clean_render.mp4");
    let rq_ok = RenderQueueItem::new(proj.alloc_uid(), comp_id, &clean_out, OutputFormat::H264Mp4);
    let id_ok = rq_ok.id;
    proj.render_queue.push(rq_ok);

    let conflicts = check_queue_conflicts(&proj, Some(&tmp));
    assert!(conflicts.contains_key(&id_foot), "Source protection must block overwriting footage");
    assert!(conflicts.contains_key(&id_proj), "Source protection must block overwriting project file");
    assert!(conflicts.contains_key(&id_dup_b), "Duplicate destination must be rejected");
    assert!(!conflicts.contains_key(&id_ok), "Valid distinct destination must pass preflight");

    let mut progress_events = 0usize;
    let summary = run_render_queue(
        &mut proj,
        &RenderQueueOptions {
            io_policy: IoPolicy::unrestricted(),
            allow_missing: true,
            base_dir: Some(tmp.clone()),
            ..RenderQueueOptions::default()
        },
        |_cid, _t| RenderFrame::from_image(ImageF32::filled(64, 64, [0.8, 0.3, 0.2, 1.0])),
        |_p| progress_events += 1,
    );

    assert!(summary.failed_items.iter().any(|(id, _)| *id == id_foot));
    assert!(summary.failed_items.iter().any(|(id, _)| *id == id_proj));
    assert!(summary.failed_items.iter().any(|(id, _)| *id == id_dup_b));
    assert!(summary.completed_items.contains(&id_ok));
    assert!(progress_events >= 1);

    // Confirm protected files were untouched and clean output is a valid MP4
    assert_eq!(fs::read(&footage_file).unwrap(), b"fake_source");
    assert_eq!(fs::read(&proj_file).unwrap(), b"{}");
    let rendered = fs::read(&clean_out).expect("clean_render.mp4 not written");
    assert_eq!(&rendered[4..8], b"ftyp");
    assert_eq!(
        proj.render_queue.iter().find(|r| r.id == id_ok).unwrap().status,
        RenderStatus::Done
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn all_38_blend_modes_9_layer_styles_7_mask_modes_4_track_mattes_puppet_and_3d_shadows() {
    // 1. All 38 Blend Modes
    assert_eq!(BlendMode::ALL.len(), 38);
    let base = ImageF32::filled(16, 16, [0.35, 0.55, 0.75, 0.85]);
    let top = ImageF32::filled(16, 16, [0.85, 0.40, 0.20, 0.70]);
    for &mode in &BlendMode::ALL {
        let mut dst = base.clone();
        composite_image_blend(&mut dst, &top, mode, 0.85, 7);
        assert!(
            dst.data.iter().all(|v| v.is_finite()),
            "BlendMode {:?} produced non-finite pixel",
            mode
        );
    }

    // 2. All 9 Layer Styles
    let mut square = ImageF32::new(32, 32);
    for y in 8..24 {
        for x in 8..24 {
            square.set_pixel(x, y, [0.3, 0.6, 0.9, 1.0]);
        }
    }
    let prop_s = |id: u64, v: f64| Property::new(id, "p", "p", PropValue::Scalar(v));
    let prop_c = |id: u64, c: [f64; 4]| Property::new(id, "c", "c", PropValue::Color(c));
    let all_9_styles = vec![
        LayerStyle::DropShadow {
            enabled: true,
            blend_mode: BlendMode::Multiply,
            color: prop_c(1, [0.0, 0.0, 0.0, 1.0]),
            opacity: prop_s(2, 75.0),
            use_global_light: true,
            angle: prop_s(3, 120.0),
            distance: prop_s(4, 4.0),
            spread: prop_s(5, 10.0),
            size: prop_s(6, 4.0),
            noise: prop_s(7, 0.0),
            layer_knocks_out: true,
        },
        LayerStyle::InnerShadow {
            enabled: true,
            blend_mode: BlendMode::Multiply,
            color: prop_c(10, [0.0, 0.0, 0.0, 1.0]),
            opacity: prop_s(11, 75.0),
            use_global_light: true,
            angle: prop_s(12, 120.0),
            distance: prop_s(13, 3.0),
            choke: prop_s(14, 10.0),
            size: prop_s(15, 4.0),
            noise: prop_s(16, 0.0),
        },
        LayerStyle::OuterGlow {
            enabled: true,
            blend_mode: BlendMode::Screen,
            opacity: prop_s(20, 80.0),
            noise: prop_s(21, 0.0),
            color: prop_c(22, [1.0, 0.9, 0.3, 1.0]),
            technique: GlowTechnique::Softer,
            spread: prop_s(23, 15.0),
            size: prop_s(24, 5.0),
            range: prop_s(25, 50.0),
            jitter: prop_s(26, 0.0),
        },
        LayerStyle::InnerGlow {
            enabled: true,
            blend_mode: BlendMode::Screen,
            opacity: prop_s(30, 80.0),
            noise: prop_s(31, 0.0),
            color: prop_c(32, [1.0, 0.8, 0.4, 1.0]),
            technique: GlowTechnique::Softer,
            source: GlowSource::Edge,
            choke: prop_s(33, 10.0),
            size: prop_s(34, 4.0),
            range: prop_s(35, 50.0),
            jitter: prop_s(36, 0.0),
        },
        LayerStyle::BevelEmboss {
            enabled: true,
            style: BevelStyle::InnerBevel,
            technique: BevelTechnique::Smooth,
            depth: prop_s(40, 150.0),
            direction_up: true,
            size: prop_s(41, 4.0),
            soften: prop_s(42, 1.0),
            use_global_light: true,
            angle: prop_s(43, 120.0),
            altitude: prop_s(44, 30.0),
            highlight_mode: BlendMode::Screen,
            highlight_color: prop_c(45, [1.0, 1.0, 1.0, 1.0]),
            highlight_opacity: prop_s(46, 75.0),
            shadow_mode: BlendMode::Multiply,
            shadow_color: prop_c(47, [0.0, 0.0, 0.0, 1.0]),
            shadow_opacity: prop_s(48, 75.0),
        },
        LayerStyle::Satin {
            enabled: true,
            blend_mode: BlendMode::Multiply,
            color: prop_c(50, [0.2, 0.0, 0.3, 1.0]),
            opacity: prop_s(51, 60.0),
            angle: prop_s(52, 45.0),
            distance: prop_s(53, 4.0),
            size: prop_s(54, 4.0),
            invert: false,
        },
        LayerStyle::ColorOverlay {
            enabled: true,
            blend_mode: BlendMode::Normal,
            color: prop_c(60, [1.0, 0.2, 0.1, 1.0]),
            opacity: prop_s(61, 80.0),
        },
        LayerStyle::GradientOverlay {
            enabled: true,
            blend_mode: BlendMode::Normal,
            opacity: prop_s(70, 90.0),
            kind: GradientKind::Linear,
            stops: vec![
                GradientStop { offset: 0.0, color: [1.0, 0.0, 0.0, 1.0] },
                GradientStop { offset: 1.0, color: [0.0, 0.0, 1.0, 1.0] },
            ],
            angle: prop_s(71, 90.0),
            scale: prop_s(72, 100.0),
            offset: Property::new(73, "offset", "offset", PropValue::Vec2([0.0, 0.0])),
            reverse: false,
            align_with_layer: true,
        },
        LayerStyle::Stroke {
            enabled: true,
            blend_mode: BlendMode::Normal,
            color: prop_c(80, [1.0, 1.0, 0.0, 1.0]),
            size: prop_s(81, 3.0),
            position: StrokePosition::Outside,
            opacity: prop_s(82, 100.0),
        },
    ];
    assert_eq!(all_9_styles.len(), 9);
    for style in &all_9_styles {
        let styled = apply_layer_styles(&square, std::slice::from_ref(style), GlobalLight::default(), 0.0);
        assert!(styled.data.iter().all(|v| v.is_finite()), "Style {} non-finite", style.name());
        assert_ne!(styled.data, square.data, "Style {} had no visible effect", style.name());
    }

    // 3. All 7 Mask Modes
    let all_7_mask_modes = [
        MaskMode::None,
        MaskMode::Add,
        MaskMode::Subtract,
        MaskMode::Intersect,
        MaskMode::Lighten,
        MaskMode::Darken,
        MaskMode::Difference,
    ];
    for mode in all_7_mask_modes {
        let mut m1 = Mask::new(100, "M1", BezierPath::rect(4.0, 4.0, 16.0, 16.0));
        m1.mode = MaskMode::Add;
        let mut m2 = Mask::new(200, "M2", BezierPath::rect(12.0, 12.0, 16.0, 16.0));
        m2.mode = mode;

        let mut img = ImageF32::filled(32, 32, [1.0, 1.0, 1.0, 1.0]);
        apply_masks_to_image(&mut img, &[m1, m2], 0.0);
        assert!(img.data.iter().all(|v| v.is_finite()), "MaskMode {:?} non-finite", mode);
    }

    // 4. All 4 Track Matte modes
    let mut matte = ImageF32::new(16, 16);
    for y in 0..16 {
        for x in 0..16 {
            if x < 8 {
                matte.set_pixel(x, y, [0.9, 0.9, 0.9, 0.8]);
            } else {
                matte.set_pixel(x, y, [0.1, 0.1, 0.1, 0.2]);
            }
        }
    }
    for tt in [
        TrackMatteType::Alpha,
        TrackMatteType::AlphaInverted,
        TrackMatteType::Luma,
        TrackMatteType::LumaInverted,
    ] {
        let mut target = ImageF32::filled(16, 16, [1.0, 0.5, 0.2, 1.0]);
        apply_track_matte(&mut target, &matte, tt);
        assert!(target.data.iter().all(|v| v.is_finite()));
        let left_a = target.get_pixel(2, 8)[3];
        let right_a = target.get_pixel(12, 8)[3];
        match tt {
            TrackMatteType::Alpha | TrackMatteType::Luma => assert!(left_a > right_a),
            TrackMatteType::AlphaInverted | TrackMatteType::LumaInverted => assert!(left_a < right_a),
            TrackMatteType::None => unreachable!(),
        }
    }

    // 5. Puppet Pin Deformation
    let (verts, tris) = generate_mesh_from_image(&square, 8, 2.0);
    assert!(!verts.is_empty() && !tris.is_empty());
    let pin1 = PuppetPin::new(1, "Anchor", PuppetPinKind::Position, [10.0, 16.0]);
    let mut pin2 = PuppetPin::new(2, "Pull", PuppetPinKind::Position, [22.0, 16.0]);
    pin2.position.value = PropValue::Vec2([27.0, 12.0]);
    let pin3 = PuppetPin::new(3, "Starch", PuppetPinKind::Starch, [16.0, 16.0]);
    let mesh = PuppetMesh {
        enabled: true,
        expansion: 2.0,
        density: 8,
        vertices: verts,
        triangles: tris,
        pins: vec![pin1, pin2, pin3],
    };
    let deformed = deform_image_with_puppet(&square, &mesh, 0.0);
    assert!(deformed.data.iter().all(|v| v.is_finite()));
    assert_ne!(deformed.data, square.data, "Puppet deformation must displace silhouette");

    // 6. 3D Soft Ray-Traced Shadows (casting shadows vs disabled shadows)
    let mut sess_shadows = StudioSession::with_showcase(ShowcaseKind::Scene3DShadows);
    let comp_id = sess_shadows.active_comp().unwrap().id;
    let opts = RenderOptions {
        resolution_scale: 0.15,
        ..RenderOptions::default()
    };
    let with_shadows = sess_shadows.render_frame_at(comp_id, 1.2, &opts).unwrap();

    // Disable casts_shadows on all lights and re-render
    if let Some(comp) = sess_shadows.project.comp_by_id_mut(comp_id) {
        for layer in &mut comp.layers {
            if layer.kind == LayerKind::Light
                && let Some(ref mut l) = layer.light
            {
                l.casts_shadows.value = PropValue::Bool(false);
            }
        }
    }
    let without_shadows = sess_shadows.render_frame_at(comp_id, 1.2, &opts).unwrap();

    assert!(with_shadows.color.data.iter().all(|v| v.is_finite()));
    let lum_sum = |img: &ImageF32| -> f64 {
        img.data
            .chunks_exact(4)
            .map(|p| (0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]) as f64)
            .sum()
    };
    assert!(
        lum_sum(&with_shadows.color) < lum_sum(&without_shadows.color) - 1.0,
        "3D soft ray-traced shadows must measurably darken shadowed pixels"
    );
}
