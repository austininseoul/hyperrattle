//! Obsolete category (9 built-in effects).
//! Exact EffectCraft IDs: `ec.obsolete.basic3d`, `ec.obsolete.basictext`, `ec.key.colorkey`,
//! `ec.obsolete.gaussianlegacy`, `ec.obsolete.lightning`, `ec.key.luma`, `ec.obsolete.pathtext`,
//! `ec.blur.reduceflicker`, `ec.key.spill`.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use crate::model::{ImageF32, PropValue};

use super::types::{EffectContext, EffectParamSpec, EffectSpec};

fn pf32(params: &HashMap<String, PropValue>, keys: &[&str], default: f32) -> f32 {
    for &k in keys {
        if let Some(v) = params.get(k).and_then(|v| v.as_f64()) {
            if v.is_finite() {
                return v as f32;
            }
        }
    }
    default
}

fn pi32(params: &HashMap<String, PropValue>, keys: &[&str], default: i32) -> i32 {
    for &k in keys {
        if let Some(v) = params.get(k).and_then(|v| v.as_i32()) {
            return v;
        }
    }
    default
}

fn pbool(params: &HashMap<String, PropValue>, keys: &[&str], default: bool) -> bool {
    for &k in keys {
        if let Some(v) = params.get(k).and_then(|v| v.as_bool()) {
            return v;
        }
    }
    default
}

fn pcolor(params: &HashMap<String, PropValue>, keys: &[&str], default: [f32; 4]) -> [f32; 4] {
    for &k in keys {
        if let Some(c) = params.get(k).and_then(|v| v.as_color()) {
            return [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32];
        }
    }
    default
}

fn pvec2(params: &HashMap<String, PropValue>, keys: &[&str], default: [f32; 2]) -> [f32; 2] {
    for &k in keys {
        if let Some(v) = params.get(k).and_then(|v| v.as_vec2()) {
            return [v[0] as f32, v[1] as f32];
        }
    }
    default
}

fn pstr<'a>(params: &'a HashMap<String, PropValue>, keys: &[&str], default: &'a str) -> &'a str {
    for &k in keys {
        if let Some(v) = params.get(k).and_then(|v| v.as_str()) {
            return v;
        }
    }
    default
}

fn gaussian_blur_separable(src: &ImageF32, sigma_x: f32, sigma_y: f32, repeat_edge: bool) -> ImageF32 {
    let w = src.width as i32;
    let h = src.height as i32;
    if w == 0 || h == 0 || (sigma_x <= 0.05 && sigma_y <= 0.05) {
        return src.clone();
    }
    let build_kernel = |sigma: f32| -> Vec<f32> {
        if sigma <= 0.05 {
            return vec![1.0];
        }
        let r = (sigma * 3.0).ceil().clamp(1.0, 64.0) as i32;
        let mut k = Vec::with_capacity((2 * r + 1) as usize);
        let inv2s2 = 1.0 / (2.0 * sigma * sigma);
        let mut sum = 0.0_f32;
        for i in -r..=r {
            let v = (-(i * i) as f32 * inv2s2).exp();
            k.push(v);
            sum += v;
        }
        for v in &mut k {
            *v /= sum;
        }
        k
    };

    let kx = build_kernel(sigma_x);
    let rx = (kx.len() as i32 - 1) / 2;
    let mut tmp = ImageF32::new(src.width, src.height);
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0_f32; 4];
            for (i, &wt) in kx.iter().enumerate() {
                let sx = x + i as i32 - rx;
                let p = if repeat_edge { src.get_pixel_clamped(sx, y) } else { src.get_pixel(sx, y) };
                for c in 0..4 {
                    acc[c] += p[c] * wt;
                }
            }
            tmp.set_pixel(x as u32, y as u32, acc);
        }
    }

    let ky = build_kernel(sigma_y);
    let ry = (ky.len() as i32 - 1) / 2;
    let mut out = ImageF32::new(src.width, src.height);
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0_f32; 4];
            for (i, &wt) in ky.iter().enumerate() {
                let sy = y + i as i32 - ry;
                let p = if repeat_edge { tmp.get_pixel_clamped(x, sy) } else { tmp.get_pixel(x, sy) };
                for c in 0..4 {
                    acc[c] += p[c] * wt;
                }
            }
            out.set_pixel(x as u32, y as u32, acc);
        }
    }
    out
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        '0'..='9' => match ch {
            '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
            '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
            '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
            '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
            '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
            '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
            '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
            '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
            '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
            _ => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        },
        _ => [0; 7],
    }
}

