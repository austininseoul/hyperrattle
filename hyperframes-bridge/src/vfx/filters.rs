//! CSS `filter` functions -> engine effects.
//!
//! The engine composites straight-alpha sRGB-encoded values, which is also the space CSS filter functions
//! operate in, so every colour function is an exact 3x4 matrix in the Channel Mixer followed by a clamp.
use rattlefx_engine::effects::instantiate_effect;
use rattlefx_engine::model::{EffectInstance, PropValue};

use crate::css::FilterFn;

const MIXER: &str = "ec.color.channelmixer";
const LEVELS: &str = "ec.color.levels";
const GAUSSIAN: &str = "ec.blur.gaussian";
const BOX: &str = "ec.blur.fastbox";
const SET_CHANNELS: &str = "ec.channel.setchannels";
const CALCULATIONS: &str = "ec.channel.calculations";
const UNMATTE: &str = "ec.channel.removecolormatting";
const DROP_SHADOW: &str = "ec.perspective.dropshadow";

const MIXER_PARAMS: [[&str; 4]; 3] = [
    ["red_red", "red_green", "red_blue", "red_const"],
    ["green_red", "green_green", "green_blue", "green_const"],
    ["blue_red", "blue_green", "blue_blue", "blue_const"],
];

/// Largest standard deviation the engine's Gaussian kernel (96 px half width) covers to three sigma.
const MAX_GAUSSIAN_SIGMA: f64 = 32.0;
const MAX_BOX_RADIUS: f64 = 128.0;

type Matrix = [[f64; 4]; 3];

