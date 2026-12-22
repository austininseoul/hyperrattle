//! 3D Channel effects (9 built-in 32-bit float HDR AOV/Z-depth/Cryptomatte effects: `ec.3d.*`).

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::f32::consts::TAU;

use crate::effects::types::{
    EffectContext, EffectParamSpec, EffectSpec, param_bool, param_color, param_f32, param_i32,
    param_str, param_vec2,
};
use crate::model::{ImageF32, PropValue};

const CAT: &str = "3D Channel";

fn make_spec(id: &str, name: &str, supports_gpu: bool, params: Vec<EffectParamSpec>) -> EffectSpec {
    EffectSpec {
        id: id.to_string(),
        name: name.to_string(),
        category: CAT.to_string(),
        supports_gpu,
        supports_32bpc: true,
        is_audio: false,
        params,
    }
}

/// Returns all 9 3D Channel effect specifications.
pub fn specs() -> Vec<EffectSpec> {
    vec![
        make_spec(
            "ec.3d.channelextract",
            "3D Channel Extract",
            true,
            vec![
                EffectParamSpec::popup(
                    "channel",
                    "3D Channel",
                    0,
                    &[
                        "Z-Depth",
                        "Object ID",
                        "Normal X",
                        "Normal Y",
                        "Normal Z",
                        "Normal RGB",
                    ],
                ),
                EffectParamSpec::slider("black_point", "Black Point", 0.0, -10000.0, 10000.0, ""),
                EffectParamSpec::slider("white_point", "White Point", 100.0, -10000.0, 10000.0, ""),
                EffectParamSpec::checkbox("invert", "Invert", false),
                EffectParamSpec::popup("mapping", "Mapping", 0, &["Linear", "Logarithmic", "Smoothstep"]),
                EffectParamSpec::text("custom_channel", "Custom EXR Channel", ""),
            ],
        ),
        make_spec(
            "ec.3d.instance3d",
            "3D Layer Instance",
            false,
            vec![EffectParamSpec::layer_ref("source_layer", "Source 3D Layer")],
        ),
        make_spec(
            "ec.3d.cryptomatte",
            "Cryptomatte",
            true,
            vec![
                EffectParamSpec::text("matte_list", "Matte List", ""),
                EffectParamSpec::point2d("pick_point", "Pick Point", 0.0, 0.0),
                EffectParamSpec::popup(
                    "output_mode",
                    "Output",
                    0,
                    &["RGBA (Premultiplied)", "Matte Only", "Selection Overlay", "Colors"],
                ),
                EffectParamSpec::checkbox("invert", "Invert", false),
                EffectParamSpec::slider("feather", "Edge Feather", 0.0, 0.0, 50.0, "px"),
            ],
        ),
        make_spec(
            "ec.3d.depthmatte",
            "Depth Matte",
            true,
            vec![
                EffectParamSpec::slider("depth", "Depth", 50.0, -10000.0, 10000.0, ""),
                EffectParamSpec::slider("feather", "Feather", 5.0, 0.0, 5000.0, ""),
                EffectParamSpec::checkbox("invert", "Invert", false),
            ],
        ),
        make_spec(
            "ec.3d.depthoffield",
            "Depth of Field",
            true,
            vec![
                EffectParamSpec::slider("focal_plane", "Focal Plane", 50.0, 0.0, 10000.0, ""),
                EffectParamSpec::slider("max_radius", "Maximum Radius", 8.0, 0.0, 100.0, "px"),
                EffectParamSpec::slider("focal_plane_thickness", "Focal Plane Thickness", 10.0, 0.0, 5000.0, ""),
                EffectParamSpec::slider("aperture_aspect", "Aperture Aspect Ratio", 1.0, 0.25, 4.0, ""),
            ],
        ),
        make_spec(
            "ec.3d.extractor",
            "EXtractoR",
            true,
            vec![
                EffectParamSpec::text("red_channel", "Red Channel", "R"),
                EffectParamSpec::text("green_channel", "Green Channel", "G"),
                EffectParamSpec::text("blue_channel", "Blue Channel", "B"),
                EffectParamSpec::text("alpha_channel", "Alpha Channel", "A"),
                EffectParamSpec::slider("black_point", "Black Point", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("white_point", "White Point", 1.0, -100.0, 100.0, ""),
                EffectParamSpec::checkbox("unmult", "UnMult", false),
                EffectParamSpec::checkbox("invert", "Invert", false),
            ],
        ),
        make_spec(
            "ec.3d.fog3d",
            "Fog 3D",
            true,
            vec![
                EffectParamSpec::slider("fog_start_depth", "Fog Start Depth", 10.0, -10000.0, 10000.0, ""),
                EffectParamSpec::slider("fog_end_depth", "Fog End Depth", 200.0, -10000.0, 10000.0, ""),
                EffectParamSpec::color("fog_color", "Fog Color", [0.85, 0.9, 0.95, 1.0]),
                EffectParamSpec::slider("fog_opacity", "Fog Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("scattering", "Scattering", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::popup("fog_mode", "Falloff", 0, &["Linear", "Exponential", "Exponential Squared"]),
                EffectParamSpec::layer_ref("gradient_layer", "Gradient Layer"),
                EffectParamSpec::checkbox("fog_only", "Fog Only", false),
            ],
        ),
        make_spec(
            "ec.3d.idmatte",
            "ID Matte",
            true,
            vec![
                EffectParamSpec::slider("id_selection", "ID Selection", 1.0, 0.0, 1_000_000.0, ""),
                EffectParamSpec::point2d("aux_point", "Aux Channel Point", 0.0, 0.0),
                EffectParamSpec::slider("feather", "Feather", 0.0, 0.0, 50.0, "px"),
                EffectParamSpec::checkbox("invert", "Invert", false),
                EffectParamSpec::checkbox("use_coverage", "Use Coverage", true),
            ],
        ),
        make_spec(
            "ec.3d.identifier",
            "IDentifier",
            true,
            vec![
                EffectParamSpec::popup("channel", "Channel", 0, &["Object ID", "Depth Quantized"]),
                EffectParamSpec::popup("display", "Display", 0, &["Colors", "Luma", "Alpha", "Raw"]),
                EffectParamSpec::slider("id_scale", "ID Scale", 1.0, 0.01, 1000.0, ""),
            ],
        ),
    ]
}

/// Applies one of the 9 3D Channel effects in 32-bit float HDR.
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() {
        return match effect_id {
            "ec.3d.channelextract"
            | "ec.3d.instance3d"
            | "ec.3d.cryptomatte"
            | "ec.3d.depthmatte"
            | "ec.3d.depthoffield"
            | "ec.3d.extractor"
            | "ec.3d.fog3d"
            | "ec.3d.idmatte"
            | "ec.3d.identifier" => Some(input.clone()),
            _ => None,
        };
    }

    match effect_id {
        "ec.3d.channelextract" => Some(apply_channel_extract(params, input, ctx)),
        "ec.3d.instance3d" => Some(apply_instance_3d(params, input, ctx)),
        "ec.3d.cryptomatte" => Some(apply_cryptomatte(params, input, ctx)),
        "ec.3d.depthmatte" => Some(apply_depth_matte(params, input, ctx)),
        "ec.3d.depthoffield" => Some(apply_depth_of_field(params, input, ctx)),
        "ec.3d.extractor" => Some(apply_extractor(params, input, ctx)),
        "ec.3d.fog3d" => Some(apply_fog_3d(params, input, ctx)),
        "ec.3d.idmatte" => Some(apply_id_matte(params, input, ctx)),
        "ec.3d.identifier" => Some(apply_identifier(params, input, ctx)),
        _ => None,
    }
}

#[inline]
fn luma(px: [f32; 4]) -> f32 {
    0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]
}

