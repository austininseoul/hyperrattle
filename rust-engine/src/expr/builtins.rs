//! After Effects / Motion Graphics expression builtins, deterministic PRNG/Perlin noise,
//! wiggle/loop/interpolation math, coordinate transforms, and expression object model.

use crate::model::{BezierPath, BezierVertex, Comp, EffectInstance, Layer, LayerKind, Marker, Mask, Project, PropValue, Property, Timecode};

use super::eval::{EvalError, Evaluator, HostBridge, HostObj, JsObject, JsValue};

// Host native function IDs for expression globals.
const FN_ADD: u32 = 100;
const FN_SUB: u32 = 101;
const FN_MUL: u32 = 102;
const FN_DIV: u32 = 103;
const FN_CLAMP: u32 = 104;
const FN_DOT: u32 = 105;
const FN_CROSS: u32 = 106;
const FN_NORMALIZE: u32 = 107;
const FN_LENGTH: u32 = 108;
const FN_LOOK_AT: u32 = 109;
const FN_LINEAR: u32 = 110;
const FN_EASE: u32 = 111;
const FN_EASE_IN: u32 = 112;
const FN_EASE_OUT: u32 = 113;
const FN_DEG_TO_RAD: u32 = 114;
const FN_RAD_TO_DEG: u32 = 115;
const FN_SEED_RANDOM: u32 = 116;
const FN_RANDOM: u32 = 117;
const FN_GAUSS_RANDOM: u32 = 118;
const FN_NOISE: u32 = 119;
const FN_WIGGLE: u32 = 120;
const FN_TEMPORAL_WIGGLE: u32 = 121;
const FN_SMOOTH: u32 = 122;
const FN_POSTERIZE_TIME: u32 = 123;
const FN_LOOP_IN: u32 = 124;
const FN_LOOP_OUT: u32 = 125;
const FN_LOOP_IN_DUR: u32 = 126;
const FN_LOOP_OUT_DUR: u32 = 127;
const FN_TIME_TO_FRAMES: u32 = 128;
const FN_FRAMES_TO_TIME: u32 = 129;
const FN_TIME_TO_TIMECODE: u32 = 130;
const FN_TIME_TO_CURRENT_FORMAT: u32 = 131;
const FN_RGB_TO_HSL: u32 = 132;
const FN_HSL_TO_RGB: u32 = 133;
const FN_COMP: u32 = 134;
const FN_FOOTAGE: u32 = 135;
const FN_CREATE_PATH: u32 = 136;
const FN_VALUE_AT_TIME: u32 = 137;
const FN_VELOCITY_AT_TIME: u32 = 138;
const FN_SPEED_AT_TIME: u32 = 139;
const FN_KEY: u32 = 140;
const FN_NEAREST_KEY: u32 = 141;
const FN_PROPERTY_GROUP: u32 = 142;

/// Canonical location of a property within a layer, enabling `propertyGroup()` and `propertyIndex`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PropLoc {
    Direct,
    Transform(usize),           // 1..=11
    EffectParam(usize, usize),  // (0-based effect idx, 0-based param idx)
    MaskProp(usize, usize),     // (0-based mask idx, 0-based prop idx: 0=path,1=feather,2=opacity,3=expansion)
    TextSource,
    Material(usize),
    Camera(usize),
    Light(usize),
    AudioLevels,
    TimeRemap,
    Path(String),
}

impl PropLoc {
    fn encode(&self) -> String {
        match self {
            Self::Direct => "__this__".to_string(),
            Self::Transform(i) => format!("transform:{i}"),
            Self::EffectParam(e, p) => format!("effect:{e}:{p}"),
            Self::MaskProp(m, p) => format!("mask:{m}:{p}"),
            Self::TextSource => "text:source".to_string(),
            Self::Material(i) => format!("material:{i}"),
            Self::Camera(i) => format!("camera:{i}"),
            Self::Light(i) => format!("light:{i}"),
            Self::AudioLevels => "audio:levels".to_string(),
            Self::TimeRemap => "timeremap".to_string(),
            Self::Path(p) => format!("path:{p}"),
        }
    }

    fn decode(s: &str) -> Self {
        if s == "__this__" {
            return Self::Direct;
        }
        if s == "text:source" {
            return Self::TextSource;
        }
        if s == "audio:levels" {
            return Self::AudioLevels;
        }
        if s == "timeremap" {
            return Self::TimeRemap;
        }
        if let Some(rest) = s.strip_prefix("transform:")
            && let Ok(i) = rest.parse::<usize>()
        {
            return Self::Transform(i);
        }
        if let Some(rest) = s.strip_prefix("effect:") {
            let mut it = rest.split(':');
            if let (Some(a), Some(b)) = (it.next(), it.next())
                && let (Ok(e), Ok(p)) = (a.parse::<usize>(), b.parse::<usize>())
            {
                return Self::EffectParam(e, p);
            }
        }
        if let Some(rest) = s.strip_prefix("mask:") {
            let mut it = rest.split(':');
            if let (Some(a), Some(b)) = (it.next(), it.next())
                && let (Ok(m), Ok(p)) = (a.parse::<usize>(), b.parse::<usize>())
            {
                return Self::MaskProp(m, p);
            }
        }
        if let Some(rest) = s.strip_prefix("material:")
            && let Ok(i) = rest.parse::<usize>()
        {
            return Self::Material(i);
        }
        if let Some(rest) = s.strip_prefix("camera:")
            && let Ok(i) = rest.parse::<usize>()
        {
            return Self::Camera(i);
        }
        if let Some(rest) = s.strip_prefix("light:")
            && let Ok(i) = rest.parse::<usize>()
        {
            return Self::Light(i);
        }
        if let Some(rest) = s.strip_prefix("path:") {
            return Self::Path(rest.to_string());
        }
        Self::Path(s.to_string())
    }

    /// 1-based index of this property inside its immediate parent group.
    fn property_index(&self) -> usize {
        match self {
            Self::Transform(i) => *i,
            Self::EffectParam(_, p) => *p + 1,
            Self::MaskProp(_, p) => *p + 1,
            Self::Material(i) | Self::Camera(i) | Self::Light(i) => *i,
            Self::TextSource | Self::AudioLevels | Self::TimeRemap | Self::Direct | Self::Path(_) => 1,
        }
    }
}

/// Deterministic SplitMix64 PRNG for expression `random()` / `gaussRandom()` / `seedRandom()`.
#[derive(Clone, Debug)]
struct DetRng {
    state: u64,
    user_seed: u64,
    timeless: bool,
}

impl DetRng {
    fn new(layer_uid: u64, prop_uid: u64, frame: i64) -> Self {
        let mut rng = Self { state: 1, user_seed: 0, timeless: false };
        rng.reseed(layer_uid, prop_uid, frame);
        rng
    }

    fn reseed(&mut self, layer_uid: u64, prop_uid: u64, frame: i64) {
        let mut h = layer_uid.wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ prop_uid.wrapping_mul(0xBF58_476D_1CE4_E5B9)
            ^ self.user_seed.wrapping_mul(0x94D0_49BB_1331_11EB);
        if !self.timeless {
            h ^= (frame as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93);
        }
        self.state = splitmix64(h.wrapping_add(0x1234_5678_9ABC_DEF0));
    }

    fn next_f64(&mut self) -> f64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = splitmix64(self.state);
        ((z >> 11) as f64) / ((1_u64 << 53) as f64)
    }

    fn next_gauss(&mut self) -> f64 {
        // Box-Muller mapped to AE-like [0..1] Gaussian (mean 0.5, sigma ~ 1/6)
        let u1 = self.next_f64().max(1e-12);
        let u2 = self.next_f64();
        let z = (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos();
        0.5 + z / 6.0
    }
}

#[inline]
fn splitmix64(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Host bridge implementing After Effects' Expression Object Model.
pub struct ExprHost<'a> {
    project: &'a Project,
    comp: &'a Comp,
    layer: &'a Layer,
    prop: &'a Property,
    this_prop_loc: PropLoc,
    time: f64,
    rng: DetRng,
    wiggle_seed: u64,
}

impl<'a> ExprHost<'a> {
    pub fn new(project: &'a Project, comp: &'a Comp, layer: &'a Layer, prop: &'a Property, time: f64) -> Self {
        let this_prop_loc = locate_property_in_layer(layer, prop);
        let frame = comp.frame_rate.time_to_frame(time);
        let rng = DetRng::new(layer.uid, prop.uid, frame);
        let wiggle_seed = splitmix64(layer.uid.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ prop.uid);
        Self { project, comp, layer, prop, this_prop_loc, time, rng, wiggle_seed }
    }

    pub fn install_globals(&self, eval: &mut Evaluator) {
        let layer_idx = self.layer_index_1based(self.comp, self.layer.uid);
        let (lw, lh) = layer_dimensions(self.project, self.comp, self.layer);

        eval.define_global("time", JsValue::Number(self.time));
        eval.define_global("value", prop_value_to_js(&self.prop.eval_at(self.time)));
        eval.define_global("index", JsValue::Number(layer_idx as f64));
        eval.define_global("inPoint", JsValue::Number(self.layer.in_point));
        eval.define_global("outPoint", JsValue::Number(self.layer.out_point));
        eval.define_global("startTime", JsValue::Number(self.layer.start_time));
        eval.define_global("width", JsValue::Number(lw));
        eval.define_global("height", JsValue::Number(lh));
        eval.define_global("colorDepth", JsValue::Number(self.project.bits_per_channel as f64));
        eval.define_global("velocity", prop_value_to_js(&self.prop.velocity_at(self.time)));
        eval.define_global("speed", JsValue::Number(self.prop.speed_at(self.time)));
        eval.define_global("numKeys", JsValue::Number(self.prop.keyframes.len() as f64));
        eval.define_global("name", JsValue::String(self.prop.name.clone()));
        eval.define_global("propertyIndex", JsValue::Number(self.this_prop_loc.property_index() as f64));

        eval.define_global("thisComp", JsValue::Host(HostObj::new("Comp", self.comp.id, 0, "")));
        eval.define_global("thisLayer", JsValue::Host(HostObj::new("Layer", self.comp.id, self.layer.uid, "")));
        eval.define_global("thisProperty", JsValue::Host(HostObj::new("Property", self.comp.id, self.layer.uid, self.this_prop_loc.encode())));
        eval.define_global("transform", JsValue::Host(HostObj::new("Group", self.comp.id, self.layer.uid, "Transform")));

        // Direct shortcuts for thisLayer's transform properties and methods
        eval.define_global("anchorPoint", self.make_prop_host(self.comp.id, self.layer.uid, PropLoc::Transform(1)));
        eval.define_global("position", self.make_prop_host(self.comp.id, self.layer.uid, PropLoc::Transform(2)));
        eval.define_global("scale", self.make_prop_host(self.comp.id, self.layer.uid, PropLoc::Transform(6)));
        eval.define_global("rotation", self.make_prop_host(self.comp.id, self.layer.uid, PropLoc::Transform(10)));
        eval.define_global("opacity", self.make_prop_host(self.comp.id, self.layer.uid, PropLoc::Transform(11)));

        for (name, id) in [
            ("add", FN_ADD),
            ("sub", FN_SUB),
            ("mul", FN_MUL),
            ("div", FN_DIV),
            ("clamp", FN_CLAMP),
            ("dot", FN_DOT),
            ("cross", FN_CROSS),
            ("normalize", FN_NORMALIZE),
            ("length", FN_LENGTH),
            ("lookAt", FN_LOOK_AT),
            ("linear", FN_LINEAR),
            ("ease", FN_EASE),
            ("easeIn", FN_EASE_IN),
            ("easeOut", FN_EASE_OUT),
            ("degreesToRadians", FN_DEG_TO_RAD),
            ("radiansToDegrees", FN_RAD_TO_DEG),
            ("seedRandom", FN_SEED_RANDOM),
            ("random", FN_RANDOM),
            ("gaussRandom", FN_GAUSS_RANDOM),
            ("noise", FN_NOISE),
            ("wiggle", FN_WIGGLE),
            ("temporalWiggle", FN_TEMPORAL_WIGGLE),
            ("smooth", FN_SMOOTH),
            ("posterizeTime", FN_POSTERIZE_TIME),
            ("loopIn", FN_LOOP_IN),
            ("loopOut", FN_LOOP_OUT),
            ("loopInDuration", FN_LOOP_IN_DUR),
            ("loopOutDuration", FN_LOOP_OUT_DUR),
            ("timeToFrames", FN_TIME_TO_FRAMES),
            ("framesToTime", FN_FRAMES_TO_TIME),
            ("timeToTimecode", FN_TIME_TO_TIMECODE),
            ("timeToCurrentFormat", FN_TIME_TO_CURRENT_FORMAT),
            ("rgbToHsl", FN_RGB_TO_HSL),
            ("hslToRgb", FN_HSL_TO_RGB),
            ("comp", FN_COMP),
            ("footage", FN_FOOTAGE),
            ("createPath", FN_CREATE_PATH),
            ("valueAtTime", FN_VALUE_AT_TIME),
            ("velocityAtTime", FN_VELOCITY_AT_TIME),
            ("speedAtTime", FN_SPEED_AT_TIME),
            ("key", FN_KEY),
            ("nearestKey", FN_NEAREST_KEY),
            ("propertyGroup", FN_PROPERTY_GROUP),
        ] {
            eval.define_global(name, JsValue::host_fn(id, name));
        }

        // Also expose `effect(...)` and `mask(...)` and `toComp(...)` etc. on global scope (implicit `thisLayer` in AE!)
        eval.set_rng_seed(self.wiggle_seed);
    }

    fn make_prop_host(&self, comp_id: u64, layer_uid: u64, loc: PropLoc) -> JsValue {
        JsValue::Host(HostObj::new("Property", comp_id, layer_uid, loc.encode()))
    }