struct Step {
    effect: &'static str,
    params: Vec<(&'static str, PropValue)>,
}

/// CSS-accurate mapping in list order. Always emits the same effect sequence for the same function kinds, so
/// animated filters can keyframe parameters of the returned instances.
pub fn filters_to_effects(f: &[FilterFn], uid: &mut u64) -> Vec<EffectInstance> {
    let mut out = Vec::new();
    for step in plan(f) {
        let id = *uid;
        *uid += 1;
        let Some(mut effect) = instantiate_effect(id, uid, step.effect) else { continue };
        for (name, value) in step.params {
            if let Some(p) = effect.params.iter_mut().find(|p| p.match_name == name) {
                p.value = value;
            }
        }
        out.push(effect);
    }
    out
}

/// Parameter values `(effect index, param id, value)` for one sampled filter state, matching the instances
/// built by [`filters_to_effects`] for the same function kinds.
pub fn filter_param_values(f: &[FilterFn]) -> Vec<(usize, String, PropValue)> {
    plan(f)
        .into_iter()
        .enumerate()
        .flat_map(|(i, step)| step.params.into_iter().map(move |(name, value)| (i, name.to_string(), value)))
        .collect()
}

fn plan(filters: &[FilterFn]) -> Vec<Step> {
    let mut steps = Vec::new();
    for f in filters {
        match *f {
            FilterFn::Blur(sigma) => push_blur(&mut steps, sigma.max(0.0)),
            FilterFn::Opacity(v) => steps.push(Step {
                effect: LEVELS,
                params: vec![("channel", PropValue::Enum(4)), ("output_white", PropValue::Scalar(v.clamp(0.0, 1.0)))],
            }),
            FilterFn::DropShadow(s) => steps.push(Step {
                effect: DROP_SHADOW,
                params: vec![
                    ("shadow_color", PropValue::Color([s.color[0], s.color[1], s.color[2], 1.0])),
                    ("opacity", PropValue::Scalar(s.color[3].clamp(0.0, 1.0) * 100.0)),
                    ("direction", PropValue::Scalar(s.dy.atan2(s.dx).to_degrees() + 90.0)),
                    ("distance", PropValue::Scalar(s.dx.hypot(s.dy))),
                    ("softness", PropValue::Scalar(s.blur.max(0.0) * 2.0)),
                ],
            }),
            FilterFn::Brightness(v) => push_matrix(&mut steps, scale_offset(v.max(0.0), 0.0)),
            FilterFn::Contrast(v) => {
                let v = v.max(0.0);
                push_matrix(&mut steps, scale_offset(v, 0.5 - 0.5 * v));
            }
            FilterFn::Invert(v) => {
                let v = v.clamp(0.0, 1.0);
                push_matrix(&mut steps, scale_offset(1.0 - 2.0 * v, v));
            }
            FilterFn::Saturate(v) => push_matrix(&mut steps, saturate(v.max(0.0))),
            FilterFn::Grayscale(v) => push_matrix(&mut steps, grayscale(1.0 - v.clamp(0.0, 1.0))),
            FilterFn::Sepia(v) => push_matrix(&mut steps, sepia(1.0 - v.clamp(0.0, 1.0))),
            FilterFn::HueRotate(deg) => push_matrix(&mut steps, hue_rotate(deg)),
        }
    }
    steps
}

/// The engine blurs straight-alpha channels independently, so the image is premultiplied first and
/// unpremultiplied afterwards. Premultiplication is `c - (1 - a) * c` with alpha temporarily inverted.
fn push_blur(steps: &mut Vec<Step>, sigma: f64) {
    let invert_alpha = || Step { effect: SET_CHANNELS, params: vec![("set_alpha_to", PropValue::Enum(10))] };
    steps.push(invert_alpha());
    steps.push(Step {
        effect: CALCULATIONS,
        params: vec![("blending_mode", PropValue::Enum(5)), ("second_opacity", PropValue::Scalar(100.0))],
    });
    steps.push(invert_alpha());

    let (radius, rest) = split_sigma(sigma);
    steps.push(Step {
        effect: BOX,
        params: vec![
            ("blur_radius", PropValue::Scalar(radius)),
            ("iterations", PropValue::Scalar(3.0)),
            ("repeat_edge_pixels", PropValue::Bool(false)),
        ],
    });
    steps.push(Step {
        effect: GAUSSIAN,
        params: vec![("blurriness", PropValue::Scalar(rest * 2.0)), ("repeat_edge_pixels", PropValue::Bool(false))],
    });
    steps.push(Step { effect: UNMATTE, params: Vec::new() });
}

/// Splits a standard deviation into a triple box blur radius (variance `r^2 + r`) and a Gaussian remainder.
fn split_sigma(sigma: f64) -> (f64, f64) {
    if sigma <= MAX_GAUSSIAN_SIGMA {
        return (0.0, sigma);
    }
    let variance = sigma * sigma;
    let radius = ((variance - 64.0 + 0.25).sqrt() - 0.5).floor().clamp(0.0, MAX_BOX_RADIUS);
    (radius, (variance - radius * radius - radius).max(0.0).sqrt())
}

fn push_matrix(steps: &mut Vec<Step>, m: Matrix) {
    let params = MIXER_PARAMS
        .iter()
        .zip(m)
        .flat_map(|(names, row)| names.iter().zip(row).map(|(name, v)| (*name, PropValue::Scalar(v * 100.0))))
        .collect();
    steps.push(Step { effect: MIXER, params });
    steps.push(Step {
        effect: LEVELS,
        params: vec![("clip_to_output_black", PropValue::Bool(true)), ("clip_to_output_white", PropValue::Bool(true))],
    });
}

fn scale_offset(s: f64, o: f64) -> Matrix {
    [[s, 0.0, 0.0, o], [0.0, s, 0.0, o], [0.0, 0.0, s, o]]
}

fn saturate(s: f64) -> Matrix {
    [
        [0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s, 0.0],
        [0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s, 0.0],
        [0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s, 0.0],
    ]
}

fn grayscale(k: f64) -> Matrix {
    [
        [0.2126 + 0.7874 * k, 0.7152 - 0.7152 * k, 0.0722 - 0.0722 * k, 0.0],
        [0.2126 - 0.2126 * k, 0.7152 + 0.2848 * k, 0.0722 - 0.0722 * k, 0.0],
        [0.2126 - 0.2126 * k, 0.7152 - 0.7152 * k, 0.0722 + 0.9278 * k, 0.0],
    ]
}

fn sepia(k: f64) -> Matrix {
    [
        [0.393 + 0.607 * k, 0.769 - 0.769 * k, 0.189 - 0.189 * k, 0.0],
        [0.349 - 0.349 * k, 0.686 + 0.314 * k, 0.168 - 0.168 * k, 0.0],
        [0.272 - 0.272 * k, 0.534 - 0.534 * k, 0.131 + 0.869 * k, 0.0],
    ]
}

fn hue_rotate(deg: f64) -> Matrix {
    let (s, c) = deg.to_radians().sin_cos();
    [
        [0.213 + c * 0.787 - s * 0.213, 0.715 - c * 0.715 - s * 0.715, 0.072 - c * 0.072 + s * 0.928, 0.0],
        [0.213 - c * 0.213 + s * 0.143, 0.715 + c * 0.285 + s * 0.140, 0.072 - c * 0.072 - s * 0.283, 0.0],
        [0.213 - c * 0.213 - s * 0.787, 0.715 - c * 0.715 + s * 0.715, 0.072 + c * 0.928 + s * 0.072, 0.0],
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use rattlefx_engine::effects::{EffectContext, apply_effect};
    use rattlefx_engine::model::{ImageF32, RenderFrame};

    use super::*;
    use crate::css::Shadow;

    fn run(filters: &[FilterFn], input: &ImageF32) -> ImageF32 {
        let frame = RenderFrame::new(input.width, input.height);
        let aux = HashMap::new();
        let ctx = EffectContext::simple(0.0, 30.0, &frame, &aux);
        let mut uid = 1;
        let mut img = input.clone();
        for e in filters_to_effects(filters, &mut uid) {
            img = apply_effect(&e.effect_id, &e.eval_params_at(0.0), &img, &ctx);
        }
        img
    }

    fn pixel(f: FilterFn, c: [f32; 4]) -> [f32; 4] {
        run(&[f], &ImageF32::filled(4, 4, c)).get_pixel(1, 1)
    }

    fn near(a: [f32; 4], b: [f32; 4]) {
        assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.005), "{a:?} != {b:?}");
    }