#[inline]
fn depth_at(input: &ImageF32, ctx: &EffectContext<'_>, x: u32, y: u32) -> f32 {
    let idx = (y as usize) * (input.width as usize) + (x as usize);
    if let Some(depth) = ctx.frame.depth.as_ref()
        && idx < depth.len()
        && depth[idx].is_finite()
    {
        return depth[idx];
    }
    // Fallback proxy: derive synthetic depth in [0, 100] from pixel luminance when no Z AOV is attached.
    let px = input.get_pixel(x as i32, y as i32);
    (1.0 - luma(px).clamp(0.0, 1.0)) * 100.0
}

#[inline]
fn object_id_at(input: &ImageF32, ctx: &EffectContext<'_>, x: u32, y: u32) -> u32 {
    let idx = (y as usize) * (input.width as usize) + (x as usize);
    if let Some(ids) = ctx.frame.object_ids.as_ref()
        && idx < ids.len()
    {
        return ids[idx];
    }
    // Deterministic quantized color hash fallback when no object_ids AOV is present.
    let px = input.get_pixel(x as i32, y as i32);
    if px[3] <= 0.01 {
        return 0;
    }
    let qr = (px[0].clamp(0.0, 1.0) * 15.0).round() as u32;
    let qg = (px[1].clamp(0.0, 1.0) * 15.0).round() as u32;
    let qb = (px[2].clamp(0.0, 1.0) * 15.0).round() as u32;
    1 + ((qr << 8) | (qg << 4) | qb)
}