    fn resolve_comp(&self, comp_id: u64) -> Option<&'a Comp> {
        if comp_id == self.comp.id { Some(self.comp) } else { self.project.comp_by_id(comp_id) }
    }

    fn resolve_layer(&self, comp_id: u64, layer_uid: u64) -> Option<(&'a Comp, &'a Layer)> {
        if comp_id == self.comp.id && layer_uid == self.layer.uid {
            return Some((self.comp, self.layer));
        }
        let c = self.resolve_comp(comp_id)?;
        let l = c.layer_by_id(layer_uid)?;
        Some((c, l))
    }

    fn resolve_property(&self, obj: &HostObj) -> Option<&'a Property> {
        let loc = PropLoc::decode(&obj.aux);
        if loc == PropLoc::Direct && obj.id == self.comp.id && obj.sub_id == self.layer.uid {
            return Some(self.prop);
        }
        let (_, layer) = self.resolve_layer(obj.id, obj.sub_id)?;
        if obj.id == self.comp.id && obj.sub_id == self.layer.uid && loc == self.this_prop_loc {
            return Some(self.prop);
        }
        resolve_prop_loc(layer, &loc)
    }

    fn layer_index_1based(&self, comp: &Comp, layer_uid: u64) -> usize {
        comp.layers.iter().position(|l| l.uid == layer_uid).map(|i| i + 1).unwrap_or(1)
    }

    fn coerce_arg(&mut self, val: Option<&JsValue>) -> JsValue {
        match val {
            None => JsValue::Undefined,
            Some(JsValue::Host(h)) => self.coerce_host_value(h).unwrap_or_else(|| JsValue::Host(h.clone())),
            Some(v) => v.clone(),
        }
    }

    fn arg_f64(&mut self, args: &[JsValue], idx: usize, default: f64) -> f64 {
        match args.get(idx) {
            None => default,
            Some(v) => {
                let c = self.coerce_arg(Some(v));
                if matches!(c, JsValue::Undefined) { default } else { c.to_number() }
            }
        }
    }

    fn arg_vec(&mut self, args: &[JsValue], idx: usize) -> Vec<f64> {
        let v = self.coerce_arg(args.get(idx));
        v.as_num_vec().unwrap_or_else(|| vec![v.to_number()])
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_wiggle(&self, prop: &Property, layer_uid: u64, freq: f64, amp: f64, octaves: usize, amp_mult: f64, t: f64) -> JsValue {
        let base = prop.eval_at(t);
        let comps = base.to_components();
        if comps.is_empty() {
            return prop_value_to_js(&base);
        }
        let octs = octaves.clamp(1, 10);
        let seed_base = splitmix64(layer_uid.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ prop.uid ^ self.rng.user_seed);
        let mut out = Vec::with_capacity(comps.len());
        for (dim, &v) in comps.iter().enumerate() {
            let mut sum = 0.0;
            let mut cur_amp = amp;
            let mut cur_freq = freq;
            for oct in 0..octs {
                let phase = ((splitmix64(seed_base ^ ((dim as u64) << 16) ^ (oct as u64)) & 0xFFFF) as f64) * 0.0137;
                sum += perlin_noise_1d(t * cur_freq + phase) * cur_amp;
                cur_freq *= 2.0;
                cur_amp *= amp_mult;
            }
            out.push(v + sum);
        }
        if matches!(base, PropValue::Scalar(_)) { JsValue::Number(out[0]) } else { JsValue::from_f64_slice(&out) }
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_temporal_wiggle(&self, prop: &Property, layer_uid: u64, freq: f64, amp: f64, octaves: usize, amp_mult: f64, t: f64) -> JsValue {
        let octs = octaves.clamp(1, 10);
        let seed_base = splitmix64(layer_uid.wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ prop.uid ^ self.rng.user_seed);
        let mut dt = 0.0;
        let mut cur_amp = amp;
        let mut cur_freq = freq;
        for oct in 0..octs {
            let phase = ((splitmix64(seed_base ^ (oct as u64)) & 0xFFFF) as f64) * 0.0173;
            dt += perlin_noise_1d(t * cur_freq + phase) * cur_amp;
            cur_freq *= 2.0;
            cur_amp *= amp_mult;
        }
        prop_value_to_js(&prop.eval_at(t + dt))
    }

    fn eval_smooth(&self, prop: &Property, width: f64, samples: usize, t: f64) -> JsValue {
        let count = samples.clamp(1, 129);
        if count <= 1 || width <= 0.0 {
            return prop_value_to_js(&prop.eval_at(t));
        }
        let base = prop.eval_at(t);
        let dims = base.dimension_count();
        if dims == 0 {
            return prop_value_to_js(&base);
        }
        let mut acc = vec![0.0; dims];
        let half = width * 0.5;
        for i in 0..count {
            let frac = i as f64 / (count - 1) as f64;
            let sample_t = t - half + frac * width;
            let comps = prop.eval_at(sample_t).to_components();
            for d in 0..dims.min(comps.len()) {
                acc[d] += comps[d];
            }
        }
        for v in &mut acc {
            *v /= count as f64;
        }
        if matches!(base, PropValue::Scalar(_)) { JsValue::Number(acc[0]) } else { JsValue::from_f64_slice(&acc) }
    }

    fn eval_loop(&self, prop: &Property, is_out: bool, is_duration: bool, mode: &str, count_or_dur: f64) -> JsValue {
        let kfs = &prop.keyframes;
        if kfs.len() < 2 {
            return prop_value_to_js(&prop.eval_at(self.time));
        }
        let t = self.time;
        let t_first = kfs[0].time;
        let t_last = kfs[kfs.len() - 1].time;

        let (seg_start, seg_end) = if is_out {
            if t <= t_last {
                return prop_value_to_js(&prop.eval_at(t));
            }
            let start = if is_duration {
                if count_or_dur <= 0.0 { t_first } else { (t_last - count_or_dur).max(t_first) }
            } else {
                let n = count_or_dur.round() as usize;
                if n == 0 || n >= kfs.len() { t_first } else { kfs[kfs.len() - 1 - n].time }
            };
            (start, t_last)
        } else {
            if t >= t_first {
                return prop_value_to_js(&prop.eval_at(t));
            }
            let end = if is_duration {
                if count_or_dur <= 0.0 { t_last } else { (t_first + count_or_dur).min(t_last) }
            } else {
                let n = count_or_dur.round() as usize;
                if n == 0 || n >= kfs.len() { t_last } else { kfs[n].time }
            };
            (t_first, end)
        };

        let span = seg_end - seg_start;
        if span <= 1e-12 {
            return prop_value_to_js(&prop.eval_at(t));
        }

        match mode.to_ascii_lowercase().as_str() {
            "continue" => {
                let anchor_t = if is_out { t_last } else { t_first };
                let delta_t = t - anchor_t;
                let base_val = prop.eval_at(anchor_t);
                let vel = prop.velocity_at(anchor_t);
                let bc = base_val.to_components();
                let vc = vel.to_components();
                if bc.is_empty() || bc.len() != vc.len() {
                    return prop_value_to_js(&base_val);
                }
                let out: Vec<f64> = bc.iter().zip(vc.iter()).map(|(b, v)| b + v * delta_t).collect();
                if matches!(base_val, PropValue::Scalar(_)) { JsValue::Number(out[0]) } else { JsValue::from_f64_slice(&out) }
            }
            "pingpong" => {
                let elapsed = if is_out { t - seg_end } else { seg_start - t };
                let cycles = (elapsed / span).floor() as i64;
                let rem = elapsed - (cycles as f64) * span;
                let mapped_t = if is_out {
                    if cycles % 2 == 0 { seg_end - rem } else { seg_start + rem }
                } else if cycles % 2 == 0 {
                    seg_start + rem
                } else {
                    seg_end - rem
                };
                prop_value_to_js(&prop.eval_at(mapped_t))
            }
            "offset" => {
                let v_start = prop.eval_at(seg_start);
                let v_end = prop.eval_at(seg_end);
                let sc = v_start.to_components();
                let ec = v_end.to_components();
                if is_out {
                    let elapsed = t - seg_start;
                    let cycles = (elapsed / span).floor();
                    let rem = elapsed - cycles * span;
                    let sample = prop.eval_at(seg_start + rem);
                    let cur = sample.to_components();
                    if cur.len() == sc.len() && cur.len() == ec.len() && !cur.is_empty() {
                        let out: Vec<f64> = (0..cur.len()).map(|i| cur[i] + (ec[i] - sc[i]) * cycles).collect();
                        return if matches!(sample, PropValue::Scalar(_)) { JsValue::Number(out[0]) } else { JsValue::from_f64_slice(&out) };
                    }
                    prop_value_to_js(&sample)
                } else {
                    let elapsed = seg_end - t;
                    let cycles = (elapsed / span).floor();
                    let rem = elapsed - cycles * span;
                    let sample = prop.eval_at(seg_end - rem);
                    let cur = sample.to_components();
                    if cur.len() == sc.len() && cur.len() == ec.len() && !cur.is_empty() {
                        let out: Vec<f64> = (0..cur.len()).map(|i| cur[i] - (ec[i] - sc[i]) * cycles).collect();
                        return if matches!(sample, PropValue::Scalar(_)) { JsValue::Number(out[0]) } else { JsValue::from_f64_slice(&out) };
                    }
                    prop_value_to_js(&sample)
                }
            }
            // Default: "cycle"
            _ => {
                let mapped_t = seg_start + (t - seg_start).rem_euclid(span);
                prop_value_to_js(&prop.eval_at(mapped_t))
            }
        }
    }

    fn key_object(&self, prop: &Property, index_1based: usize) -> Result<JsValue, EvalError> {
        if index_1based == 0 || index_1based > prop.keyframes.len() {
            return Err(EvalError::Runtime(format!("Keyframe index {index_1based} out of range (1..={})", prop.keyframes.len())));
        }
        let kf = &prop.keyframes[index_1based - 1];
        let mut obj = JsObject::new();
        obj.set("time", JsValue::Number(kf.time));
        obj.set("value", prop_value_to_js(&kf.value));
        obj.set("index", JsValue::Number(index_1based as f64));
        Ok(JsValue::object(obj))
    }

    fn nearest_key_object(&self, prop: &Property, t: f64) -> Result<JsValue, EvalError> {
        let Some(idx) = prop.nearest_key_index(t) else {
            return Err(EvalError::Runtime("Property has no keyframes".to_string()));
        };
        self.key_object(prop, idx + 1)
    }

    fn property_group_for(&self, comp_id: u64, layer_uid: u64, loc: &PropLoc, count_up: usize) -> JsValue {
        match count_up {
            0 => self.make_prop_host(comp_id, layer_uid, loc.clone()),
            1 => match loc {
                PropLoc::Transform(_) => JsValue::Host(HostObj::new("Group", comp_id, layer_uid, "Transform")),
                PropLoc::EffectParam(eff_idx, _) => JsValue::Host(HostObj::new("Effect", comp_id, layer_uid, eff_idx.to_string())),
                PropLoc::MaskProp(mask_idx, _) => JsValue::Host(HostObj::new("Mask", comp_id, layer_uid, mask_idx.to_string())),
                PropLoc::TextSource => JsValue::Host(HostObj::new("Group", comp_id, layer_uid, "Text")),
                PropLoc::Material(_) => JsValue::Host(HostObj::new("Group", comp_id, layer_uid, "Material Options")),
                PropLoc::Camera(_) => JsValue::Host(HostObj::new("Group", comp_id, layer_uid, "Camera Options")),
                PropLoc::Light(_) => JsValue::Host(HostObj::new("Group", comp_id, layer_uid, "Light Options")),
                PropLoc::AudioLevels => JsValue::Host(HostObj::new("Group", comp_id, layer_uid, "Audio")),
                PropLoc::TimeRemap | PropLoc::Direct | PropLoc::Path(_) => JsValue::Host(HostObj::new("Layer", comp_id, layer_uid, "")),
            },
            2 => match loc {
                PropLoc::EffectParam(_, _) => JsValue::Host(HostObj::new("Group", comp_id, layer_uid, "Effects")),
                PropLoc::MaskProp(_, _) => JsValue::Host(HostObj::new("Group", comp_id, layer_uid, "Masks")),
                _ => JsValue::Host(HostObj::new("Layer", comp_id, layer_uid, "")),
            },
            3 => match loc {
                PropLoc::EffectParam(_, _) | PropLoc::MaskProp(_, _) => JsValue::Host(HostObj::new("Layer", comp_id, layer_uid, "")),
                _ => JsValue::Host(HostObj::new("Comp", comp_id, 0, "")),
            },
            _ => JsValue::Host(HostObj::new("Comp", comp_id, 0, "")),
        }
    }

    fn lookup_layer_in_comp(&self, comp: &Comp, args: &[JsValue]) -> Result<JsValue, EvalError> {
        let Some(first) = args.first() else {
            return Err(EvalError::Runtime("layer() requires a name or 1-based index".to_string()));
        };
        // Two-argument relative form: `layer(otherLayer, relIndex)`
        if args.len() >= 2
            && let JsValue::Host(h) = first
            && h.tag == "Layer"
        {
            let base_idx = comp.layers.iter().position(|l| l.uid == h.sub_id).ok_or_else(|| EvalError::Runtime("Reference layer not found".to_string()))? as i64;
            let rel = args[1].to_number() as i64;
            let target = base_idx + rel;
            if target < 0 || (target as usize) >= comp.layers.len() {
                return Err(EvalError::Runtime(format!("Relative layer index {target} out of range")));
            }
            return Ok(JsValue::Host(HostObj::new("Layer", comp.id, comp.layers[target as usize].uid, "")));
        }

        match first {
            JsValue::Number(n) => {
                let idx = n.round() as i64;
                if idx < 1 || (idx as usize) > comp.layers.len() {
                    return Err(EvalError::Runtime(format!("Layer index {idx} out of range (1..={})", comp.layers.len())));
                }
                Ok(JsValue::Host(HostObj::new("Layer", comp.id, comp.layers[(idx - 1) as usize].uid, "")))
            }
            JsValue::String(name) => {
                let layer = comp
                    .layer_by_name(name)
                    .ok_or_else(|| EvalError::Runtime(format!("Layer '{name}' not found in comp '{}'", comp.name)))?;
                Ok(JsValue::Host(HostObj::new("Layer", comp.id, layer.uid, "")))
            }
            other => Err(EvalError::Runtime(format!("Invalid layer selector: {}", other.to_js_string()))),
        }
    }

    fn resolve_layer_child(&self, comp_id: u64, layer: &Layer, selector: &JsValue) -> Result<JsValue, EvalError> {
        match selector {
            JsValue::Number(n) => {
                let idx = n.round() as usize;
                let group = match idx {
                    1 => "Masks",
                    2 => "Effects",
                    3 => "Transform",
                    4 => "Audio",
                    5 => "Material Options",
                    _ => return Err(EvalError::Runtime(format!("Layer group index {idx} not found"))),
                };
                Ok(JsValue::Host(HostObj::new("Group", comp_id, layer.uid, group)))
            }
            JsValue::String(s) => {
                let norm = normalize_key(s);
                match norm.as_str() {
                    "transform" | "adbetransformgroup" => Ok(JsValue::Host(HostObj::new("Group", comp_id, layer.uid, "Transform"))),
                    "effects" | "effect" | "adbeeffectparade" => Ok(JsValue::Host(HostObj::new("Group", comp_id, layer.uid, "Effects"))),
                    "masks" | "mask" | "adbemaskparade" => Ok(JsValue::Host(HostObj::new("Group", comp_id, layer.uid, "Masks"))),
                    "text" | "adbetextproperties" => Ok(JsValue::Host(HostObj::new("Group", comp_id, layer.uid, "Text"))),
                    "contents" | "shapes" | "adberootvectorsgroup" => Ok(JsValue::Host(HostObj::new("Group", comp_id, layer.uid, "Contents"))),
                    "materialoptions" | "material" | "adbematerialoptionsgroup" => {
                        Ok(JsValue::Host(HostObj::new("Group", comp_id, layer.uid, "Material Options")))
                    }
                    "cameraoptions" | "camera" | "adbecameraoptionsgroup" => {
                        Ok(JsValue::Host(HostObj::new("Group", comp_id, layer.uid, "Camera Options")))
                    }
                    "lightoptions" | "light" | "adbelightoptionsgroup" => {
                        Ok(JsValue::Host(HostObj::new("Group", comp_id, layer.uid, "Light Options")))
                    }
                    "audio" | "adbeaudiogroup" => Ok(JsValue::Host(HostObj::new("Group", comp_id, layer.uid, "Audio"))),
                    "timeremap" | "timeremapping" | "adbetimeremapping" => Ok(self.make_prop_host(comp_id, layer.uid, PropLoc::TimeRemap)),
                    _ => {
                        if let Some(loc) = transform_loc_by_name(&norm) {
                            return Ok(self.make_prop_host(comp_id, layer.uid, loc));
                        }
                        if layer.property_by_path(s).is_some() {
                            return Ok(self.make_prop_host(comp_id, layer.uid, PropLoc::Path(s.clone())));
                        }
                        Err(EvalError::Runtime(format!("Property or group '{s}' not found on layer '{}'", layer.name)))
                    }
                }
            }
            other => Err(EvalError::Runtime(format!("Invalid property selector: {}", other.to_js_string()))),
        }
    }

    fn resolve_effect(&self, comp_id: u64, layer: &Layer, selector: &JsValue) -> Result<JsValue, EvalError> {
        let idx = match selector {
            JsValue::Number(n) => {
                let i = n.round() as i64;
                if i < 1 || (i as usize) > layer.effects.len() {
                    return Err(EvalError::Runtime(format!("Effect index {i} out of range (1..={})", layer.effects.len())));
                }
                (i - 1) as usize
            }
            JsValue::String(s) => {
                let key = normalize_key(s);
                layer
                    .effects
                    .iter()
                    .position(|e| e.name == *s || e.effect_id == *s || normalize_key(&e.name) == key || normalize_key(&e.effect_id) == key)
                    .ok_or_else(|| EvalError::Runtime(format!("Effect '{s}' not found on layer '{}'", layer.name)))?
            }
            other => return Err(EvalError::Runtime(format!("Invalid effect selector: {}", other.to_js_string()))),
        };
        Ok(JsValue::Host(HostObj::new("Effect", comp_id, layer.uid, idx.to_string())))
    }

    fn resolve_effect_param(&self, comp_id: u64, layer: &Layer, eff_idx: usize, selector: &JsValue) -> Result<JsValue, EvalError> {
        let eff = layer.effects.get(eff_idx).ok_or_else(|| EvalError::Runtime(format!("Effect index {eff_idx} not found")))?;
        let p_idx = match selector {
            JsValue::Number(n) => {
                let i = n.round() as i64;
                if i < 1 || (i as usize) > eff.params.len() {
                    return Err(EvalError::Runtime(format!("Effect parameter index {i} out of range (1..={})", eff.params.len())));
                }
                (i - 1) as usize
            }
            JsValue::String(s) => {
                let key = normalize_key(s);
                eff.params
                    .iter()
                    .position(|p| p.name == *s || p.match_name == *s || normalize_key(&p.name) == key || normalize_key(&p.match_name) == key)
                    .ok_or_else(|| EvalError::Runtime(format!("Parameter '{s}' not found on effect '{}'", eff.name)))?
            }
            other => return Err(EvalError::Runtime(format!("Invalid effect parameter selector: {}", other.to_js_string()))),
        };
        Ok(self.make_prop_host(comp_id, layer.uid, PropLoc::EffectParam(eff_idx, p_idx)))
    }

    fn resolve_mask(&self, comp_id: u64, layer: &Layer, selector: &JsValue) -> Result<JsValue, EvalError> {
        let idx = match selector {
            JsValue::Number(n) => {
                let i = n.round() as i64;
                if i < 1 || (i as usize) > layer.masks.len() {
                    return Err(EvalError::Runtime(format!("Mask index {i} out of range (1..={})", layer.masks.len())));
                }
                (i - 1) as usize
            }
            JsValue::String(s) => {
                let key = normalize_key(s);
                layer
                    .masks
                    .iter()
                    .position(|m| m.name == *s || normalize_key(&m.name) == key)
                    .ok_or_else(|| EvalError::Runtime(format!("Mask '{s}' not found on layer '{}'", layer.name)))?
            }
            other => return Err(EvalError::Runtime(format!("Invalid mask selector: {}", other.to_js_string()))),
        };
        Ok(JsValue::Host(HostObj::new("Mask", comp_id, layer.uid, idx.to_string())))
    }

    fn resolve_markers(&self, obj: &HostObj) -> Option<&'a [Marker]> {
        if obj.aux == "comp" {
            self.resolve_comp(obj.id).map(|c| c.markers.as_slice())
        } else {
            self.resolve_layer(obj.id, obj.sub_id).map(|(_, l)| l.markers.as_slice())
        }
    }

    fn marker_to_js(m: &Marker, index_1based: usize) -> JsValue {
        let mut o = JsObject::new();
        o.set("time", JsValue::Number(m.time));
        o.set("duration", JsValue::Number(m.duration));
        o.set("comment", JsValue::String(m.comment.clone()));
        o.set("chapter", JsValue::String(m.chapter.clone()));
        o.set("url", JsValue::String(m.url.clone()));
        o.set("index", JsValue::Number(index_1based as f64));
        JsValue::object(o)
    }

    fn sample_layer_image(&self, layer: &Layer, pt: &[f64], radius: &[f64]) -> JsValue {
        let x = pt.first().copied().unwrap_or(0.0);
        let y = pt.get(1).copied().unwrap_or(0.0);
        let rx = radius.first().copied().unwrap_or(0.5).max(0.0);
        let ry = radius.get(1).copied().unwrap_or(rx).max(0.0);

        if let Some(src_id) = layer.source_id
            && let Some(footage) = self.project.footage_by_id(src_id)
            && let Some(ref img) = footage.cached_image
            && !img.is_empty()
        {
            // Area average over [x - rx, x + rx] x [y - ry, y + ry]
            let steps_x = (rx.ceil() as i32 * 2 + 1).clamp(1, 9);
            let steps_y = (ry.ceil() as i32 * 2 + 1).clamp(1, 9);
            let mut acc = [0.0_f64; 4];
            let mut n = 0.0_f64;
            for sy in 0..steps_y {
                let fy = if steps_y == 1 { 0.0 } else { (sy as f64 / (steps_y - 1) as f64) * 2.0 - 1.0 };
                for sx in 0..steps_x {
                    let fx = if steps_x == 1 { 0.0 } else { (sx as f64 / (steps_x - 1) as f64) * 2.0 - 1.0 };
                    let p = img.sample_bilinear((x + fx * rx) as f32, (y + fy * ry) as f32);
                    for c in 0..4 {
                        acc[c] += p[c] as f64;
                    }
                    n += 1.0;
                }
            }
            return JsValue::from_f64_slice(&[acc[0] / n, acc[1] / n, acc[2] / n, acc[3] / n]);
        }

        if let Some(c) = layer.solid_color {
            let (w, h) = layer_dimensions(self.project, self.comp, layer);
            if x >= 0.0 && y >= 0.0 && x <= w && y <= h {
                return JsValue::from_f64_slice(&c);
            }
        }
        JsValue::from_f64_slice(&[0.0, 0.0, 0.0, 0.0])
    }
}