fn draw_char_rotated(img: &mut ImageF32, ch: char, cx: f32, cy: f32, angle: f32, size: f32, color: [f32; 4]) {
    let rows = glyph_5x7(ch);
    let cell = (size / 7.0).max(1.0);
    let half_w = cell * 2.5;
    let half_h = cell * 3.5;
    let ca = angle.cos();
    let sa = angle.sin();
    let bound = (half_w.hypot(half_h) + 2.0).ceil() as i32;
    let x0 = (cx as i32 - bound).max(0);
    let x1 = (cx as i32 + bound).min(img.width as i32 - 1);
    let y0 = (cy as i32 - bound).max(0);
    let y1 = (cy as i32 + bound).min(img.height as i32 - 1);

    for py in y0..=y1 {
        for px in x0..=x1 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let lx = dx * ca + dy * sa + half_w;
            let ly = -dx * sa + dy * ca + half_h;
            let col = (lx / cell).floor() as i32;
            let row = (ly / cell).floor() as i32;
            if (0..5).contains(&col) && (0..7).contains(&row) {
                if (rows[row as usize] >> (4 - col)) & 1 != 0 {
                    let d = img.get_pixel(px, py);
                    let a = color[3].clamp(0.0, 1.0);
                    let oa = a + d[3] * (1.0 - a);
                    if oa > 1e-6 {
                        let inv = 1.0 / oa;
                        img.set_pixel(
                            px as u32,
                            py as u32,
                            [
                                (color[0] * a + d[0] * d[3] * (1.0 - a)) * inv,
                                (color[1] * a + d[1] * d[3] * (1.0 - a)) * inv,
                                (color[2] * a + d[2] * d[3] * (1.0 - a)) * inv,
                                oa,
                            ],
                        );
                    }
                }
            }
        }
    }
}