#[inline]
fn id_to_color(id: u32) -> [f32; 3] {
    if id == 0 {
        return [0.0, 0.0, 0.0];
    }
    // Golden-ratio hue hash for visually distinct Cryptomatte/ID colors.
    let h = ((id as f64) * 0.618_033_988_749_895).fract() as f32;
    let s = 0.78_f32;
    let v = 0.92_f32;
    let i = (h * 6.0).floor() as i32;
    let f = h * 6.0 - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    match i.rem_euclid(6) {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

fn remap_range(v: f32, black: f32, white: f32, mapping: i32, invert: bool) -> f32 {
    let denom = white - black;
    let mut t = if denom.abs() > 1e-6 { (v - black) / denom } else { 0.0 };
    if mapping == 1 {
        // Logarithmic compression for wide depth ranges
        let s = t.max(0.0);
        t = (1.0 + s * 9.0).log10();
    } else if mapping == 2 {
        let c = t.clamp(0.0, 1.0);
        t = c * c * (3.0 - 2.0 * c);
    }
    if invert { 1.0 - t } else { t }
}

fn blur_alpha_separable(img: &mut ImageF32, radius: f32) {
    let r = radius.round() as i32;
    if r <= 0 || img.is_empty() {
        return;
    }
    let w = img.width as usize;
    let h = img.height as usize;
    let sigma = (radius * 0.5).max(0.5);
    let inv_2s2 = 1.0 / (2.0 * sigma * sigma);
    let mut weights = Vec::with_capacity((2 * r + 1) as usize);
    let mut wsum = 0.0_f32;
    for k in -r..=r {
        let wt = (-(k * k) as f32 * inv_2s2).exp();
        weights.push(wt);
        wsum += wt;
    }
    for wt in &mut weights {
        *wt /= wsum;
    }

    let mut tmp = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0_f32;
            for (ki, &wt) in weights.iter().enumerate() {
                let sx = (x as i32 + ki as i32 - r).clamp(0, w as i32 - 1) as usize;
                acc += img.data[(y * w + sx) * 4 + 3] * wt;
            }
            tmp[y * w + x] = acc;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0_f32;
            for (ki, &wt) in weights.iter().enumerate() {
                let sy = (y as i32 + ki as i32 - r).clamp(0, h as i32 - 1) as usize;
                acc += tmp[sy * w + x] * wt;
            }
            img.data[(y * w + x) * 4 + 3] = acc.clamp(0.0, 1.0);
        }
    }
}