impl HostBridge for ExprHost<'_> {
    fn get_global(&mut self, name: &str) -> Option<JsValue> {
        // AE expressions allow calling layer methods like `effect("Blur")` or `mask(1)` directly without `thisLayer.`!
        match name {
            "effect" | "mask" | "toComp" | "fromComp" | "toWorld" | "fromWorld" | "toCompVec" | "fromCompVec" | "toWorldVec" | "fromWorldVec"
            | "sourceRectAtTime" | "sampleImage" => Some(JsValue::Host(HostObj::new("LayerMethod", self.comp.id, self.layer.uid, name))),
            "marker" => Some(JsValue::Host(HostObj::new("MarkerGroup", self.comp.id, self.layer.uid, "layer"))),
            "hasParent" => Some(JsValue::Bool(self.layer.parent_id.is_some())),
            "parent" => self.layer.parent_id.map(|pid| JsValue::Host(HostObj::new("Layer", self.comp.id, pid, ""))),
            "active" => Some(JsValue::Bool(self.layer.enabled && self.layer.is_active_at(self.time))),
            "enabled" => Some(JsValue::Bool(self.layer.enabled)),
            _ => None,
        }
    }

    fn call_native(&mut self, eval: &mut Evaluator, fn_id: u32, _this_val: &JsValue, args: &[JsValue]) -> Result<JsValue, EvalError> {
        match fn_id {
            FN_ADD => {
                let a = self.arg_vec(args, 0);
                let b = self.arg_vec(args, 1);
                let n = a.len().max(b.len());
                let out: Vec<f64> = (0..n).map(|i| a.get(i).copied().unwrap_or(0.0) + b.get(i).copied().unwrap_or(0.0)).collect();
                Ok(vec_or_scalar(out, args))
            }
            FN_SUB => {
                let a = self.arg_vec(args, 0);
                let b = self.arg_vec(args, 1);
                let n = a.len().max(b.len());
                let out: Vec<f64> = (0..n).map(|i| a.get(i).copied().unwrap_or(0.0) - b.get(i).copied().unwrap_or(0.0)).collect();
                Ok(vec_or_scalar(out, args))
            }
            FN_MUL => {
                let v = self.arg_vec(args, 0);
                let k = self.arg_f64(args, 1, 1.0);
                let out: Vec<f64> = v.into_iter().map(|x| x * k).collect();
                Ok(if matches!(self.coerce_arg(args.first()), JsValue::Array(_)) { JsValue::from_f64_slice(&out) } else { JsValue::Number(out[0]) })
            }
            FN_DIV => {
                let v = self.arg_vec(args, 0);
                let k = self.arg_f64(args, 1, 1.0);
                let out: Vec<f64> = v.into_iter().map(|x| x / k).collect();
                Ok(if matches!(self.coerce_arg(args.first()), JsValue::Array(_)) { JsValue::from_f64_slice(&out) } else { JsValue::Number(out[0]) })
            }
            FN_CLAMP => {
                let val = self.coerce_arg(args.first());
                let lo = self.coerce_arg(args.get(1));
                let hi = self.coerce_arg(args.get(2));
                if let JsValue::Array(_) = val {
                    let vv = val.as_num_vec().unwrap_or_default();
                    let lv = lo.as_num_vec().unwrap_or_else(|| vec![lo.to_number()]);
                    let hv = hi.as_num_vec().unwrap_or_else(|| vec![hi.to_number()]);
                    let out: Vec<f64> = vv
                        .iter()
                        .enumerate()
                        .map(|(i, &x)| {
                            let a = lv.get(i).or_else(|| lv.first()).copied().unwrap_or(0.0);
                            let b = hv.get(i).or_else(|| hv.first()).copied().unwrap_or(1.0);
                            if x.is_nan() || a.is_nan() || b.is_nan() {
                                f64::NAN
                            } else {
                                let (mn, mx) = if a <= b { (a, b) } else { (b, a) };
                                x.clamp(mn, mx)
                            }
                        })
                        .collect();
                    Ok(JsValue::from_f64_slice(&out))
                } else {
                    let x = val.to_number();
                    let a = lo.to_number();
                    let b = hi.to_number();
                    let out = if x.is_nan() || a.is_nan() || b.is_nan() {
                        f64::NAN
                    } else {
                        let (mn, mx) = if a <= b { (a, b) } else { (b, a) };
                        x.clamp(mn, mx)
                    };
                    Ok(JsValue::Number(out))
                }
            }
            FN_DOT => {
                let a = self.arg_vec(args, 0);
                let b = self.arg_vec(args, 1);
                let sum: f64 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
                Ok(JsValue::Number(sum))
            }
            FN_CROSS => {
                let a = self.arg_vec(args, 0);
                let b = self.arg_vec(args, 1);
                let (ax, ay, az) = (a.first().copied().unwrap_or(0.0), a.get(1).copied().unwrap_or(0.0), a.get(2).copied().unwrap_or(0.0));
                let (bx, by, bz) = (b.first().copied().unwrap_or(0.0), b.get(1).copied().unwrap_or(0.0), b.get(2).copied().unwrap_or(0.0));
                Ok(JsValue::from_f64_slice(&[ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]))
            }
            FN_NORMALIZE => {
                let v = self.arg_vec(args, 0);
                let len = v.iter().map(|x| x * x).sum::<f64>().sqrt();
                let out: Vec<f64> = if len > 1e-12 { v.into_iter().map(|x| x / len).collect() } else { vec![0.0; v.len()] };
                Ok(JsValue::from_f64_slice(&out))
            }
            FN_LENGTH => {
                let a = self.arg_vec(args, 0);
                if args.len() >= 2 {
                    let b = self.arg_vec(args, 1);
                    let n = a.len().max(b.len());
                    let dist = (0..n)
                        .map(|i| {
                            let d = a.get(i).copied().unwrap_or(0.0) - b.get(i).copied().unwrap_or(0.0);
                            d * d
                        })
                        .sum::<f64>()
                        .sqrt();
                    Ok(JsValue::Number(dist))
                } else {
                    let len = a.iter().map(|x| x * x).sum::<f64>().sqrt();
                    Ok(JsValue::Number(len))
                }
            }
            FN_LOOK_AT => {
                let from = self.arg_vec(args, 0);
                let at = self.arg_vec(args, 1);
                let dx = at.first().copied().unwrap_or(0.0) - from.first().copied().unwrap_or(0.0);
                let dy = at.get(1).copied().unwrap_or(0.0) - from.get(1).copied().unwrap_or(0.0);
                let dz = at.get(2).copied().unwrap_or(0.0) - from.get(2).copied().unwrap_or(0.0);
                let horiz = (dx * dx + dz * dz).sqrt();
                let rx = (-dy).atan2(horiz).to_degrees();
                let ry = dx.atan2(dz).to_degrees();
                Ok(JsValue::from_f64_slice(&[rx, ry, 0.0]))
            }
            FN_LINEAR => Ok(self.eval_interp(args, InterpCurve::Linear)),
            FN_EASE => Ok(self.eval_interp(args, InterpCurve::Ease)),
            FN_EASE_IN => Ok(self.eval_interp(args, InterpCurve::EaseIn)),
            FN_EASE_OUT => Ok(self.eval_interp(args, InterpCurve::EaseOut)),
            FN_DEG_TO_RAD => Ok(JsValue::Number(self.arg_f64(args, 0, 0.0).to_radians())),
            FN_RAD_TO_DEG => Ok(JsValue::Number(self.arg_f64(args, 0, 0.0).to_degrees())),
            FN_SEED_RANDOM => {
                let seed = self.arg_f64(args, 0, 0.0) as i64 as u64;
                let timeless = args.get(1).map(|v| self.coerce_arg(Some(v)).is_truthy()).unwrap_or(false);
                self.rng.user_seed = seed;
                self.rng.timeless = timeless;
                let frame = self.comp.frame_rate.time_to_frame(self.time);
                self.rng.reseed(self.layer.uid, self.prop.uid, frame);
                Ok(JsValue::Undefined)
            }
            FN_RANDOM => Ok(self.eval_random(args, false)),
            FN_GAUSS_RANDOM => Ok(self.eval_random(args, true)),
            FN_NOISE => {
                let v = self.arg_vec(args, 0);
                let n = match v.len() {
                    0 => 0.0,
                    1 => perlin_noise_1d(v[0]),
                    2 => perlin_noise_2d(v[0], v[1]),
                    _ => perlin_noise_3d(v[0], v[1], v[2]),
                };
                Ok(JsValue::Number(n))
            }
            FN_WIGGLE => {
                let freq = self.arg_f64(args, 0, 1.0);
                let amp = self.arg_f64(args, 1, 50.0);
                let octaves = self.arg_f64(args, 2, 1.0).max(1.0) as usize;
                let amp_mult = self.arg_f64(args, 3, 0.5);
                let t = self.arg_f64(args, 4, self.time);
                Ok(self.eval_wiggle(self.prop, self.layer.uid, freq, amp, octaves, amp_mult, t))
            }
            FN_TEMPORAL_WIGGLE => {
                let freq = self.arg_f64(args, 0, 1.0);
                let amp = self.arg_f64(args, 1, 0.5);
                let octaves = self.arg_f64(args, 2, 1.0).max(1.0) as usize;
                let amp_mult = self.arg_f64(args, 3, 0.5);
                let t = self.arg_f64(args, 4, self.time);
                Ok(self.eval_temporal_wiggle(self.prop, self.layer.uid, freq, amp, octaves, amp_mult, t))
            }
            FN_SMOOTH => {
                let width = self.arg_f64(args, 0, 0.2);
                let samples = self.arg_f64(args, 1, 5.0).max(1.0) as usize;
                let t = self.arg_f64(args, 2, self.time);
                Ok(self.eval_smooth(self.prop, width, samples, t))
            }
            FN_POSTERIZE_TIME => {
                let fps = self.arg_f64(args, 0, self.comp.frame_rate.as_f64());
                let quantized = if fps > 0.0 && fps.is_finite() { (self.time * fps).floor() / fps } else { 0.0 };
                self.time = quantized;
                let frame = self.comp.frame_rate.time_to_frame(quantized);
                self.rng.reseed(self.layer.uid, self.prop.uid, frame);
                // Update live `time`, `value`, `velocity`, `speed` bindings in global env!
                eval.define_global("time", JsValue::Number(quantized));
                eval.define_global("value", prop_value_to_js(&self.prop.eval_at(quantized)));
                eval.define_global("velocity", prop_value_to_js(&self.prop.velocity_at(quantized)));
                eval.define_global("speed", JsValue::Number(self.prop.speed_at(quantized)));
                Ok(JsValue::Undefined)
            }
            FN_LOOP_IN | FN_LOOP_OUT | FN_LOOP_IN_DUR | FN_LOOP_OUT_DUR => {
                let is_out = matches!(fn_id, FN_LOOP_OUT | FN_LOOP_OUT_DUR);
                let is_dur = matches!(fn_id, FN_LOOP_IN_DUR | FN_LOOP_OUT_DUR);
                let mode = args
                    .first()
                    .map(|v| self.coerce_arg(Some(v)).to_js_string())
                    .filter(|s| !s.is_empty() && s != "undefined")
                    .unwrap_or_else(|| "cycle".to_string());
                let count = self.arg_f64(args, 1, 0.0);
                Ok(self.eval_loop(self.prop, is_out, is_dur, &mode, count))
            }
            FN_TIME_TO_FRAMES => {
                let t = self.arg_f64(args, 0, self.time);
                let fps = self.arg_f64(args, 1, self.comp.frame_rate.as_f64());
                Ok(JsValue::Number((t * fps).floor()))
            }
            FN_FRAMES_TO_TIME => {
                let frames = self.arg_f64(args, 0, 0.0);
                let fps = self.arg_f64(args, 1, self.comp.frame_rate.as_f64());
                Ok(JsValue::Number(if fps > 0.0 { frames / fps } else { 0.0 }))
            }
            FN_TIME_TO_TIMECODE | FN_TIME_TO_CURRENT_FORMAT => {
                let t = self.arg_f64(args, 0, self.time);
                let base = self.arg_f64(args, 1, self.comp.frame_rate.as_f64());
                let fr = crate::model::FrameRate::from_f64(base);
                let tc = Timecode::from_seconds(t, fr, false);
                Ok(JsValue::String(tc.format()))
            }
            FN_RGB_TO_HSL => {
                let v = self.arg_vec(args, 0);
                let (r, g, b, a) = (
                    v.first().copied().unwrap_or(0.0),
                    v.get(1).copied().unwrap_or(0.0),
                    v.get(2).copied().unwrap_or(0.0),
                    v.get(3).copied().unwrap_or(1.0),
                );
                let [h, s, l] = rgb_to_hsl(r, g, b);
                Ok(JsValue::from_f64_slice(&[h, s, l, a]))
            }
            FN_HSL_TO_RGB => {
                let v = self.arg_vec(args, 0);
                let (h, s, l, a) = (
                    v.first().copied().unwrap_or(0.0),
                    v.get(1).copied().unwrap_or(0.0),
                    v.get(2).copied().unwrap_or(0.0),
                    v.get(3).copied().unwrap_or(1.0),
                );
                let [r, g, b] = hsl_to_rgb(h, s, l);
                Ok(JsValue::from_f64_slice(&[r, g, b, a]))
            }
            FN_COMP => {
                let name = self.coerce_arg(args.first()).to_js_string();
                let c = self
                    .project
                    .comp_by_name(&name)
                    .ok_or_else(|| EvalError::Runtime(format!("Composition '{name}' not found")))?;
                Ok(JsValue::Host(HostObj::new("Comp", c.id, 0, "")))
            }
            FN_FOOTAGE => {
                let name = self.coerce_arg(args.first()).to_js_string();
                let f = self
                    .project
                    .items
                    .iter()
                    .find_map(|it| match it {
                        crate::model::ProjectItem::Footage(f) if f.name == name => Some(f),
                        _ => None,
                    })
                    .ok_or_else(|| EvalError::Runtime(format!("Footage '{name}' not found")))?;
                Ok(JsValue::Host(HostObj::new("Footage", f.id, 0, "")))
            }
            FN_CREATE_PATH => {
                let pts = args.first().cloned().unwrap_or_else(|| JsValue::array(Vec::new()));
                let in_t = args.get(1).cloned().unwrap_or_else(|| JsValue::array(Vec::new()));
                let out_t = args.get(2).cloned().unwrap_or_else(|| JsValue::array(Vec::new()));
                let closed = args.get(3).map(|v| v.is_truthy()).unwrap_or(true);
                let mut obj = JsObject::new();
                obj.set("__is_path", JsValue::Bool(true));
                obj.set("points", pts);
                obj.set("inTangents", in_t);
                obj.set("outTangents", out_t);
                obj.set("isClosed", JsValue::Bool(closed));
                Ok(JsValue::object(obj))
            }
            FN_VALUE_AT_TIME => {
                let t = self.arg_f64(args, 0, self.time);
                Ok(prop_value_to_js(&self.prop.eval_at(t)))
            }
            FN_VELOCITY_AT_TIME => {
                let t = self.arg_f64(args, 0, self.time);
                Ok(prop_value_to_js(&self.prop.velocity_at(t)))
            }
            FN_SPEED_AT_TIME => {
                let t = self.arg_f64(args, 0, self.time);
                Ok(JsValue::Number(self.prop.speed_at(t)))
            }
            FN_KEY => {
                let idx = self.arg_f64(args, 0, 1.0).round() as usize;
                self.key_object(self.prop, idx)
            }
            FN_NEAREST_KEY => {
                let t = self.arg_f64(args, 0, self.time);
                self.nearest_key_object(self.prop, t)
            }
            FN_PROPERTY_GROUP => {
                let count = self.arg_f64(args, 0, 1.0).max(0.0).round() as usize;
                Ok(self.property_group_for(self.comp.id, self.layer.uid, &self.this_prop_loc, count))
            }
            _ => Err(EvalError::Runtime(format!("Unknown expression builtin id {fn_id}"))),
        }
    }

    fn get_host_prop(&mut self, _eval: &mut Evaluator, obj: &HostObj, key: &str) -> Result<Option<JsValue>, EvalError> {
        match obj.tag {
            "Comp" => {
                let Some(comp) = self.resolve_comp(obj.id) else {
                    return Ok(None);
                };
                let val = match key {
                    "name" => JsValue::String(comp.name.clone()),
                    "width" => JsValue::Number(comp.width as f64),
                    "height" => JsValue::Number(comp.height as f64),
                    "duration" => JsValue::Number(comp.duration),
                    "frameDuration" => JsValue::Number(comp.frame_rate.frame_duration()),
                    "frameRate" => JsValue::Number(comp.frame_rate.as_f64()),
                    "pixelAspect" => JsValue::Number(comp.pixel_aspect),
                    "numLayers" => JsValue::Number(comp.layers.len() as f64),
                    "displayStartTime" => JsValue::Number(0.0),
                    "shutterAngle" => JsValue::Number(comp.shutter_angle),
                    "shutterPhase" => JsValue::Number(comp.shutter_phase),
                    "bgColor" => JsValue::from_f64_slice(&comp.bg_color),
                    "marker" => JsValue::Host(HostObj::new("MarkerGroup", comp.id, 0, "comp")),
                    "activeCamera" => comp
                        .layers
                        .iter()
                        .find(|l| l.kind == LayerKind::Camera && l.enabled && l.is_active_at(self.time))
                        .map(|cam| JsValue::Host(HostObj::new("Layer", comp.id, cam.uid, "")))
                        .unwrap_or(JsValue::Undefined),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "Layer" => {
                let Some((comp, layer)) = self.resolve_layer(obj.id, obj.sub_id) else {
                    return Ok(None);
                };
                let (w, h) = layer_dimensions(self.project, comp, layer);
                let val = match key {
                    "name" => JsValue::String(layer.name.clone()),
                    "index" => JsValue::Number(self.layer_index_1based(comp, layer.uid) as f64),
                    "inPoint" => JsValue::Number(layer.in_point),
                    "outPoint" => JsValue::Number(layer.out_point),
                    "startTime" => JsValue::Number(layer.start_time),
                    "width" => JsValue::Number(w),
                    "height" => JsValue::Number(h),
                    "hasVideo" => JsValue::Bool(!matches!(layer.kind, LayerKind::Camera | LayerKind::Light)),
                    "hasAudio" => JsValue::Bool(layer.audio_enabled),
                    "enabled" => JsValue::Bool(layer.enabled),
                    "active" => JsValue::Bool(layer.enabled && layer.is_active_at(self.time)),
                    "audioActive" => JsValue::Bool(layer.audio_enabled && layer.is_active_at(self.time)),
                    "hasParent" => JsValue::Bool(layer.parent_id.is_some()),
                    "parent" => layer
                        .parent_id
                        .map(|pid| JsValue::Host(HostObj::new("Layer", comp.id, pid, "")))
                        .unwrap_or(JsValue::Undefined),
                    "source" => {
                        if let Some(sid) = layer.source_id {
                            if self.project.comp_by_id(sid).is_some() {
                                JsValue::Host(HostObj::new("Comp", sid, 0, ""))
                            } else if self.project.footage_by_id(sid).is_some() {
                                JsValue::Host(HostObj::new("Footage", sid, 0, ""))
                            } else {
                                JsValue::Undefined
                            }
                        } else {
                            JsValue::Undefined
                        }
                    }
                    "transform" => JsValue::Host(HostObj::new("Group", comp.id, layer.uid, "Transform")),
                    "anchorPoint" => self.make_prop_host(comp.id, layer.uid, PropLoc::Transform(1)),
                    "position" => self.make_prop_host(comp.id, layer.uid, PropLoc::Transform(2)),
                    "scale" => self.make_prop_host(comp.id, layer.uid, PropLoc::Transform(6)),
                    "orientation" => self.make_prop_host(comp.id, layer.uid, PropLoc::Transform(7)),
                    "xRotation" => self.make_prop_host(comp.id, layer.uid, PropLoc::Transform(8)),
                    "yRotation" => self.make_prop_host(comp.id, layer.uid, PropLoc::Transform(9)),
                    "zRotation" | "rotation" => self.make_prop_host(comp.id, layer.uid, PropLoc::Transform(10)),
                    "opacity" => self.make_prop_host(comp.id, layer.uid, PropLoc::Transform(11)),
                    "text" => JsValue::Host(HostObj::new("Group", comp.id, layer.uid, "Text")),
                    "materialOption" => JsValue::Host(HostObj::new("Group", comp.id, layer.uid, "Material Options")),
                    "cameraOption" => JsValue::Host(HostObj::new("Group", comp.id, layer.uid, "Camera Options")),
                    "lightOption" => JsValue::Host(HostObj::new("Group", comp.id, layer.uid, "Light Options")),
                    "audioLevels" => self.make_prop_host(comp.id, layer.uid, PropLoc::AudioLevels),
                    "timeRemap" => self.make_prop_host(comp.id, layer.uid, PropLoc::TimeRemap),
                    "marker" => JsValue::Host(HostObj::new("MarkerGroup", comp.id, layer.uid, "layer")),
                    "comment" => JsValue::String(layer.comment.clone()),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "Group" => {
                let Some((_, layer)) = self.resolve_layer(obj.id, obj.sub_id) else {
                    return Ok(None);
                };
                match key {
                    "name" => return Ok(Some(JsValue::String(obj.aux.clone()))),
                    "propertyIndex" => {
                        let idx = match obj.aux.as_str() {
                            "Masks" => 1,
                            "Effects" => 2,
                            "Transform" => 3,
                            "Audio" => 4,
                            _ => 1,
                        };
                        return Ok(Some(JsValue::Number(idx as f64)));
                    }
                    "numProperties" => {
                        let count = match obj.aux.as_str() {
                            "Effects" => layer.effects.len(),
                            "Masks" => layer.masks.len(),
                            "Transform" => 11,
                            "Contents" => layer.shapes.len(),
                            _ => 0,
                        };
                        return Ok(Some(JsValue::Number(count as f64)));
                    }
                    _ => {}
                }
                match obj.aux.as_str() {
                    "Transform" => {
                        if let Some(loc) = transform_loc_by_name(&normalize_key(key)) {
                            return Ok(Some(self.make_prop_host(obj.id, obj.sub_id, loc)));
                        }
                    }
                    "Text" => {
                        if normalize_key(key) == "sourcetext" {
                            return Ok(Some(self.make_prop_host(obj.id, obj.sub_id, PropLoc::TextSource)));
                        }
                    }
                    "Material Options" => {
                        if let Some(loc) = material_loc_by_name(&normalize_key(key)) {
                            return Ok(Some(self.make_prop_host(obj.id, obj.sub_id, loc)));
                        }
                    }
                    "Camera Options" => {
                        if let Some(loc) = camera_loc_by_name(&normalize_key(key)) {
                            return Ok(Some(self.make_prop_host(obj.id, obj.sub_id, loc)));
                        }
                    }
                    "Light Options" => {
                        if let Some(loc) = light_loc_by_name(&normalize_key(key)) {
                            return Ok(Some(self.make_prop_host(obj.id, obj.sub_id, loc)));
                        }
                    }
                    _ => {}
                }
                Ok(None)
            }
            "Effect" => {
                let Some((_, layer)) = self.resolve_layer(obj.id, obj.sub_id) else {
                    return Ok(None);
                };
                let Ok(eff_idx) = obj.aux.parse::<usize>() else {
                    return Ok(None);
                };
                let Some(eff) = layer.effects.get(eff_idx) else {
                    return Ok(None);
                };
                match key {
                    "name" => Ok(Some(JsValue::String(eff.name.clone()))),
                    "active" | "enabled" => Ok(Some(JsValue::Bool(eff.enabled))),
                    "propertyIndex" => Ok(Some(JsValue::Number((eff_idx + 1) as f64))),
                    "numProperties" => Ok(Some(JsValue::Number(eff.params.len() as f64))),
                    _ => Ok(None),
                }
            }
            "Mask" => {
                let Some((_, layer)) = self.resolve_layer(obj.id, obj.sub_id) else {
                    return Ok(None);
                };
                let Ok(mask_idx) = obj.aux.parse::<usize>() else {
                    return Ok(None);
                };
                let Some(mask) = layer.masks.get(mask_idx) else {
                    return Ok(None);
                };
                let val = match key {
                    "name" => JsValue::String(mask.name.clone()),
                    "inverted" => JsValue::Bool(mask.inverted),
                    "propertyIndex" => JsValue::Number((mask_idx + 1) as f64),
                    "maskPath" => self.make_prop_host(obj.id, obj.sub_id, PropLoc::MaskProp(mask_idx, 0)),
                    "maskFeather" => self.make_prop_host(obj.id, obj.sub_id, PropLoc::MaskProp(mask_idx, 1)),
                    "maskOpacity" => self.make_prop_host(obj.id, obj.sub_id, PropLoc::MaskProp(mask_idx, 2)),
                    "maskExpansion" => self.make_prop_host(obj.id, obj.sub_id, PropLoc::MaskProp(mask_idx, 3)),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "Property" => {
                let Some(prop) = self.resolve_property(obj) else {
                    return Ok(None);
                };
                let loc = PropLoc::decode(&obj.aux);
                let val = match key {
                    "value" => prop_value_to_js(&prop.eval_at(self.time)),
                    "velocity" => prop_value_to_js(&prop.velocity_at(self.time)),
                    "speed" => JsValue::Number(prop.speed_at(self.time)),
                    "numKeys" => JsValue::Number(prop.keyframes.len() as f64),
                    "name" => JsValue::String(prop.name.clone()),
                    "matchName" => JsValue::String(prop.match_name.clone()),
                    "propertyIndex" => JsValue::Number(loc.property_index() as f64),
                    "style" if loc == PropLoc::TextSource => {
                        if let Some((_, layer)) = self.resolve_layer(obj.id, obj.sub_id)
                            && let Some(ref td) = layer.text
                        {
                            let mut s = JsObject::new();
                            s.set("fontSize", JsValue::Number(td.font_size));
                            s.set("font", JsValue::String(td.font_family.clone()));
                            s.set("fillColor", JsValue::from_f64_slice(&td.fill_color));
                            s.set("strokeColor", JsValue::from_f64_slice(&td.stroke_color));
                            s.set("applyFill", JsValue::Bool(td.apply_fill));
                            s.set("applyStroke", JsValue::Bool(td.apply_stroke));
                            s.set("strokeWidth", JsValue::Number(td.stroke_width));
                            s.set("tracking", JsValue::Number(td.tracking));
                            s.set("text", JsValue::String(td.text_at(self.time)));
                            JsValue::object(s)
                        } else {
                            JsValue::empty_object()
                        }
                    }
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "MarkerGroup" => {
                if key == "numKeys" {
                    let len = self.resolve_markers(obj).map(|m| m.len()).unwrap_or(0);
                    return Ok(Some(JsValue::Number(len as f64)));
                }
                Ok(None)
            }
            "Footage" => {
                let Some(f) = self.project.footage_by_id(obj.id) else {
                    return Ok(None);
                };
                let val = match key {
                    "name" => JsValue::String(f.name.clone()),
                    "width" => JsValue::Number(f.width as f64),
                    "height" => JsValue::Number(f.height as f64),
                    "duration" => JsValue::Number(f.duration),
                    "frameDuration" => JsValue::Number(f.frame_rate.frame_duration()),
                    "sourceData" => f.data_json.as_ref().map(JsValue::from_json).unwrap_or(JsValue::Null),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            _ => Ok(None),
        }
    }

    fn call_host_obj(&mut self, eval: &mut Evaluator, obj: &HostObj, args: &[JsValue], _is_new: bool) -> Result<JsValue, EvalError> {
        match obj.tag {
            "LayerMethod" => {
                let layer_obj = HostObj::new("Layer", obj.id, obj.sub_id, "");
                self.call_host_method(eval, &layer_obj, &obj.aux, args)?
                    .ok_or_else(|| EvalError::Runtime(format!("Unknown layer method '{}'", obj.aux)))
            }
            "Comp" => {
                let comp = self.resolve_comp(obj.id).ok_or_else(|| EvalError::Runtime("Comp not found".to_string()))?;
                self.lookup_layer_in_comp(comp, args)
            }
            "Layer" => {
                let (_, layer) = self.resolve_layer(obj.id, obj.sub_id).ok_or_else(|| EvalError::Runtime("Layer not found".to_string()))?;
                let sel = self.coerce_arg(args.first());
                self.resolve_layer_child(obj.id, layer, &sel)
            }
            "Group" => {
                let (_, layer) = self.resolve_layer(obj.id, obj.sub_id).ok_or_else(|| EvalError::Runtime("Layer not found".to_string()))?;
                let sel = self.coerce_arg(args.first());
                match obj.aux.as_str() {
                    "Effects" => self.resolve_effect(obj.id, layer, &sel),
                    "Masks" => self.resolve_mask(obj.id, layer, &sel),
                    "Transform" => {
                        let loc = match sel {
                            JsValue::Number(n) => PropLoc::Transform(n.round().clamp(1.0, 11.0) as usize),
                            JsValue::String(s) => transform_loc_by_name(&normalize_key(&s))
                                .ok_or_else(|| EvalError::Runtime(format!("Transform property '{s}' not found")))?,
                            _ => return Err(EvalError::Runtime("Invalid transform property selector".to_string())),
                        };
                        Ok(self.make_prop_host(obj.id, obj.sub_id, loc))
                    }
                    "Text" => Ok(self.make_prop_host(obj.id, obj.sub_id, PropLoc::TextSource)),
                    _ => Err(EvalError::Runtime(format!("Group '{}' cannot be indexed", obj.aux))),
                }
            }
            "Effect" => {
                let (_, layer) = self.resolve_layer(obj.id, obj.sub_id).ok_or_else(|| EvalError::Runtime("Layer not found".to_string()))?;
                let eff_idx: usize = obj.aux.parse().map_err(|_| EvalError::Runtime("Invalid effect handle".to_string()))?;
                let sel = self.coerce_arg(args.first());
                self.resolve_effect_param(obj.id, layer, eff_idx, &sel)
            }
            "Mask" => {
                let mask_idx: usize = obj.aux.parse().map_err(|_| EvalError::Runtime("Invalid mask handle".to_string()))?;
                let sel = self.coerce_arg(args.first());
                let p_idx = match sel {
                    JsValue::Number(n) => (n.round() as usize).saturating_sub(1).min(3),
                    JsValue::String(s) => match normalize_key(&s).as_str() {
                        "maskpath" | "path" | "shape" => 0,
                        "maskfeather" | "feather" => 1,
                        "maskopacity" | "opacity" => 2,
                        "maskexpansion" | "expansion" | "offset" => 3,
                        _ => return Err(EvalError::Runtime(format!("Mask property '{s}' not found"))),
                    },
                    _ => return Err(EvalError::Runtime("Invalid mask property selector".to_string())),
                };
                Ok(self.make_prop_host(obj.id, obj.sub_id, PropLoc::MaskProp(mask_idx, p_idx)))
            }
            _ => Err(EvalError::Runtime(format!("Object '{}' is not callable", obj.tag))),
        }
    }

    fn call_host_method(&mut self, _eval: &mut Evaluator, obj: &HostObj, method: &str, args: &[JsValue]) -> Result<Option<JsValue>, EvalError> {
        match obj.tag {
            "Comp" => {
                let comp = self.resolve_comp(obj.id).ok_or_else(|| EvalError::Runtime("Comp not found".to_string()))?;
                match method {
                    "layer" => Ok(Some(self.lookup_layer_in_comp(comp, args)?)),
                    "layerByComment" => {
                        let comment = self.coerce_arg(args.first()).to_js_string();
                        let l = comp
                            .layers
                            .iter()
                            .find(|l| l.comment == comment)
                            .ok_or_else(|| EvalError::Runtime(format!("No layer with comment '{comment}'")))?;
                        Ok(Some(JsValue::Host(HostObj::new("Layer", comp.id, l.uid, ""))))
                    }
                    _ => Ok(None),
                }
            }
            "Layer" => {
                let (comp, layer) = self.resolve_layer(obj.id, obj.sub_id).ok_or_else(|| EvalError::Runtime("Layer not found".to_string()))?;
                match method {
                    "effect" => {
                        let sel = self.coerce_arg(args.first());
                        Ok(Some(self.resolve_effect(comp.id, layer, &sel)?))
                    }
                    "mask" => {
                        let sel = self.coerce_arg(args.first());
                        Ok(Some(self.resolve_mask(comp.id, layer, &sel)?))
                    }
                    "sourceRectAtTime" => {
                        let t = self.arg_f64(args, 0, self.time);
                        let _extents = args.get(1).map(|v| v.is_truthy()).unwrap_or(false);
                        let rect = compute_source_rect(self.project, comp, layer, t);
                        let mut o = JsObject::new();
                        o.set("left", JsValue::Number(rect[0]));
                        o.set("top", JsValue::Number(rect[1]));
                        o.set("width", JsValue::Number(rect[2]));
                        o.set("height", JsValue::Number(rect[3]));
                        Ok(Some(JsValue::object(o)))
                    }
                    "toComp" | "toWorld" => {
                        let pt = self.arg_vec(args, 0);
                        let t = self.arg_f64(args, 1, self.time);
                        let mat = layer_world_matrix(comp, layer, t);
                        let res = mat.transform_point(vec_to_pt3(&pt));
                        Ok(Some(format_space_vec(res, layer.is_3d || pt.len() >= 3)))
                    }
                    "fromComp" | "fromWorld" => {
                        let pt = self.arg_vec(args, 0);
                        let t = self.arg_f64(args, 1, self.time);
                        let mat = layer_world_matrix(comp, layer, t).inverse().unwrap_or(Mat4::identity());
                        let res = mat.transform_point(vec_to_pt3(&pt));
                        Ok(Some(format_space_vec(res, layer.is_3d || pt.len() >= 3)))
                    }
                    "toCompVec" | "toWorldVec" => {
                        let v = self.arg_vec(args, 0);
                        let t = self.arg_f64(args, 1, self.time);
                        let mat = layer_world_matrix(comp, layer, t);
                        let res = mat.transform_vec(vec_to_pt3(&v));
                        Ok(Some(format_space_vec(res, layer.is_3d || v.len() >= 3)))
                    }
                    "fromCompVec" | "fromWorldVec" => {
                        let v = self.arg_vec(args, 0);
                        let t = self.arg_f64(args, 1, self.time);
                        let mat = layer_world_matrix(comp, layer, t).inverse().unwrap_or(Mat4::identity());
                        let res = mat.transform_vec(vec_to_pt3(&v));
                        Ok(Some(format_space_vec(res, layer.is_3d || v.len() >= 3)))
                    }
                    "sampleImage" => {
                        let pt = self.arg_vec(args, 0);
                        let rad = if args.len() >= 2 { self.arg_vec(args, 1) } else { vec![0.5, 0.5] };
                        Ok(Some(self.sample_layer_image(layer, &pt, &rad)))
                    }
                    _ => Ok(None),
                }
            }
            "Effect" => {
                if method == "propertyGroup" {
                    let count = self.arg_f64(args, 0, 1.0).max(0.0).round() as usize;
                    let res = match count {
                        0 => JsValue::Host(obj.clone()),
                        1 => JsValue::Host(HostObj::new("Group", obj.id, obj.sub_id, "Effects")),
                        2 => JsValue::Host(HostObj::new("Layer", obj.id, obj.sub_id, "")),
                        _ => JsValue::Host(HostObj::new("Comp", obj.id, 0, "")),
                    };
                    return Ok(Some(res));
                }
                Ok(None)
            }
            "Group" => {
                if method == "propertyGroup" {
                    let count = self.arg_f64(args, 0, 1.0).max(0.0).round() as usize;
                    let res = match count {
                        0 => JsValue::Host(obj.clone()),
                        1 => JsValue::Host(HostObj::new("Layer", obj.id, obj.sub_id, "")),
                        _ => JsValue::Host(HostObj::new("Comp", obj.id, 0, "")),
                    };
                    return Ok(Some(res));
                }
                Ok(None)
            }
            "Property" => {
                let Some(prop) = self.resolve_property(obj) else {
                    return Ok(None);
                };
                let loc = PropLoc::decode(&obj.aux);
                let res = match method {
                    "valueAtTime" => prop_value_to_js(&prop.eval_at(self.arg_f64(args, 0, self.time))),
                    "velocityAtTime" => prop_value_to_js(&prop.velocity_at(self.arg_f64(args, 0, self.time))),
                    "speedAtTime" => JsValue::Number(prop.speed_at(self.arg_f64(args, 0, self.time))),
                    "key" => {
                        let idx = self.arg_f64(args, 0, 1.0).round() as usize;
                        self.key_object(prop, idx)?
                    }
                    "nearestKey" => {
                        let t = self.arg_f64(args, 0, self.time);
                        self.nearest_key_object(prop, t)?
                    }
                    "propertyGroup" => {
                        let count = self.arg_f64(args, 0, 1.0).max(0.0).round() as usize;
                        self.property_group_for(obj.id, obj.sub_id, &loc, count)
                    }
                    "wiggle" => {
                        let freq = self.arg_f64(args, 0, 1.0);
                        let amp = self.arg_f64(args, 1, 50.0);
                        let oct = self.arg_f64(args, 2, 1.0).max(1.0) as usize;
                        let mult = self.arg_f64(args, 3, 0.5);
                        let t = self.arg_f64(args, 4, self.time);
                        self.eval_wiggle(prop, obj.sub_id, freq, amp, oct, mult, t)
                    }
                    "temporalWiggle" => {
                        let freq = self.arg_f64(args, 0, 1.0);
                        let amp = self.arg_f64(args, 1, 0.5);
                        let oct = self.arg_f64(args, 2, 1.0).max(1.0) as usize;
                        let mult = self.arg_f64(args, 3, 0.5);
                        let t = self.arg_f64(args, 4, self.time);
                        self.eval_temporal_wiggle(prop, obj.sub_id, freq, amp, oct, mult, t)
                    }
                    "smooth" => {
                        let width = self.arg_f64(args, 0, 0.2);
                        let samples = self.arg_f64(args, 1, 5.0).max(1.0) as usize;
                        let t = self.arg_f64(args, 2, self.time);
                        self.eval_smooth(prop, width, samples, t)
                    }
                    "loopIn" | "loopOut" | "loopInDuration" | "loopOutDuration" => {
                        let is_out = method.starts_with("loopOut");
                        let is_dur = method.ends_with("Duration");
                        let mode = args
                            .first()
                            .map(|v| self.coerce_arg(Some(v)).to_js_string())
                            .filter(|s| !s.is_empty() && s != "undefined")
                            .unwrap_or_else(|| "cycle".to_string());
                        let count = self.arg_f64(args, 1, 0.0);
                        self.eval_loop(prop, is_out, is_dur, &mode, count)
                    }
                    "points" => {
                        let t = self.arg_f64(args, 0, self.time);
                        let pts = prop
                            .eval_at(t)
                            .as_path()
                            .map(|p| p.vertices.iter().map(|v| JsValue::from_f64_slice(&v.pos)).collect())
                            .unwrap_or_default();
                        JsValue::array(pts)
                    }
                    "inTangents" => {
                        let t = self.arg_f64(args, 0, self.time);
                        let pts = prop
                            .eval_at(t)
                            .as_path()
                            .map(|p| p.vertices.iter().map(|v| JsValue::from_f64_slice(&v.in_tangent)).collect())
                            .unwrap_or_default();
                        JsValue::array(pts)
                    }
                    "outTangents" => {
                        let t = self.arg_f64(args, 0, self.time);
                        let pts = prop
                            .eval_at(t)
                            .as_path()
                            .map(|p| p.vertices.iter().map(|v| JsValue::from_f64_slice(&v.out_tangent)).collect())
                            .unwrap_or_default();
                        JsValue::array(pts)
                    }
                    "isClosed" => {
                        let t = self.arg_f64(args, 0, self.time);
                        JsValue::Bool(prop.eval_at(t).as_path().is_some_and(|p| p.closed))
                    }
                    _ => return Ok(None),
                };
                Ok(Some(res))
            }
            "MarkerGroup" => {
                let markers = self.resolve_markers(obj).unwrap_or(&[]);
                match method {
                    "key" => {
                        let sel = self.coerce_arg(args.first());
                        match sel {
                            JsValue::Number(n) => {
                                let idx = n.round() as i64;
                                if idx < 1 || (idx as usize) > markers.len() {
                                    return Err(EvalError::Runtime(format!("Marker index {idx} out of range (1..={})", markers.len())));
                                }
                                Ok(Some(Self::marker_to_js(&markers[(idx - 1) as usize], idx as usize)))
                            }
                            JsValue::String(name) => {
                                let (i, m) = markers
                                    .iter()
                                    .enumerate()
                                    .find(|(_, m)| m.comment == name)
                                    .ok_or_else(|| EvalError::Runtime(format!("Marker '{name}' not found")))?;
                                Ok(Some(Self::marker_to_js(m, i + 1)))
                            }
                            _ => Err(EvalError::Runtime("Invalid marker selector".to_string())),
                        }
                    }
                    "nearestKey" => {
                        let t = self.arg_f64(args, 0, self.time);
                        let (i, m) = markers
                            .iter()
                            .enumerate()
                            .min_by(|(_, a), (_, b)| (a.time - t).abs().total_cmp(&(b.time - t).abs()))
                            .ok_or_else(|| EvalError::Runtime("No markers available".to_string()))?;
                        Ok(Some(Self::marker_to_js(m, i + 1)))
                    }
                    _ => Ok(None),
                }
            }
            "Footage" => {
                if method == "dataValue" {
                    let Some(f) = self.project.footage_by_id(obj.id) else {
                        return Ok(Some(JsValue::Undefined));
                    };
                    let Some(ref root) = f.data_json else {
                        return Ok(Some(JsValue::Undefined));
                    };
                    let mut cur = root;
                    if let Some(JsValue::Array(path)) = args.first() {
                        for seg in path.borrow().iter() {
                            match seg {
                                JsValue::Number(n) => {
                                    if let Some(next) = cur.get(n.max(0.0) as usize) {
                                        cur = next;
                                    } else {
                                        return Ok(Some(JsValue::Undefined));
                                    }
                                }
                                _ => {
                                    let k = seg.to_js_string();
                                    if let Some(next) = cur.get(&k) {
                                        cur = next;
                                    } else {
                                        return Ok(Some(JsValue::Undefined));
                                    }
                                }
                            }
                        }
                    }
                    return Ok(Some(JsValue::from_json(cur)));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn coerce_host_value(&mut self, obj: &HostObj) -> Option<JsValue> {
        if obj.tag == "Property" {
            return self.resolve_property(obj).map(|p| prop_value_to_js(&p.eval_at(self.time)));
        }
        None
    }
}

#[derive(Clone, Copy)]
enum InterpCurve {
    Linear,
    Ease,
    EaseIn,
    EaseOut,
}

impl ExprHost<'_> {
    fn eval_interp(&mut self, args: &[JsValue], curve: InterpCurve) -> JsValue {
        let (t, t_min, t_max, v1, v2) = if args.len() >= 5 {
            (
                self.arg_f64(args, 0, 0.0),
                self.arg_f64(args, 1, 0.0),
                self.arg_f64(args, 2, 1.0),
                self.coerce_arg(args.get(3)),
                self.coerce_arg(args.get(4)),
            )
        } else {
            (
                self.arg_f64(args, 0, 0.0),
                0.0,
                1.0,
                self.coerce_arg(args.get(1)),
                self.coerce_arg(args.get(2)),
            )
        };

        let raw_u = if (t_max - t_min).abs() < 1e-12 {
            if t >= t_max { 1.0 } else { 0.0 }
        } else {
            ((t - t_min) / (t_max - t_min)).clamp(0.0, 1.0)
        };

        let u = match curve {
            InterpCurve::Linear => raw_u,
            InterpCurve::Ease => raw_u * raw_u * (3.0 - 2.0 * raw_u),
            InterpCurve::EaseIn => raw_u * raw_u * (2.0 - raw_u),
            InterpCurve::EaseOut => -raw_u * raw_u * raw_u + raw_u * raw_u + raw_u,
        };

        if matches!(v1, JsValue::Array(_)) || matches!(v2, JsValue::Array(_)) {
            let a = v1.as_num_vec().unwrap_or_else(|| vec![v1.to_number()]);
            let b = v2.as_num_vec().unwrap_or_else(|| vec![v2.to_number()]);
            let n = a.len().max(b.len());
            let out: Vec<f64> = (0..n)
                .map(|i| {
                    let x = a.get(i).copied().unwrap_or(0.0);
                    let y = b.get(i).copied().unwrap_or(0.0);
                    x + (y - x) * u
                })
                .collect();
            JsValue::from_f64_slice(&out)
        } else {
            let a = v1.to_number();
            let b = v2.to_number();
            JsValue::Number(a + (b - a) * u)
        }
    }

    fn eval_random(&mut self, args: &[JsValue], gauss: bool) -> JsValue {
        let a0 = self.coerce_arg(args.first());
        let a1 = self.coerce_arg(args.get(1));
        let mut draw = |lo: f64, hi: f64| -> f64 {
            let u = if gauss { self.rng.next_gauss() } else { self.rng.next_f64() };
            lo + (hi - lo) * u
        };
        match args.len() {
            0 => JsValue::Number(draw(0.0, 1.0)),
            1 => {
                if let JsValue::Array(_) = a0 {
                    let hv = a0.as_num_vec().unwrap_or_default();
                    let out: Vec<f64> = hv.into_iter().map(|h| draw(0.0, h)).collect();
                    JsValue::from_f64_slice(&out)
                } else {
                    JsValue::Number(draw(0.0, a0.to_number()))
                }
            }
            _ => {
                if matches!(a0, JsValue::Array(_)) || matches!(a1, JsValue::Array(_)) {
                    let lv = a0.as_num_vec().unwrap_or_else(|| vec![a0.to_number()]);
                    let hv = a1.as_num_vec().unwrap_or_else(|| vec![a1.to_number()]);
                    let n = lv.len().max(hv.len());
                    let out: Vec<f64> = (0..n)
                        .map(|i| {
                            let a = lv.get(i).copied().unwrap_or(0.0);
                            let b = hv.get(i).copied().unwrap_or(1.0);
                            draw(a, b)
                        })
                        .collect();
                    JsValue::from_f64_slice(&out)
                } else {
                    JsValue::Number(draw(a0.to_number(), a1.to_number()))
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Conversion Between PropValue and JsValue
// ---------------------------------------------------------------------------

/// Converts a model [`PropValue`] into a [`JsValue`].
pub fn prop_value_to_js(val: &PropValue) -> JsValue {
    match val {
        PropValue::Scalar(v) => JsValue::Number(*v),
        PropValue::Vec2(v) => JsValue::from_f64_slice(v),
        PropValue::Vec3(v) => JsValue::from_f64_slice(v),
        PropValue::Color(c) => JsValue::from_f64_slice(c),
        PropValue::Bool(b) => JsValue::Bool(*b),
        PropValue::Enum(i) => JsValue::Number(*i as f64),
        PropValue::Text(s) => JsValue::String(s.clone()),
        PropValue::Path(p) => {
            let mut obj = JsObject::new();
            obj.set("__is_path", JsValue::Bool(true));
            obj.set("points", JsValue::array(p.vertices.iter().map(|v| JsValue::from_f64_slice(&v.pos)).collect()));
            obj.set("inTangents", JsValue::array(p.vertices.iter().map(|v| JsValue::from_f64_slice(&v.in_tangent)).collect()));
            obj.set("outTangents", JsValue::array(p.vertices.iter().map(|v| JsValue::from_f64_slice(&v.out_tangent)).collect()));
            obj.set("isClosed", JsValue::Bool(p.closed));
            JsValue::object(obj)
        }
        PropValue::LayerRef(id) => id.map(|u| JsValue::Number(u as f64)).unwrap_or(JsValue::Null),
        PropValue::Custom(j) => JsValue::from_json(j),
    }
}

/// Converts a [`JsValue`] back into a [`PropValue`], adapting to the target property's template type.
pub fn js_to_prop_value(val: &JsValue, template: &PropValue) -> Result<PropValue, EvalError> {
    match template {
        PropValue::Scalar(_) => {
            let n = match val {
                JsValue::Array(arr) => arr.borrow().first().map(|v| v.to_number()).unwrap_or(0.0),
                other => other.to_number(),
            };
            if n.is_nan() {
                return Err(EvalError::Runtime("Expression evaluated to NaN for scalar property".to_string()));
            }
            Ok(PropValue::Scalar(n))
        }
        PropValue::Vec2(_) => {
            let v = val.as_num_vec().ok_or_else(|| EvalError::Runtime("Expected 2D numeric array for Vec2 property".to_string()))?;
            Ok(PropValue::Vec2([v.first().copied().unwrap_or(0.0), v.get(1).copied().unwrap_or(0.0)]))
        }
        PropValue::Vec3(_) => {
            let v = val.as_num_vec().ok_or_else(|| EvalError::Runtime("Expected numeric array for Vec3 property".to_string()))?;
            Ok(PropValue::Vec3([
                v.first().copied().unwrap_or(0.0),
                v.get(1).copied().unwrap_or(0.0),
                v.get(2).copied().unwrap_or(0.0),
            ]))
        }
        PropValue::Color(_) => {
            let v = val.as_num_vec().ok_or_else(|| EvalError::Runtime("Expected RGBA numeric array for Color property".to_string()))?;
            Ok(PropValue::Color([
                v.first().copied().unwrap_or(0.0),
                v.get(1).copied().unwrap_or(0.0),
                v.get(2).copied().unwrap_or(0.0),
                v.get(3).copied().unwrap_or(1.0),
            ]))
        }
        PropValue::Bool(_) => Ok(PropValue::Bool(val.is_truthy())),
        PropValue::Enum(_) => Ok(PropValue::Enum(val.to_number().round() as i32)),
        PropValue::Text(_) => Ok(PropValue::Text(val.to_js_string())),
        PropValue::Path(_) => {
            if let JsValue::Object(o) = val {
                let b = o.borrow();
                let pts = extract_2d_points(b.get("points"));
                let in_t = extract_2d_points(b.get("inTangents"));
                let out_t = extract_2d_points(b.get("outTangents"));
                let closed = b.get("isClosed").map(|v| v.is_truthy()).unwrap_or(true);
                let vertices = pts
                    .into_iter()
                    .enumerate()
                    .map(|(i, pos)| BezierVertex {
                        pos,
                        in_tangent: in_t.get(i).copied().unwrap_or([0.0, 0.0]),
                        out_tangent: out_t.get(i).copied().unwrap_or([0.0, 0.0]),
                    })
                    .collect();
                Ok(PropValue::Path(BezierPath { vertices, closed }))
            } else {
                Err(EvalError::Runtime("Expected Path object (from createPath) for Path property".to_string()))
            }
        }
        PropValue::LayerRef(_) => match val {
            JsValue::Null | JsValue::Undefined => Ok(PropValue::LayerRef(None)),
            JsValue::Host(h) if h.tag == "Layer" => Ok(PropValue::LayerRef(Some(h.sub_id))),
            JsValue::Number(n) if *n > 0.0 => Ok(PropValue::LayerRef(Some(*n as u64))),
            _ => Ok(PropValue::LayerRef(None)),
        },
        PropValue::Custom(_) => Ok(PropValue::Custom(val.to_json())),
    }
}

fn extract_2d_points(val: Option<&JsValue>) -> Vec<[f64; 2]> {
    let Some(JsValue::Array(arr)) = val else {
        return Vec::new();
    };
    arr.borrow()
        .iter()
        .map(|item| {
            let v = item.as_num_vec().unwrap_or_default();
            [v.first().copied().unwrap_or(0.0), v.get(1).copied().unwrap_or(0.0)]
        })
        .collect()
}

fn vec_or_scalar(out: Vec<f64>, args: &[JsValue]) -> JsValue {
    let any_arr = args.iter().any(|a| matches!(a, JsValue::Array(_)));
    if any_arr || out.len() > 1 { JsValue::from_f64_slice(&out) } else { JsValue::Number(out.first().copied().unwrap_or(0.0)) }
}

// ---------------------------------------------------------------------------
// Property Location Helpers
// ---------------------------------------------------------------------------

fn locate_property_in_layer(layer: &Layer, prop: &Property) -> PropLoc {
    let uid = prop.uid;
    let tf_list: [(usize, Option<&Property>); 11] = [
        (1, Some(&layer.transform.anchor_point)),
        (2, Some(&layer.transform.position)),
        (3, layer.transform.position_x.as_ref()),
        (4, layer.transform.position_y.as_ref()),
        (5, layer.transform.position_z.as_ref()),
        (6, Some(&layer.transform.scale)),
        (7, Some(&layer.transform.orientation)),
        (8, Some(&layer.transform.x_rotation)),
        (9, Some(&layer.transform.y_rotation)),
        (10, Some(&layer.transform.z_rotation)),
        (11, Some(&layer.transform.opacity)),
    ];
    for (idx, p) in tf_list {
        if let Some(p) = p
            && p.uid == uid
            && p.name == prop.name
        {
            return PropLoc::Transform(idx);
        }
    }
    for (ei, eff) in layer.effects.iter().enumerate() {
        for (pi, p) in eff.params.iter().enumerate() {
            if p.uid == uid && p.name == prop.name {
                return PropLoc::EffectParam(ei, pi);
            }
        }
    }
    for (mi, m) in layer.masks.iter().enumerate() {
        for (pi, p) in [&m.path, &m.feather, &m.opacity, &m.expansion].into_iter().enumerate() {
            if p.uid == uid && p.name == prop.name {
                return PropLoc::MaskProp(mi, pi);
            }
        }
    }
    if let Some(ref td) = layer.text
        && td.source_text.uid == uid
        && td.source_text.name == prop.name
    {
        return PropLoc::TextSource;
    }
    if layer.audio_levels.uid == uid && layer.audio_levels.name == prop.name {
        return PropLoc::AudioLevels;
    }
    if let Some(ref tr) = layer.time_remap
        && tr.uid == uid
        && tr.name == prop.name
    {
        return PropLoc::TimeRemap;
    }
    PropLoc::Direct
}

fn resolve_prop_loc<'a>(layer: &'a Layer, loc: &PropLoc) -> Option<&'a Property> {
    match loc {
        PropLoc::Direct => None,
        PropLoc::Transform(i) => match i {
            1 => Some(&layer.transform.anchor_point),
            2 => Some(&layer.transform.position),
            3 => layer.transform.position_x.as_ref(),
            4 => layer.transform.position_y.as_ref(),
            5 => layer.transform.position_z.as_ref(),
            6 => Some(&layer.transform.scale),
            7 => Some(&layer.transform.orientation),
            8 => Some(&layer.transform.x_rotation),
            9 => Some(&layer.transform.y_rotation),
            10 => Some(&layer.transform.z_rotation),
            11 => Some(&layer.transform.opacity),
            _ => None,
        },
        PropLoc::EffectParam(e, p) => layer.effects.get(*e).and_then(|ef: &EffectInstance| ef.params.get(*p)),
        PropLoc::MaskProp(m, p) => layer.masks.get(*m).and_then(|mk: &Mask| match p {
            0 => Some(&mk.path),
            1 => Some(&mk.feather),
            2 => Some(&mk.opacity),
            3 => Some(&mk.expansion),
            _ => None,
        }),
        PropLoc::TextSource => layer.text.as_ref().map(|t| &t.source_text),
        PropLoc::Material(i) => match i {
            1 => Some(&layer.material.casts_shadows),
            2 => Some(&layer.material.light_transmission),
            3 => Some(&layer.material.accepts_shadows),
            4 => Some(&layer.material.accepts_lights),
            5 => Some(&layer.material.ambient),
            6 => Some(&layer.material.diffuse),
            7 => Some(&layer.material.specular_intensity),
            8 => Some(&layer.material.specular_shininess),
            9 => Some(&layer.material.metal),
            _ => None,
        },
        PropLoc::Camera(i) => layer.camera.as_ref().and_then(|c| match i {
            1 => Some(&c.point_of_interest),
            2 => Some(&c.zoom),
            3 => Some(&c.depth_of_field),
            4 => Some(&c.focus_distance),
            5 => Some(&c.aperture),
            6 => Some(&c.blur_level),
            _ => None,
        }),
        PropLoc::Light(i) => layer.light.as_ref().and_then(|l| match i {
            1 => Some(&l.point_of_interest),
            2 => Some(&l.color),
            3 => Some(&l.intensity),
            4 => Some(&l.cone_angle),
            5 => Some(&l.cone_feather),
            6 => Some(&l.radius),
            7 => Some(&l.falloff_distance),
            8 => Some(&l.casts_shadows),
            9 => Some(&l.shadow_darkness),
            10 => Some(&l.shadow_diffusion),
            _ => None,
        }),
        PropLoc::AudioLevels => Some(&layer.audio_levels),
        PropLoc::TimeRemap => layer.time_remap.as_ref(),
        PropLoc::Path(p) => layer.property_by_path(p),
    }
}

fn transform_loc_by_name(norm: &str) -> Option<PropLoc> {
    match norm {
        "anchorpoint" | "anchor" | "adbeanchorpoint" => Some(PropLoc::Transform(1)),
        "position" | "pos" | "adbeposition" => Some(PropLoc::Transform(2)),
        "xposition" | "positionx" | "adbeposition0" => Some(PropLoc::Transform(3)),
        "yposition" | "positiony" | "adbeposition1" => Some(PropLoc::Transform(4)),
        "zposition" | "positionz" | "adbeposition2" => Some(PropLoc::Transform(5)),
        "scale" | "adbescale" => Some(PropLoc::Transform(6)),
        "orientation" | "adbeorientation" => Some(PropLoc::Transform(7)),
        "xrotation" | "rotationx" | "adberotatex" => Some(PropLoc::Transform(8)),
        "yrotation" | "rotationy" | "adberotatey" => Some(PropLoc::Transform(9)),
        "zrotation" | "rotationz" | "rotation" | "adberotatez" => Some(PropLoc::Transform(10)),
        "opacity" | "adbeopacity" => Some(PropLoc::Transform(11)),
        _ => None,
    }
}

fn material_loc_by_name(norm: &str) -> Option<PropLoc> {
    match norm {
        "castsshadows" => Some(PropLoc::Material(1)),
        "lighttransmission" => Some(PropLoc::Material(2)),
        "acceptsshadows" => Some(PropLoc::Material(3)),
        "acceptslights" => Some(PropLoc::Material(4)),
        "ambient" => Some(PropLoc::Material(5)),
        "diffuse" => Some(PropLoc::Material(6)),
        "specularintensity" => Some(PropLoc::Material(7)),
        "specularshininess" => Some(PropLoc::Material(8)),
        "metal" => Some(PropLoc::Material(9)),
        _ => None,
    }
}

fn camera_loc_by_name(norm: &str) -> Option<PropLoc> {
    match norm {
        "pointofinterest" | "poi" => Some(PropLoc::Camera(1)),
        "zoom" => Some(PropLoc::Camera(2)),
        "depthoffield" | "dof" => Some(PropLoc::Camera(3)),
        "focusdistance" => Some(PropLoc::Camera(4)),
        "aperture" => Some(PropLoc::Camera(5)),
        "blurlevel" => Some(PropLoc::Camera(6)),
        _ => None,
    }
}

fn light_loc_by_name(norm: &str) -> Option<PropLoc> {
    match norm {
        "pointofinterest" | "poi" => Some(PropLoc::Light(1)),
        "color" => Some(PropLoc::Light(2)),
        "intensity" => Some(PropLoc::Light(3)),
        "coneangle" => Some(PropLoc::Light(4)),
        "conefeather" => Some(PropLoc::Light(5)),
        "radius" => Some(PropLoc::Light(6)),
        "falloffdistance" => Some(PropLoc::Light(7)),
        "castsshadows" => Some(PropLoc::Light(8)),
        "shadowdarkness" => Some(PropLoc::Light(9)),
        "shadowdiffusion" => Some(PropLoc::Light(10)),
        _ => None,
    }
}

fn normalize_key(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

// ---------------------------------------------------------------------------
// Layer Dimensions, Source Rect, and 3D Affine Coordinate Space Transforms
// ---------------------------------------------------------------------------

fn layer_dimensions(project: &Project, comp: &Comp, layer: &Layer) -> (f64, f64) {
    if let Some([w, h]) = layer.solid_size {
        return (w as f64, h as f64);
    }
    if let Some(sid) = layer.source_id {
        if let Some(c) = project.comp_by_id(sid) {
            return (c.width as f64, c.height as f64);
        }
        if let Some(f) = project.footage_by_id(sid)
            && f.width > 0
            && f.height > 0
        {
            return (f.width as f64, f.height as f64);
        }
    }
    (comp.width as f64, comp.height as f64)
}

fn compute_source_rect(project: &Project, comp: &Comp, layer: &Layer, time: f64) -> [f64; 4] {
    match layer.kind {
        LayerKind::Text => {
            if let Some(ref td) = layer.text {
                let txt = td.text_at(time);
                let lines: Vec<&str> = txt.lines().collect();
                let line_count = lines.len().max(1) as f64;
                let max_chars = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f64;
                let char_w = td.font_size * 0.6 * (td.horizontal_scale / 100.0);
                let line_h = td.leading.unwrap_or(td.font_size * 1.2) * (td.vertical_scale / 100.0);
                let w = td.box_size.map(|b| b[0]).unwrap_or(max_chars * char_w);
                let h = td.box_size.map(|b| b[1]).unwrap_or(line_count * line_h);
                return [0.0, -td.font_size * 0.8, w, h];
            }
            [0.0, 0.0, 0.0, 0.0]
        }
        LayerKind::Shape => {
            let mut min_x = f64::INFINITY;
            let mut min_y = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            let mut max_y = f64::NEG_INFINITY;
            for s in &layer.shapes {
                match s {
                    crate::model::ShapeItem::Rect { size, position, .. } => {
                        let sz = size.eval_at(time).as_vec2().unwrap_or([100.0, 100.0]);
                        let pos = position.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
                        min_x = min_x.min(pos[0] - sz[0] * 0.5);
                        max_x = max_x.max(pos[0] + sz[0] * 0.5);
                        min_y = min_y.min(pos[1] - sz[1] * 0.5);
                        max_y = max_y.max(pos[1] + sz[1] * 0.5);
                    }
                    crate::model::ShapeItem::Ellipse { size, position, .. } => {
                        let sz = size.eval_at(time).as_vec2().unwrap_or([100.0, 100.0]);
                        let pos = position.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
                        min_x = min_x.min(pos[0] - sz[0] * 0.5);
                        max_x = max_x.max(pos[0] + sz[0] * 0.5);
                        min_y = min_y.min(pos[1] - sz[1] * 0.5);
                        max_y = max_y.max(pos[1] + sz[1] * 0.5);
                    }
                    crate::model::ShapeItem::Path { path, .. } => {
                        if let Some(p) = path.eval_at(time).as_path()
                            && let Some([x0, y0, x1, y1]) = p.bounds()
                        {
                            min_x = min_x.min(x0);
                            min_y = min_y.min(y0);
                            max_x = max_x.max(x1);
                            max_y = max_y.max(y1);
                        }
                    }
                    _ => {}
                }
            }
            if min_x.is_finite() { [min_x, min_y, (max_x - min_x).max(0.0), (max_y - min_y).max(0.0)] } else { [0.0, 0.0, 0.0, 0.0] }
        }
        _ => {
            let (w, h) = layer_dimensions(project, comp, layer);
            [0.0, 0.0, w, h]
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Mat4([[f64; 4]; 4]);

impl Mat4 {
    fn identity() -> Self {
        Self([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }

    fn translate(x: f64, y: f64, z: f64) -> Self {
        Self([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z], [0.0, 0.0, 0.0, 1.0]])
    }

    fn scale(x: f64, y: f64, z: f64) -> Self {
        Self([[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }

    fn rot_x(deg: f64) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        Self([[1.0, 0.0, 0.0, 0.0], [0.0, c, -s, 0.0], [0.0, s, c, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }

    fn rot_y(deg: f64) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        Self([[c, 0.0, s, 0.0], [0.0, 1.0, 0.0, 0.0], [-s, 0.0, c, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }

    fn rot_z(deg: f64) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        Self([[c, -s, 0.0, 0.0], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }

    fn mul(self, rhs: Self) -> Self {
        let mut out = [[0.0; 4]; 4];
        for r in 0..4 {
            for c in 0..4 {
                out[r][c] = self.0[r][0] * rhs.0[0][c] + self.0[r][1] * rhs.0[1][c] + self.0[r][2] * rhs.0[2][c] + self.0[r][3] * rhs.0[3][c];
            }
        }
        Self(out)
    }

    fn transform_point(self, p: [f64; 3]) -> [f64; 3] {
        [
            self.0[0][0] * p[0] + self.0[0][1] * p[1] + self.0[0][2] * p[2] + self.0[0][3],
            self.0[1][0] * p[0] + self.0[1][1] * p[1] + self.0[1][2] * p[2] + self.0[1][3],
            self.0[2][0] * p[0] + self.0[2][1] * p[1] + self.0[2][2] * p[2] + self.0[2][3],
        ]
    }

    fn transform_vec(self, v: [f64; 3]) -> [f64; 3] {
        [
            self.0[0][0] * v[0] + self.0[0][1] * v[1] + self.0[0][2] * v[2],
            self.0[1][0] * v[0] + self.0[1][1] * v[1] + self.0[1][2] * v[2],
            self.0[2][0] * v[0] + self.0[2][1] * v[1] + self.0[2][2] * v[2],
        ]
    }

    /// Affine 4x4 matrix inverse (top-left 3x3 + translation column).
    fn inverse(self) -> Option<Self> {
        let a = self.0[0][0];
        let b = self.0[0][1];
        let c = self.0[0][2];
        let d = self.0[1][0];
        let e = self.0[1][1];
        let f = self.0[1][2];
        let g = self.0[2][0];
        let h = self.0[2][1];
        let i = self.0[2][2];

        let c00 = e * i - f * h;
        let c01 = -(d * i - f * g);
        let c02 = d * h - e * g;
        let det = a * c00 + b * c01 + c * c02;
        if det.abs() < 1e-12 {
            return None;
        }
        let inv_det = 1.0 / det;
        let r00 = c00 * inv_det;
        let r01 = -(b * i - c * h) * inv_det;
        let r02 = (b * f - c * e) * inv_det;
        let r10 = c01 * inv_det;
        let r11 = (a * i - c * g) * inv_det;
        let r12 = -(a * f - c * d) * inv_det;
        let r20 = c02 * inv_det;
        let r21 = -(a * h - b * g) * inv_det;
        let r22 = (a * e - b * d) * inv_det;

        let tx = self.0[0][3];
        let ty = self.0[1][3];
        let tz = self.0[2][3];
        let itx = -(r00 * tx + r01 * ty + r02 * tz);
        let ity = -(r10 * tx + r11 * ty + r12 * tz);
        let itz = -(r20 * tx + r21 * ty + r22 * tz);

        Some(Self([[r00, r01, r02, itx], [r10, r11, r12, ity], [r20, r21, r22, itz], [0.0, 0.0, 0.0, 1.0]]))
    }
}

fn layer_local_matrix(layer: &Layer, t: f64) -> Mat4 {
    let ap = layer.transform.anchor_point.eval_at(t).as_vec3().unwrap_or([0.0; 3]);
    let pos = layer.transform.eval_position(t);
    let sc = layer.transform.scale.eval_at(t).as_vec3().unwrap_or([100.0, 100.0, 100.0]);
    let ori = layer.transform.orientation.eval_at(t).as_vec3().unwrap_or([0.0; 3]);
    let rx = layer.transform.x_rotation.eval_at(t).as_f64().unwrap_or(0.0);
    let ry = layer.transform.y_rotation.eval_at(t).as_f64().unwrap_or(0.0);
    let rz = layer.transform.z_rotation.eval_at(t).as_f64().unwrap_or(0.0);

    let mut m = Mat4::translate(pos[0], pos[1], if layer.is_3d { pos[2] } else { 0.0 });
    if layer.is_3d {
        m = m.mul(Mat4::rot_z(ori[2] + rz)).mul(Mat4::rot_y(ori[1] + ry)).mul(Mat4::rot_x(ori[0] + rx));
        m = m.mul(Mat4::scale(sc[0] * 0.01, sc[1] * 0.01, sc[2] * 0.01));
        m = m.mul(Mat4::translate(-ap[0], -ap[1], -ap[2]));
    } else {
        m = m.mul(Mat4::rot_z(rz));
        m = m.mul(Mat4::scale(sc[0] * 0.01, sc[1] * 0.01, 1.0));
        m = m.mul(Mat4::translate(-ap[0], -ap[1], 0.0));
    }
    m
}

fn layer_world_matrix(comp: &Comp, layer: &Layer, t: f64) -> Mat4 {
    let mut chain = vec![layer_local_matrix(layer, t)];
    let mut cur_parent = layer.parent_id;
    let mut depth = 0;
    while let Some(pid) = cur_parent
        && depth < 32
    {
        let Some(parent) = comp.layer_by_id(pid) else {
            break;
        };
        chain.push(layer_local_matrix(parent, t));
        cur_parent = parent.parent_id;
        depth += 1;
    }
    let mut world = Mat4::identity();
    for m in chain.into_iter().rev() {
        world = world.mul(m);
    }
    world
}

fn vec_to_pt3(v: &[f64]) -> [f64; 3] {
    [v.first().copied().unwrap_or(0.0), v.get(1).copied().unwrap_or(0.0), v.get(2).copied().unwrap_or(0.0)]
}

fn format_space_vec(p: [f64; 3], is_3d: bool) -> JsValue {
    if is_3d { JsValue::from_f64_slice(&p) } else { JsValue::from_f64_slice(&[p[0], p[1]]) }
}

// ---------------------------------------------------------------------------
// Color Space Conversion (RGB <-> HSL, normalized 0..1)
// ---------------------------------------------------------------------------

pub fn rgb_to_hsl(r: f64, g: f64, b: f64) -> [f64; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d.abs() < 1e-12 {
        return [0.0, 0.0, l];
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let mut h = if (max - r).abs() < 1e-12 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-12 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    [h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0)]
}

pub fn hsl_to_rgb(h: f64, s: f64, l: f64) -> [f64; 3] {
    if s.abs() < 1e-12 {
        return [l, l, l];
    }
    let hue = h.rem_euclid(1.0);
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue2rgb = |mut t: f64| -> f64 {
        t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [hue2rgb(hue + 1.0 / 3.0), hue2rgb(hue), hue2rgb(hue - 1.0 / 3.0)]
}

// ---------------------------------------------------------------------------
// Deterministic 1D / 2D / 3D Ken Perlin Improved Gradient Noise in [-1, 1]
// ---------------------------------------------------------------------------

const PERLIN_PERM: [u8; 256] = [
    151, 160, 137, 91, 90, 15, 131, 13, 201, 95, 96, 53, 194, 233, 7, 225, 140, 36, 103, 30, 69, 142, 8, 99, 37, 240, 21, 10, 23, 190, 6, 148,
    247, 120, 234, 75, 0, 26, 197, 62, 94, 252, 219, 203, 117, 35, 11, 32, 57, 177, 33, 88, 237, 149, 56, 87, 174, 20, 125, 136, 171, 168, 68, 175,
    74, 165, 71, 134, 139, 48, 27, 166, 77, 146, 158, 231, 83, 111, 229, 122, 60, 211, 133, 230, 220, 105, 92, 41, 55, 46, 245, 40, 244, 102, 143,
    54, 65, 25, 63, 161, 1, 216, 80, 73, 209, 76, 132, 187, 208, 89, 18, 169, 200, 196, 135, 130, 116, 188, 159, 86, 164, 100, 109, 198, 173, 186,
    3, 64, 52, 217, 226, 250, 124, 123, 5, 202, 38, 147, 118, 126, 255, 82, 85, 212, 207, 206, 59, 227, 47, 16, 58, 17, 182, 189, 28, 42, 223, 183,
    170, 213, 119, 248, 152, 2, 44, 154, 163, 70, 221, 153, 101, 155, 167, 43, 172, 9, 129, 22, 39, 253, 19, 98, 108, 110, 79, 113, 224, 232, 178,
    185, 112, 104, 218, 246, 97, 228, 251, 34, 242, 193, 238, 210, 144, 12, 191, 179, 162, 241, 81, 51, 145, 235, 249, 14, 239, 107, 49, 192, 214,
    31, 181, 199, 106, 157, 184, 84, 204, 176, 115, 121, 50, 45, 127, 4, 150, 254, 138, 236, 205, 93, 222, 114, 67, 29, 24, 72, 243, 141, 128, 195,
    78, 66, 215, 61, 156, 180,
];

#[inline]
fn perm(i: i32) -> usize {
    PERLIN_PERM[(i & 255) as usize] as usize
}

#[inline]
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + t * (b - a)
}

#[inline]
fn grad1(hash: usize, x: f64) -> f64 {
    let g = ((hash & 15) as f64 / 7.5) - 1.0;
    g * x
}

#[inline]
fn grad3(hash: usize, x: f64, y: f64, z: f64) -> f64 {
    let h = hash & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 { y } else if h == 12 || h == 14 { x } else { z };
    (if (h & 1) == 0 { u } else { -u }) + (if (h & 2) == 0 { v } else { -v })
}

pub fn perlin_noise_1d(x: f64) -> f64 {
    let xi = x.floor() as i32;
    let xf = x - x.floor();
    let u = fade(xf);
    let a = perm(xi);
    let b = perm(xi + 1);
    (lerp(grad1(a, xf), grad1(b, xf - 1.0), u) * 2.0).clamp(-1.0, 1.0)
}

pub fn perlin_noise_2d(x: f64, y: f64) -> f64 {
    perlin_noise_3d(x, y, 0.0)
}

pub fn perlin_noise_3d(x: f64, y: f64, z: f64) -> f64 {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let zi = z.floor() as i32;
    let xf = x - x.floor();
    let yf = y - y.floor();
    let zf = z - z.floor();
    let u = fade(xf);
    let v = fade(yf);
    let w = fade(zf);

    let aaa = perm(perm(perm(xi) as i32 + yi) as i32 + zi);
    let aba = perm(perm(perm(xi) as i32 + yi + 1) as i32 + zi);
    let aab = perm(perm(perm(xi) as i32 + yi) as i32 + zi + 1);
    let abb = perm(perm(perm(xi) as i32 + yi + 1) as i32 + zi + 1);
    let baa = perm(perm(perm(xi + 1) as i32 + yi) as i32 + zi);
    let bba = perm(perm(perm(xi + 1) as i32 + yi + 1) as i32 + zi);
    let bab = perm(perm(perm(xi + 1) as i32 + yi) as i32 + zi + 1);
    let bbb = perm(perm(perm(xi + 1) as i32 + yi + 1) as i32 + zi + 1);

    let x1 = lerp(grad3(aaa, xf, yf, zf), grad3(baa, xf - 1.0, yf, zf), u);
    let x2 = lerp(grad3(aba, xf, yf - 1.0, zf), grad3(bba, xf - 1.0, yf - 1.0, zf), u);
    let y1 = lerp(x1, x2, v);

    let x3 = lerp(grad3(aab, xf, yf, zf - 1.0), grad3(bab, xf - 1.0, yf, zf - 1.0), u);
    let x4 = lerp(grad3(abb, xf, yf - 1.0, zf - 1.0), grad3(bbb, xf - 1.0, yf - 1.0, zf - 1.0), u);
    let y2 = lerp(x3, x4, v);

    lerp(y1, y2, w).clamp(-1.0, 1.0)
}