fn hash_f32(n: u32) -> f32 {
    let mut x = n.wrapping_mul(0x27d4_eb2d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 13;
    (x & 0x00FF_FFFF) as f32 / 16_777_215.0
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let c1 = vx * wx + vy * wy;
    if c1 <= 0.0 {
        return wx.hypot(wy);
    }
    let c2 = vx * vx + vy * vy;
    if c2 <= c1 {
        return (px - bx).hypot(py - by);
    }
    let t = c1 / c2.max(1e-6);
    (px - (ax + vx * t)).hypot(py - (ay + vy * t))
}

/// Returns specifications for the Obsolete category (9 effects).
pub fn specs() -> Vec<EffectSpec> {
    vec![
        EffectSpec {
            id: "ec.obsolete.basic3d".to_string(),
            name: "Basic 3D".to_string(),
            category: "Obsolete".to_string(),
            supports_gpu: true,
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::angle("swivel", "Swivel", 0.0),
                EffectParamSpec::angle("tilt", "Tilt", 0.0),
                EffectParamSpec::slider("distance_to_image", "Distance to Image", 0.0, -500.0, 500.0, ""),
                EffectParamSpec::checkbox("specular_highlight", "Specular Highlight", false),
                EffectParamSpec::checkbox("draw_preview_wireframe", "Draw Preview Wireframe", false),
            ],
        },
        EffectSpec {
            id: "ec.obsolete.basictext".to_string(),
            name: "Basic Text".to_string(),
            category: "Obsolete".to_string(),
            supports_gpu: true,
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::text("text", "Text", "RATTLEFX"),
                EffectParamSpec::point2d("position", "Position", 0.5, 0.5),
                EffectParamSpec::color("fill_color", "Fill Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("size", "Size", 48.0, 8.0, 400.0, "px"),
                EffectParamSpec::slider("tracking", "Tracking", 0.0, -10.0, 50.0, ""),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.key.colorkey".to_string(),
            name: "Color Key".to_string(),
            category: "Obsolete".to_string(),
            supports_gpu: true,
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::color("key_color", "Key Color", [0.0, 0.7, 0.15, 1.0]),
                EffectParamSpec::slider("color_tolerance", "Color Tolerance", 20.0, 0.0, 255.0, ""),
                EffectParamSpec::slider("edge_thin", "Edge Thin", 0.0, -5.0, 5.0, "px"),
                EffectParamSpec::slider("edge_feather", "Edge Feather", 1.0, 0.0, 25.0, "px"),
            ],
        },
        EffectSpec {
            id: "ec.obsolete.gaussianlegacy".to_string(),
            name: "Gaussian Blur (Legacy)".to_string(),
            category: "Obsolete".to_string(),
            supports_gpu: true,
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("blurriness", "Blurriness", 10.0, 0.0, 3000.0, ""),
                EffectParamSpec::popup("blur_dimensions", "Blur Dimensions", 0, &["Horizontal and Vertical", "Horizontal", "Vertical"]),
            ],
        },
        EffectSpec {
            id: "ec.obsolete.lightning".to_string(),
            name: "Lightning".to_string(),
            category: "Obsolete".to_string(),
            supports_gpu: true,
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("start_point", "Start Point", 0.15, 0.5),
                EffectParamSpec::point2d("end_point", "End Point", 0.85, 0.5),
                EffectParamSpec::slider("segments", "Segments", 16.0, 2.0, 64.0, ""),
                EffectParamSpec::slider("amplitude", "Amplitude", 35.0, 0.0, 300.0, "px"),
                EffectParamSpec::slider("detail_level", "Detail Level", 2.0, 1.0, 4.0, ""),
                EffectParamSpec::slider("width", "Width", 6.0, 1.0, 80.0, "px"),
                EffectParamSpec::color("outside_color", "Outside Color", [0.35, 0.55, 1.8, 1.0]),
                EffectParamSpec::color("inside_color", "Inside Color", [1.6, 1.8, 2.2, 1.0]),
                EffectParamSpec::slider("speed", "Speed", 6.0, 0.0, 60.0, ""),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.key.luma".to_string(),
            name: "Luma Key".to_string(),
            category: "Obsolete".to_string(),
            supports_gpu: true,
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("key_type", "Key Type", 0, &["Key Out Brighter", "Key Out Darker", "Key Out Similar", "Key Out Dissimilar"]),
                EffectParamSpec::slider("threshold", "Threshold", 128.0, 0.0, 255.0, ""),
                EffectParamSpec::slider("tolerance", "Tolerance", 0.0, 0.0, 255.0, ""),
                EffectParamSpec::slider("edge_thin", "Edge Thin", 0.0, -5.0, 5.0, "px"),
                EffectParamSpec::slider("edge_feather", "Edge Feather", 0.0, 0.0, 25.0, "px"),
            ],
        },
        EffectSpec {
            id: "ec.obsolete.pathtext".to_string(),
            name: "Path Text".to_string(),
            category: "Obsolete".to_string(),
            supports_gpu: true,
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::text("text", "Text", "RATTLEFX PATH"),
                EffectParamSpec::popup("shape_type", "Shape Type", 1, &["Bezier", "Circle", "Loop", "Line"]),
                EffectParamSpec::point2d("vertex_1", "Vertex 1", 0.5, 0.5),
                EffectParamSpec::slider("radius", "Path Radius", 0.28, 0.05, 1.0, ""),
                EffectParamSpec::slider("size", "Size", 36.0, 8.0, 300.0, "px"),
                EffectParamSpec::color("fill_color", "Fill Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("left_margin", "Left Margin", 0.0, -360.0, 360.0, "deg"),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.blur.reduceflicker".to_string(),
            name: "Reduce Interlace Flicker".to_string(),
            category: "Obsolete".to_string(),
            supports_gpu: true,
            supports_32bpc: true,
            is_audio: false,
            params: vec![EffectParamSpec::slider("softness", "Softness", 1.0, 0.0, 10.0, "px")],
        },
        EffectSpec {
            id: "ec.key.spill".to_string(),
            name: "Spill Suppressor".to_string(),
            category: "Obsolete".to_string(),
            supports_gpu: true,
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::color("color_to_suppress", "Color to Suppress", [0.0, 1.0, 0.0, 1.0]),
                EffectParamSpec::slider("color_accuracy", "Color Accuracy", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("suppression", "Suppression", 100.0, 0.0, 100.0, "%"),
            ],
        },
    ]
}