fn apply_channel_extract(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let channel = param_i32(params, "channel", 0);
    let black = param_f32(params, "black_point", 0.0);
    let white = param_f32(params, "white_point", 100.0);
    let invert = param_bool(params, "invert", false);
    let mapping = param_i32(params, "mapping", 0);
    let custom = param_str(params, "custom_channel", "");

    let w = input.width;
    let h = input.height;
    let mut out = ImageF32::new(w, h);

    for y in 0..h {
        for x in 0..w {
            let idx = (y as usize) * (w as usize) + (x as usize);
            let src = input.get_pixel(x as i32, y as i32);
            if !custom.is_empty()
                && let Some(buf) = ctx.frame.extra_channels.get(custom)
                && idx < buf.len()
            {
                let v = remap_range(buf[idx], black, white, mapping, invert);
                out.set_pixel(x, y, [v, v, v, src[3]]);
                continue;
            }
            match channel {
                0 => {
                    let z = depth_at(input, ctx, x, y);
                    let v = remap_range(z, black, white, mapping, invert);
                    out.set_pixel(x, y, [v, v, v, src[3]]);
                }
                1 => {
                    let id = object_id_at(input, ctx, x, y) as f32;
                    let v = remap_range(id, black, white, mapping, invert);
                    out.set_pixel(x, y, [v, v, v, src[3]]);
                }
                2..=4 => {
                    let n = ctx
                        .frame
                        .normals
                        .as_ref()
                        .and_then(|ns| ns.get(idx).copied())
                        .unwrap_or([0.0, 0.0, 1.0]);
                    let comp = n[(channel - 2) as usize] * 0.5 + 0.5;
                    let v = if invert { 1.0 - comp } else { comp };
                    out.set_pixel(x, y, [v, v, v, src[3]]);
                }
                _ => {
                    let n = ctx
                        .frame
                        .normals
                        .as_ref()
                        .and_then(|ns| ns.get(idx).copied())
                        .unwrap_or([0.0, 0.0, 1.0]);
                    let mut rgb = [n[0] * 0.5 + 0.5, n[1] * 0.5 + 0.5, n[2] * 0.5 + 0.5];
                    if invert {
                        rgb = [1.0 - rgb[0], 1.0 - rgb[1], 1.0 - rgb[2]];
                    }
                    out.set_pixel(x, y, [rgb[0], rgb[1], rgb[2], src[3]]);
                }
            }
        }
    }
    out
}

fn apply_instance_3d(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let source_uid = params.get("source_layer").and_then(|v| v.as_layer_ref());
    if let Some(uid) = source_uid
        && let Some(aux) = ctx.aux_layers.get(&uid)
        && !aux.is_empty()
    {
        let resized = if aux.width == input.width && aux.height == input.height {
            aux.clone()
        } else {
            aux.resize_bilinear(input.width, input.height)
        };
        let mut out = input.clone();
        out.blit_over(&resized, 0, 0, 1.0);
        return out;
    }
    input.clone()
}

fn parse_id_list(text: &str) -> Vec<u32> {
    text.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|tok| {
            tok.parse::<u32>().ok().or_else(|| {
                // FNV-1a hash of named matte entry for Cryptomatte-style name lookup.
                let mut hash: u32 = 2_166_136_261;
                for b in tok.bytes() {
                    hash ^= b as u32;
                    hash = hash.wrapping_mul(16_777_619);
                }
                Some(hash)
            })
        })
        .collect()
}

fn apply_cryptomatte(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let matte_list = param_str(params, "matte_list", "");
    let pick = param_vec2(params, "pick_point", [0.0, 0.0]);
    let output_mode = param_i32(params, "output_mode", 0);
    let invert = param_bool(params, "invert", false);
    let feather = param_f32(params, "feather", 0.0).max(0.0);

    let mut target_ids = parse_id_list(matte_list);
    if target_ids.is_empty() {
        let px = (pick[0].round() as i32).clamp(0, input.width as i32 - 1) as u32;
        let py = (pick[1].round() as i32).clamp(0, input.height as i32 - 1) as u32;
        target_ids.push(object_id_at(input, ctx, px, py));
    }

    let w = input.width;
    let h = input.height;
    let mut out = ImageF32::new(w, h);

    for y in 0..h {
        for x in 0..w {
            let src = input.get_pixel(x as i32, y as i32);
            let id = object_id_at(input, ctx, x, y);
            let matched = target_ids.contains(&id);
            let mut m = if matched { 1.0_f32 } else { 0.0_f32 };
            if invert {
                m = 1.0 - m;
            }
            match output_mode {
                1 => out.set_pixel(x, y, [m, m, m, m]),
                2 => {
                    let col = id_to_color(id);
                    let tint = if m > 0.5 { 0.55 } else { 0.15 };
                    out.set_pixel(
                        x,
                        y,
                        [
                            src[0] * (1.0 - tint) + col[0] * tint,
                            src[1] * (1.0 - tint) + col[1] * tint,
                            src[2] * (1.0 - tint) + col[2] * tint,
                            src[3],
                        ],
                    );
                }
                3 => {
                    let col = id_to_color(id);
                    out.set_pixel(x, y, [col[0], col[1], col[2], src[3]]);
                }
                _ => out.set_pixel(x, y, [src[0], src[1], src[2], src[3] * m]),
            }
        }
    }

    if feather > 0.25 && (output_mode == 0 || output_mode == 1) {
        blur_alpha_separable(&mut out, feather);
        if output_mode == 1 {
            for px in out.data.chunks_exact_mut(4) {
                let a = px[3];
                px[0] = a;
                px[1] = a;
                px[2] = a;
            }
        }
    }
    out
}