    #[test]
    fn colour_functions_match_spec_values() {
        let c = [0.8, 0.4, 0.2, 1.0];
        near(pixel(FilterFn::Brightness(0.5), c), [0.4, 0.2, 0.1, 1.0]);
        near(pixel(FilterFn::Brightness(2.0), c), [1.0, 0.8, 0.4, 1.0]);
        near(pixel(FilterFn::Contrast(2.0), c), [1.0, 0.3, 0.0, 1.0]);
        near(pixel(FilterFn::Invert(1.0), c), [0.2, 0.6, 0.8, 1.0]);
        near(pixel(FilterFn::Grayscale(1.0), c), [0.4706, 0.4706, 0.4706, 1.0]);
        near(pixel(FilterFn::Sepia(1.0), c), [0.6598, 0.5872, 0.4574, 1.0]);
        near(pixel(FilterFn::Saturate(0.0), c), [0.4708, 0.4708, 0.4708, 1.0]);
        near(pixel(FilterFn::HueRotate(180.0), c), [0.1416, 0.5416, 0.7416, 1.0]);
        near(pixel(FilterFn::HueRotate(360.0), c), c);
        near(pixel(FilterFn::Opacity(0.25), [0.8, 0.4, 0.2, 0.8]), [0.8, 0.4, 0.2, 0.2]);
    }

    /// Alpha profile of a blurred half plane, measured as the standard deviation of its derivative.
    fn measured_sigma(sigma: f64) -> f64 {
        let (w, edge) = (800_u32, 400_u32);
        let mut img = ImageF32::new(w, 3);
        for y in 0..3 {
            for x in edge..w {
                img.set_pixel(x, y, [1.0, 1.0, 1.0, 1.0]);
            }
        }
        let mut uid = 1;
        let mut effects = filters_to_effects(&[FilterFn::Blur(sigma)], &mut uid);
        for p in effects.iter_mut().flat_map(|e| &mut e.params).filter(|p| p.match_name == "blur_dimensions") {
            p.value = PropValue::Enum(1);
        }
        let frame = RenderFrame::new(w, 3);
        let aux = HashMap::new();
        let ctx = EffectContext::simple(0.0, 30.0, &frame, &aux);
        for e in &effects {
            img = apply_effect(&e.effect_id, &e.eval_params_at(0.0), &img, &ctx);
        }
        let (mut m0, mut m1, mut m2) = (0.0, 0.0, 0.0);
        for x in 1..600 {
            let d = f64::from(img.get_pixel(x, 1)[3] - img.get_pixel(x - 1, 1)[3]).max(0.0);
            let p = f64::from(x);
            m0 += d;
            m1 += d * p;
            m2 += d * p * p;
        }
        (m2 / m0 - (m1 / m0).powi(2)).sqrt()
    }