/// Applies Obsolete category effects.
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() {
        return match effect_id {
            "ec.obsolete.basic3d"
            | "ec.obsolete.basictext"
            | "ec.key.colorkey"
            | "ec.obsolete.gaussianlegacy"
            | "ec.obsolete.lightning"
            | "ec.key.luma"
            | "ec.obsolete.pathtext"
            | "ec.blur.reduceflicker"
            | "ec.key.spill" => Some(input.clone()),
            _ => None,
        };
    }

    let w = input.width as f32;
    let h = input.height as f32;

    match effect_id {
        "ec.obsolete.basic3d" => {
            let swivel = pf32(params, &["swivel", "Swivel"], 0.0).to_radians();
            let tilt = pf32(params, &["tilt", "Tilt"], 0.0).to_radians();
            let dist = pf32(params, &["distance_to_image", "Distance to Image"], 0.0);
            let spec = pbool(params, &["specular_highlight", "Specular Highlight"], false);

            // Ray-plane intersection against a 3D card rotated by Y(swivel) * X(tilt)
            let cy = swivel.cos();
            let sy = swivel.sin();
            let cx = tilt.cos();
            let sx = tilt.sin();
            // Card basis vectors in camera space
            let right = [cy, 0.0, -sy];
            let up = [sy * sx, cx, cy * sx];
            let normal = [sy * cx, -sx, cy * cx];
            let focal = w.max(h) * 1.1;
            let plane_z = focal + dist * 2.0;

            let mut out = ImageF32::new(input.width, input.height);
            let light = [0.35_f32, -0.45, 0.82];
            for py in 0..input.height {
                for px in 0..input.width {
                    let rx = px as f32 + 0.5 - w * 0.5;
                    let ry = py as f32 + 0.5 - h * 0.5;
                    let rz = focal;
                    let denom = rx * normal[0] + ry * normal[1] + rz * normal[2];
                    if denom.abs() < 1e-5 {
                        continue;
                    }
                    let t = (plane_z * normal[2]) / denom;
                    if t <= 0.0 {
                        continue;
                    }
                    let hx = rx * t;
                    let hy = ry * t;
                    let hz = rz * t - plane_z;
                    let u = hx * right[0] + hy * right[1] + hz * right[2] + w * 0.5;
                    let v = hx * up[0] + hy * up[1] + hz * up[2] + h * 0.5;
                    if u >= 0.0 && u < w && v >= 0.0 && v < h {
                        let mut p = input.sample_bilinear(u, v);
                        if spec {
                            let ndotl = (normal[0] * light[0] + normal[1] * light[1] + normal[2] * light[2]).abs();
                            let s = ndotl.powf(16.0) * 0.45;
                            p[0] += s;
                            p[1] += s;
                            p[2] += s;
                        }
                        out.set_pixel(px, py, p);
                    }
                }
            }
            Some(out)
        }
        "ec.obsolete.basictext" => {
            let text = pstr(params, &["text", "Text"], "RATTLEFX");
            let raw_pos = pvec2(params, &["position", "Position"], [0.5, 0.5]);
            let fill = pcolor(params, &["fill_color", "Fill Color"], [1.0, 1.0, 1.0, 1.0]);
            let size = pf32(params, &["size", "Size"], 48.0).clamp(8.0, 400.0);
            let tracking = pf32(params, &["tracking", "Tracking"], 0.0);
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let pos = if raw_pos[0].abs() <= 1.0 && raw_pos[1].abs() <= 1.0 {
                [raw_pos[0] * w, raw_pos[1] * h]
            } else {
                raw_pos
            };
            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            let cell = (size / 7.0).max(1.0);
            let adv = cell * (6.2 + tracking * 0.08);
            let total = (text.chars().count() as f32) * adv;
            let start_x = pos[0] - total * 0.5 + adv * 0.5;
            for (i, ch) in text.chars().enumerate() {
                draw_char_rotated(&mut out, ch, start_x + i as f32 * adv, pos[1], 0.0, size, fill);
            }
            Some(out)
        }
        "ec.key.colorkey" => {
            let key = pcolor(params, &["key_color", "Key Color"], [0.0, 0.7, 0.15, 1.0]);
            let tol = (pf32(params, &["color_tolerance", "Color Tolerance"], 20.0) / 255.0).clamp(0.0, 1.0);
            let feather = pf32(params, &["edge_feather", "Edge Feather"], 1.0).max(0.0);
            let mut out = input.clone();
            let soft = (tol * 0.35 + feather * 0.01).max(1e-4);
            for px in out.data.chunks_exact_mut(4) {
                let d = ((px[0] - key[0]).powi(2) + (px[1] - key[1]).powi(2) + (px[2] - key[2]).powi(2)).sqrt() / 1.7320508;
                let matte = ((d - tol) / soft).clamp(0.0, 1.0);
                px[3] *= matte;
            }
            Some(out)
        }
        "ec.obsolete.gaussianlegacy" => {
            let blurriness = pf32(params, &["blurriness", "Blurriness"], 10.0).max(0.0);
            let dims = pi32(params, &["blur_dimensions", "Blur Dimensions"], 0);
            let sigma = blurriness * 0.384;
            let sx = if dims == 2 { 0.0 } else { sigma };
            let sy = if dims == 1 { 0.0 } else { sigma };
            Some(gaussian_blur_separable(input, sx, sy, false))
        }
        "ec.obsolete.lightning" => {
            let raw_s = pvec2(params, &["start_point", "Start Point"], [0.15, 0.5]);
            let raw_e = pvec2(params, &["end_point", "End Point"], [0.85, 0.5]);
            let start = if raw_s[0].abs() <= 1.0 && raw_s[1].abs() <= 1.0 { [raw_s[0] * w, raw_s[1] * h] } else { raw_s };
            let end = if raw_e[0].abs() <= 1.0 && raw_e[1].abs() <= 1.0 { [raw_e[0] * w, raw_e[1] * h] } else { raw_e };
            let segs = pi32(params, &["segments", "Segments"], 16).clamp(2, 64) as usize;
            let amp = pf32(params, &["amplitude", "Amplitude"], 35.0);
            let width = pf32(params, &["width", "Width"], 6.0).max(1.0);
            let outer = pcolor(params, &["outside_color", "Outside Color"], [0.35, 0.55, 1.8, 1.0]);
            let inner = pcolor(params, &["inside_color", "Inside Color"], [1.6, 1.8, 2.2, 1.0]);
            let speed = pf32(params, &["speed", "Speed"], 6.0);
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let frame_seed = ((ctx.time as f32 * speed).floor() as u32).wrapping_add(ctx.seed as u32);
            let dx = end[0] - start[0];
            let dy = end[1] - start[1];
            let len = dx.hypot(dy).max(1.0);
            let nx = -dy / len;
            let ny = dx / len;

            let mut pts = Vec::with_capacity(segs + 1);
            for i in 0..=segs {
                let t = i as f32 / segs as f32;
                let env = (t * std::f32::consts::PI).sin();
                let jitter = (hash_f32(frame_seed.wrapping_mul(37).wrapping_add(i as u32)) - 0.5) * 2.0 * amp * env;
                pts.push([start[0] + dx * t + nx * jitter, start[1] + dy * t + ny * jitter]);
            }

            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            for py in 0..input.height {
                for px in 0..input.width {
                    let mut min_d = f32::INFINITY;
                    for seg in pts.windows(2) {
                        let d = dist_to_segment(px as f32 + 0.5, py as f32 + 0.5, seg[0][0], seg[0][1], seg[1][0], seg[1][1]);
                        if d < min_d {
                            min_d = d;
                        }
                    }
                    let glow = (-min_d / (width * 2.2)).exp();
                    let core = (-min_d / (width * 0.45)).exp();
                    if glow > 0.004 {
                        let mut p = out.get_pixel(px as i32, py as i32);
                        p[0] += outer[0] * glow + inner[0] * core;
                        p[1] += outer[1] * glow + inner[1] * core;
                        p[2] += outer[2] * glow + inner[2] * core;
                        p[3] = (p[3] + glow).clamp(0.0, 1.0);
                        out.set_pixel(px, py, p);
                    }
                }
            }
            Some(out)
        }
        "ec.key.luma" => {
            // Exact Rec. 601 luminance matching effects-parity.md
            let key_type = pi32(params, &["key_type", "Key Type"], 0);
            let threshold = (pf32(params, &["threshold", "Threshold"], 128.0) / 255.0).clamp(0.0, 1.0);
            let tolerance = (pf32(params, &["tolerance", "Tolerance"], 0.0) / 255.0).clamp(0.0, 1.0);
            let feather = (pf32(params, &["edge_feather", "Edge Feather"], 0.0) / 255.0).max(0.0);

            let mut out = input.clone();
            for px in out.data.chunks_exact_mut(4) {
                let y601 = 0.299 * px[0] + 0.587 * px[1] + 0.114 * px[2];
                let keep = match key_type {
                    0 => {
                        // Key Out Brighter (hard cut at Threshold unless feather > 0)
                        if feather <= 1e-6 {
                            if y601 >= threshold { 0.0 } else { 1.0 }
                        } else {
                            ((threshold - y601) / feather + 0.5).clamp(0.0, 1.0)
                        }
                    }
                    1 => {
                        // Key Out Darker
                        if feather <= 1e-6 {
                            if y601 <= threshold { 0.0 } else { 1.0 }
                        } else {
                            ((y601 - threshold) / feather + 0.5).clamp(0.0, 1.0)
                        }
                    }
                    2 => {
                        // Key Out Similar
                        let d = (y601 - threshold).abs();
                        if feather <= 1e-6 {
                            if d <= tolerance { 0.0 } else { 1.0 }
                        } else {
                            ((d - tolerance) / feather).clamp(0.0, 1.0)
                        }
                    }
                    _ => {
                        // Key Out Dissimilar
                        let d = (y601 - threshold).abs();
                        if feather <= 1e-6 {
                            if d > tolerance { 0.0 } else { 1.0 }
                        } else {
                            (1.0 - (d - tolerance) / feather).clamp(0.0, 1.0)
                        }
                    }
                };
                px[3] *= keep;
            }
            Some(out)
        }
        "ec.obsolete.pathtext" => {
            let text = pstr(params, &["text", "Text"], "RATTLEFX PATH");
            let shape = pi32(params, &["shape_type", "Shape Type"], 1);
            let raw_c = pvec2(params, &["vertex_1", "Vertex 1"], [0.5, 0.5]);
            let center = if raw_c[0].abs() <= 1.0 && raw_c[1].abs() <= 1.0 { [raw_c[0] * w, raw_c[1] * h] } else { raw_c };
            let rad_frac = pf32(params, &["radius", "Path Radius"], 0.28);
            let radius = if rad_frac <= 2.0 { rad_frac * w.min(h) } else { rad_frac };
            let size = pf32(params, &["size", "Size"], 36.0).clamp(8.0, 300.0);
            let fill = pcolor(params, &["fill_color", "Fill Color"], [1.0, 1.0, 1.0, 1.0]);
            let margin_rad = pf32(params, &["left_margin", "Left Margin"], 0.0).to_radians();
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            let chars: Vec<char> = text.chars().collect();
            let n = chars.len().max(1);
            for (i, &ch) in chars.iter().enumerate() {
                let t = i as f32 / n as f32;
                let (cx, cy, ang) = match shape {
                    3 => {
                        // Straight line
                        let span = radius * 2.0;
                        (center[0] - radius + t * span, center[1], 0.0)
                    }
                    0 => {
                        // Wave / Bezier arc
                        let x = center[0] - radius + t * radius * 2.0;
                        let y = center[1] - (t * std::f32::consts::PI).sin() * radius * 0.6;
                        let slope = -(t * std::f32::consts::PI).cos() * std::f32::consts::PI * 0.3;
                        (x, y, slope.atan())
                    }
                    _ => {
                        // Circle / Loop
                        let theta = margin_rad - std::f32::consts::FRAC_PI_2 + t * std::f32::consts::TAU;
                        (center[0] + theta.cos() * radius, center[1] + theta.sin() * radius, theta + std::f32::consts::FRAC_PI_2)
                    }
                };
                draw_char_rotated(&mut out, ch, cx, cy, ang, size, fill);
            }
            Some(out)
        }
        "ec.blur.reduceflicker" => {
            let softness = pf32(params, &["softness", "Softness"], 1.0).clamp(0.0, 10.0);
            Some(gaussian_blur_separable(input, 0.0, softness * 0.6, true))
        }
        "ec.key.spill" => {
            let key = pcolor(params, &["color_to_suppress", "Color to Suppress"], [0.0, 1.0, 0.0, 1.0]);
            let suppression = (pf32(params, &["suppression", "Suppression"], 100.0) / 100.0).clamp(0.0, 1.0);
            let mut out = input.clone();
            // Determine dominant spill channel (green vs blue vs red)
            let dom = if key[1] >= key[0] && key[1] >= key[2] {
                1
            } else if key[2] >= key[0] {
                2
            } else {
                0
            };
            let o1 = (dom + 1) % 3;
            let o2 = (dom + 2) % 3;
            for px in out.data.chunks_exact_mut(4) {
                let limit = (px[o1] + px[o2]) * 0.5;
                if px[dom] > limit {
                    let excess = px[dom] - limit;
                    px[dom] -= excess * suppression;
                }
            }
            Some(out)
        }
        _ => None,
    }
}