fn apply_depth_matte(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let depth_cut = param_f32(params, "depth", 50.0);
    let feather = param_f32(params, "feather", 5.0).max(0.0);
    let invert = param_bool(params, "invert", false);

    let w = input.width;
    let h = input.height;
    let mut out = ImageF32::new(w, h);

    for y in 0..h {
        for x in 0..w {
            let src = input.get_pixel(x as i32, y as i32);
            let z = depth_at(input, ctx, x, y);
            let mut m = if feather <= 1e-5 {
                if z <= depth_cut { 1.0 } else { 0.0 }
            } else {
                let t = ((depth_cut + feather * 0.5 - z) / feather).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            };
            if invert {
                m = 1.0 - m;
            }
            out.set_pixel(x, y, [src[0], src[1], src[2], src[3] * m]);
        }
    }
    out
}

fn apply_depth_of_field(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let focal_plane = param_f32(params, "focal_plane", 50.0);
    let max_radius = param_f32(params, "max_radius", 8.0).clamp(0.0, 64.0);
    let thickness = param_f32(params, "focal_plane_thickness", 10.0).max(0.0);
    let aspect = param_f32(params, "aperture_aspect", 1.0).clamp(0.25, 4.0);

    if max_radius <= 0.1 {
        return input.clone();
    }

    let w = input.width;
    let h = input.height;
    let mut out = ImageF32::new(w, h);
    let scale = focal_plane.abs().max(25.0);

    // Precompute Vogel disk offsets for smooth bokeh sampling.
    const SAMPLES: usize = 24;
    let mut disk = [[0.0_f32; 2]; SAMPLES];
    let golden_angle = 2.399_963_2_f32;
    for (i, slot) in disk.iter_mut().enumerate() {
        let r = ((i as f32 + 0.5) / SAMPLES as f32).sqrt();
        let theta = i as f32 * golden_angle;
        *slot = [r * theta.cos(), r * theta.sin()];
    }

    for y in 0..h {
        for x in 0..w {
            let z = depth_at(input, ctx, x, y);
            let dist = ((z - focal_plane).abs() - thickness * 0.5).max(0.0);
            let coc = ((dist / scale).min(1.0)) * max_radius;
            if coc < 0.35 {
                out.set_pixel(x, y, input.get_pixel(x as i32, y as i32));
                continue;
            }

            let mut acc = [0.0_f32; 4];
            let mut wsum = 0.0_f32;
            let center_px = input.get_pixel(x as i32, y as i32);
            acc[0] += center_px[0];
            acc[1] += center_px[1];
            acc[2] += center_px[2];
            acc[3] += center_px[3];
            wsum += 1.0;

            for &[dx, dy] in &disk {
                let sx = x as f32 + dx * coc * aspect;
                let sy = y as f32 + dy * coc;
                let ix = (sx.round() as i32).clamp(0, w as i32 - 1) as u32;
                let iy = (sy.round() as i32).clamp(0, h as i32 - 1) as u32;
                let sz = depth_at(input, ctx, ix, iy);
                // Prevent sharp foreground leaking onto blurry background slightly, allow foreground bleed.
                let s_dist = ((sz - focal_plane).abs() - thickness * 0.5).max(0.0);
                let s_coc = ((s_dist / scale).min(1.0)) * max_radius;
                let wt = if sz < z { (s_coc / coc).clamp(0.15, 1.0) } else { 1.0 };
                let sp = input.sample_bilinear_clamped(sx, sy);
                acc[0] += sp[0] * wt;
                acc[1] += sp[1] * wt;
                acc[2] += sp[2] * wt;
                acc[3] += sp[3] * wt;
                wsum += wt;
            }
            let inv = 1.0 / wsum;
            out.set_pixel(x, y, [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv]);
        }
    }
    out
}