    #[test]
    fn blur_length_is_the_standard_deviation() {
        for sigma in [2.0, 10.0, 30.0, 45.0, 60.0] {
            let got = measured_sigma(sigma);
            assert!((got / sigma - 1.0).abs() < 0.02, "blur({sigma}px) measured {got}");
        }
    }

    #[test]
    fn blur_keeps_colour_at_edges_and_in_translucent_areas() {
        let mut img = ImageF32::new(64, 64);
        for y in 16..48 {
            for x in 16..48 {
                img.set_pixel(x, y, [0.8, 0.4, 0.2, 0.5]);
            }
        }
        let out = run(&[FilterFn::Blur(4.0)], &img);
        near(out.get_pixel(32, 32), [0.8, 0.4, 0.2, 0.5]);
        let edge = out.get_pixel(14, 32);
        assert!(edge[3] > 0.1 && edge[3] < 0.25, "{edge:?}");
        near([edge[0], edge[1], edge[2], 1.0], [0.8, 0.4, 0.2, 1.0]);
    }

    #[test]
    fn drop_shadow_offset_and_colour() {
        let mut img = ImageF32::new(64, 64);
        for y in 20..30 {
            for x in 20..30 {
                img.set_pixel(x, y, [1.0, 1.0, 1.0, 1.0]);
            }
        }
        let s = Shadow { dx: 12.0, dy: 20.0, blur: 0.0, spread: 0.0, color: [1.0, 0.0, 0.0, 0.5], inset: false };
        let out = run(&[FilterFn::DropShadow(s)], &img);
        near(out.get_pixel(25, 25), [1.0, 1.0, 1.0, 1.0]);
        near(out.get_pixel(37, 45), [1.0, 0.0, 0.0, 0.5]);
        assert_eq!(out.get_pixel(13, 45)[3], 0.0);
    }

    #[test]
    fn drop_shadow_blur_is_the_standard_deviation() {
        let mut img = ImageF32::new(160, 120);
        for y in 0..120 {
            for x in 0..60 {
                img.set_pixel(x, y, [1.0, 1.0, 1.0, 1.0]);
            }
        }
        let s = Shadow { dx: 40.0, dy: 0.0, blur: 8.0, spread: 0.0, color: [0.0, 0.0, 0.0, 1.0], inset: false };
        let out = run(&[FilterFn::DropShadow(s)], &img);
        // Shadow edge at x = 100, sigma 8, sampled at pixel centres.
        for (x, phi) in [(100, 0.4751), (108, 0.1440), (92, 0.8257)] {
            let a = out.get_pixel(x, 60)[3];
            assert!((a - phi).abs() < 0.02, "x={x} alpha={a}");
        }
    }

    #[test]
    fn effect_sequence_depends_only_on_function_kinds() {
        let ids = |v: &[FilterFn]| {
            let mut uid = 1;
            filters_to_effects(v, &mut uid).into_iter().map(|e| e.effect_id).collect::<Vec<_>>()
        };
        let a = ids(&[FilterFn::Blur(0.0), FilterFn::Brightness(1.0)]);
        assert_eq!(a, ids(&[FilterFn::Blur(90.0), FilterFn::Brightness(3.0)]));

        let state = [FilterFn::Blur(90.0), FilterFn::Brightness(3.0)];
        let mut uid = 1;
        let effects = filters_to_effects(&state, &mut uid);
        for (i, name, value) in filter_param_values(&state) {
            assert_eq!(effects[i].param_by_name(&name).map(|p| &p.value), Some(&value), "{name}");
        }
    }
}