fn read_named_channel(
    name: &str,
    src: [f32; 4],
    idx: usize,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
    x: u32,
    y: u32,
) -> f32 {
    if let Some(buf) = ctx.frame.extra_channels.get(name)
        && idx < buf.len()
    {
        return buf[idx];
    }
    match name.to_ascii_lowercase().as_str() {
        "r" | "red" => src[0],
        "g" | "green" => src[1],
        "b" | "blue" => src[2],
        "a" | "alpha" => src[3],
        "z" | "depth" => depth_at(input, ctx, x, y),
        "id" | "object_id" => object_id_at(input, ctx, x, y) as f32,
        "nx" | "normal.x" => ctx.frame.normals.as_ref().and_then(|n| n.get(idx)).map_or(0.0, |v| v[0]),
        "ny" | "normal.y" => ctx.frame.normals.as_ref().and_then(|n| n.get(idx)).map_or(0.0, |v| v[1]),
        "nz" | "normal.z" => ctx.frame.normals.as_ref().and_then(|n| n.get(idx)).map_or(1.0, |v| v[2]),
        "luma" | "y" => luma(src),
        "0" | "zero" | "off" => 0.0,
        "1" | "one" | "full" => 1.0,
        _ => src[0],
    }
}

fn apply_extractor(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let r_name = param_str(params, "red_channel", "R");
    let g_name = param_str(params, "green_channel", "G");
    let b_name = param_str(params, "blue_channel", "B");
    let a_name = param_str(params, "alpha_channel", "A");
    let black = param_f32(params, "black_point", 0.0);
    let white = param_f32(params, "white_point", 1.0);
    let unmult = param_bool(params, "unmult", false);
    let invert = param_bool(params, "invert", false);

    let w = input.width;
    let h = input.height;
    let mut out = ImageF32::new(w, h);
    let inv_span = if (white - black).abs() > 1e-6 { 1.0 / (white - black) } else { 1.0 };

    for y in 0..h {
        for x in 0..w {
            let idx = (y as usize) * (w as usize) + (x as usize);
            let src = input.get_pixel(x as i32, y as i32);
            let mut r = (read_named_channel(r_name, src, idx, input, ctx, x, y) - black) * inv_span;
            let mut g = (read_named_channel(g_name, src, idx, input, ctx, x, y) - black) * inv_span;
            let mut b = (read_named_channel(b_name, src, idx, input, ctx, x, y) - black) * inv_span;
            let mut a = read_named_channel(a_name, src, idx, input, ctx, x, y).clamp(0.0, 1.0);
            if unmult && a > 1e-6 {
                let inv_a = 1.0 / a;
                r *= inv_a;
                g *= inv_a;
                b *= inv_a;
            }
            if invert {
                r = 1.0 - r;
                g = 1.0 - g;
                b = 1.0 - b;
                a = 1.0 - a;
            }
            out.set_pixel(x, y, [r, g, b, a]);
        }
    }
    out
}

fn apply_fog_3d(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let start_z = param_f32(params, "fog_start_depth", 10.0);
    let end_z = param_f32(params, "fog_end_depth", 200.0);
    let fog_color = param_color(params, "fog_color", [0.85, 0.9, 0.95, 1.0]);
    let opacity = (param_f32(params, "fog_opacity", 100.0) / 100.0).clamp(0.0, 1.0);
    let scattering = (param_f32(params, "scattering", 0.0) / 100.0).clamp(-1.0, 1.0);
    let fog_mode = param_i32(params, "fog_mode", 0);
    let fog_only = param_bool(params, "fog_only", false);
    let grad_layer = params
        .get("gradient_layer")
        .and_then(|v| v.as_layer_ref())
        .and_then(|uid| ctx.aux_layers.get(&uid));

    let w = input.width;
    let h = input.height;
    let mut out = ImageF32::new(w, h);
    let span = (end_z - start_z).max(1e-5);
    let gamma = 2.0_f32.powf(-scattering * 2.0);

    for y in 0..h {
        for x in 0..w {
            let src = input.get_pixel(x as i32, y as i32);
            let z = depth_at(input, ctx, x, y);
            let mut lin = ((z - start_z) / span).clamp(0.0, 1.0);
            if let Some(gl) = grad_layer
                && !gl.is_empty()
            {
                let gx = (x as f32 / w.max(1) as f32) * gl.width as f32;
                let gy = (y as f32 / h.max(1) as f32) * gl.height as f32;
                lin *= luma(gl.sample_bilinear_clamped(gx, gy)).clamp(0.0, 1.0);
            }
            let density = match fog_mode {
                1 => 1.0 - (-lin * 3.0).exp(),
                2 => 1.0 - (-lin * lin * 4.5).exp(),
                _ => lin,
            };
            let f = (density.powf(gamma) * opacity).clamp(0.0, 1.0);
            if fog_only {
                out.set_pixel(x, y, [fog_color[0] * f, fog_color[1] * f, fog_color[2] * f, f]);
            } else {
                out.set_pixel(
                    x,
                    y,
                    [
                        src[0] * (1.0 - f) + fog_color[0] * f,
                        src[1] * (1.0 - f) + fog_color[1] * f,
                        src[2] * (1.0 - f) + fog_color[2] * f,
                        src[3],
                    ],
                );
            }
        }
    }
    out
}

fn apply_id_matte(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let mut target_id = param_f32(params, "id_selection", 1.0).round().max(0.0) as u32;
    let aux_pt = param_vec2(params, "aux_point", [0.0, 0.0]);
    if aux_pt[0] > 0.0 || aux_pt[1] > 0.0 {
        let px = (aux_pt[0].round() as i32).clamp(0, input.width as i32 - 1) as u32;
        let py = (aux_pt[1].round() as i32).clamp(0, input.height as i32 - 1) as u32;
        target_id = object_id_at(input, ctx, px, py);
    }
    let feather = param_f32(params, "feather", 0.0).max(0.0);
    let invert = param_bool(params, "invert", false);
    let use_coverage = param_bool(params, "use_coverage", true);

    let w = input.width;
    let h = input.height;
    let mut out = ImageF32::new(w, h);

    for y in 0..h {
        for x in 0..w {
            let src = input.get_pixel(x as i32, y as i32);
            let id = object_id_at(input, ctx, x, y);
            let mut m = if id == target_id { 1.0_f32 } else { 0.0_f32 };
            if use_coverage {
                // 3x3 coverage antialiasing on ID boundary
                let mut hits = 0.0_f32;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let nx = (x as i32 + dx).clamp(0, w as i32 - 1) as u32;
                        let ny = (y as i32 + dy).clamp(0, h as i32 - 1) as u32;
                        if object_id_at(input, ctx, nx, ny) == target_id {
                            hits += 1.0;
                        }
                    }
                }
                if hits > 0.0 && hits < 9.0 {
                    m = hits / 9.0;
                }
            }
            if invert {
                m = 1.0 - m;
            }
            out.set_pixel(x, y, [src[0], src[1], src[2], src[3] * m]);
        }
    }
    if feather > 0.25 {
        blur_alpha_separable(&mut out, feather);
    }
    out
}

fn apply_identifier(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let channel = param_i32(params, "channel", 0);
    let display = param_i32(params, "display", 0);
    let id_scale = param_f32(params, "id_scale", 1.0).max(1e-4);

    let w = input.width;
    let h = input.height;
    let mut out = ImageF32::new(w, h);

    for y in 0..h {
        for x in 0..w {
            let src = input.get_pixel(x as i32, y as i32);
            let id = if channel == 1 {
                (depth_at(input, ctx, x, y) * id_scale).round().max(0.0) as u32
            } else {
                object_id_at(input, ctx, x, y)
            };

            match display {
                1 => {
                    let v = ((id as f32 * id_scale) % 256.0) / 255.0;
                    out.set_pixel(x, y, [v, v, v, src[3]]);
                }
                2 => {
                    let a = ((id as f32 * id_scale) % 256.0) / 255.0;
                    out.set_pixel(x, y, [src[0], src[1], src[2], a]);
                }
                3 => {
                    let raw = id as f32 * id_scale;
                    let phase = (raw * 0.1 * TAU).sin() * 0.5 + 0.5;
                    out.set_pixel(x, y, [raw, phase, 1.0 - phase, src[3]]);
                }
                _ => {
                    let col = id_to_color(id);
                    out.set_pixel(x, y, [col[0], col[1], col[2], src[3]]);
                }
            }
        }
    }
    out
}
