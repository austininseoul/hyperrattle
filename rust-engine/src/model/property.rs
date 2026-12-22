//! Animatable properties, typed values, Bezier paths, keyframes, temporal/spatial Bezier
//! interpolation, AutoBezier/ContinuousBezier tangents, roving keyframes, and Graph Editor sampling.

use serde::{Deserialize, Serialize};

/// One vertex of a 2D cubic Bezier path with relative `in_tangent` and `out_tangent` handles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BezierVertex {
    pub pos: [f64; 2],
    pub in_tangent: [f64; 2],
    pub out_tangent: [f64; 2],
}

impl BezierVertex {
    /// Creates a corner vertex with zero-length handles.
    pub const fn corner(x: f64, y: f64) -> Self {
        Self { pos: [x, y], in_tangent: [0.0, 0.0], out_tangent: [0.0, 0.0] }
    }

    /// Creates a smooth vertex with explicit relative tangent offsets.
    pub const fn new(pos: [f64; 2], in_tangent: [f64; 2], out_tangent: [f64; 2]) -> Self {
        Self { pos, in_tangent, out_tangent }
    }
}

/// 2D cubic Bezier contour used for masks and shape paths.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BezierPath {
    pub vertices: Vec<BezierVertex>,
    pub closed: bool,
}

impl BezierPath {
    /// Creates a closed rectangular Bezier path.
    pub fn rect(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            vertices: vec![
                BezierVertex::corner(x, y),
                BezierVertex::corner(x + width, y),
                BezierVertex::corner(x + width, y + height),
                BezierVertex::corner(x, y + height),
            ],
            closed: true,
        }
    }

    /// Creates a closed 4-vertex cubic Bezier approximation of an ellipse.
    pub fn ellipse(cx: f64, cy: f64, rx: f64, ry: f64) -> Self {
        const KAPPA: f64 = 0.552_284_749_830_793_6;
        let kx = rx * KAPPA;
        let ky = ry * KAPPA;
        Self {
            vertices: vec![
                BezierVertex::new([cx, cy - ry], [-kx, 0.0], [kx, 0.0]),
                BezierVertex::new([cx + rx, cy], [0.0, -ky], [0.0, ky]),
                BezierVertex::new([cx, cy + ry], [kx, 0.0], [-kx, 0.0]),
                BezierVertex::new([cx - rx, cy], [0.0, ky], [0.0, -ky]),
            ],
            closed: true,
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    /// Computes `[min_x, min_y, max_x, max_y]` bounding box of vertices and control points.
    pub fn bounds(&self) -> Option<[f64; 4]> {
        let first = self.vertices.first()?;
        let mut min_x = first.pos[0];
        let mut min_y = first.pos[1];
        let mut max_x = first.pos[0];
        let mut max_y = first.pos[1];
        for v in &self.vertices {
            for pt in [v.pos, [v.pos[0] + v.in_tangent[0], v.pos[1] + v.in_tangent[1]], [v.pos[0] + v.out_tangent[0], v.pos[1] + v.out_tangent[1]]] {
                min_x = min_x.min(pt[0]);
                min_y = min_y.min(pt[1]);
                max_x = max_x.max(pt[0]);
                max_y = max_y.max(pt[1]);
            }
        }
        Some([min_x, min_y, max_x, max_y])
    }

    /// Interpolates vertex positions and tangents between two paths.
    pub fn lerp(&self, other: &Self, t: f64) -> Self {
        if self.vertices.is_empty() || other.vertices.is_empty() {
            return if t < 0.5 { self.clone() } else { other.clone() };
        }
        let n = self.vertices.len().max(other.vertices.len());
        let mut vertices = Vec::with_capacity(n);
        for i in 0..n {
            let a = self.vertices[i.min(self.vertices.len() - 1)];
            let b = other.vertices[i.min(other.vertices.len() - 1)];
            vertices.push(BezierVertex {
                pos: [lerp_f64(a.pos[0], b.pos[0], t), lerp_f64(a.pos[1], b.pos[1], t)],
                in_tangent: [lerp_f64(a.in_tangent[0], b.in_tangent[0], t), lerp_f64(a.in_tangent[1], b.in_tangent[1], t)],
                out_tangent: [lerp_f64(a.out_tangent[0], b.out_tangent[0], t), lerp_f64(a.out_tangent[1], b.out_tangent[1], t)],
            });
        }
        Self { vertices, closed: if t < 0.5 { self.closed } else { other.closed } }
    }
}

/// Typed property value supporting scalar, vector, HDR RGBA color, path, enum, layer ref, and JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PropValue {
    Scalar(f64),
    Vec2([f64; 2]),
    Vec3([f64; 3]),
    /// RGBA in `0..1` nominal range (HDR values `< 0.0` or `> 1.0` preserved without clamping).
    Color([f64; 4]),
    Bool(bool),
    Enum(i32),
    Text(String),
    Path(BezierPath),
    LayerRef(Option<u64>),
    Custom(serde_json::Value),
}

impl Default for PropValue {
    fn default() -> Self {
        Self::Scalar(0.0)
    }
}

impl PropValue {
    /// Extracts a scalar `f64` (promotes `Enum` and `Bool` cleanly).
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Scalar(v) => Some(*v),
            Self::Enum(i) => Some(*i as f64),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    /// Extracts a 2D vector (projects `Vec3` to `[x, y]`).
    pub fn as_vec2(&self) -> Option<[f64; 2]> {
        match self {
            Self::Vec2(v) => Some(*v),
            Self::Vec3(v) => Some([v[0], v[1]]),
            _ => None,
        }
    }

    /// Extracts a 3D vector (lifts `Vec2` to `[x, y, 0.0]`).
    pub fn as_vec3(&self) -> Option<[f64; 3]> {
        match self {
            Self::Vec3(v) => Some(*v),
            Self::Vec2(v) => Some([v[0], v[1], 0.0]),
            _ => None,
        }
    }

    /// Extracts an RGBA color `[r, g, b, a]`.
    pub fn as_color(&self) -> Option<[f64; 4]> {
        match self {
            Self::Color(c) => Some(*c),
            _ => None,
        }
    }

    /// Extracts a boolean (`Scalar` / `Enum` treat non-zero as true).
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Scalar(v) => Some(*v != 0.0),
            Self::Enum(i) => Some(*i != 0),
            _ => None,
        }
    }

    /// Extracts an integer enum/index (`Scalar` rounds to nearest `i32`).
    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Self::Enum(i) => Some(*i),
            Self::Scalar(v) => Some(v.round() as i32),
            Self::Bool(b) => Some(i32::from(*b)),
            _ => None,
        }
    }

    /// Extracts text string slice.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Extracts a `BezierPath` reference.
    pub fn as_path(&self) -> Option<&BezierPath> {
        match self {
            Self::Path(p) => Some(p),
            _ => None,
        }
    }

    /// Extracts a referenced layer UID if this is a `LayerRef`.
    pub fn as_layer_ref(&self) -> Option<u64> {
        match self {
            Self::LayerRef(id) => *id,
            _ => None,
        }
    }

    /// Number of continuous numeric dimensions (0 for discrete types).
    pub fn dimension_count(&self) -> usize {
        match self {
            Self::Scalar(_) => 1,
            Self::Vec2(_) => 2,
            Self::Vec3(_) => 3,
            Self::Color(_) => 4,
            _ => 0,
        }
    }

    /// Converts continuous numeric values to a component vector.
    pub fn to_components(&self) -> Vec<f64> {
        match self {
            Self::Scalar(v) => vec![*v],
            Self::Vec2(v) => v.to_vec(),
            Self::Vec3(v) => v.to_vec(),
            Self::Color(v) => v.to_vec(),
            _ => Vec::new(),
        }
    }

    /// Reconstructs a `PropValue` matching `self`'s variant from numeric components.
    pub fn from_components_like(&self, comps: &[f64]) -> Self {
        match self {
            Self::Scalar(_) => Self::Scalar(comps.first().copied().unwrap_or(0.0)),
            Self::Vec2(_) => Self::Vec2([comps.first().copied().unwrap_or(0.0), comps.get(1).copied().unwrap_or(0.0)]),
            Self::Vec3(_) => {
                Self::Vec3([comps.first().copied().unwrap_or(0.0), comps.get(1).copied().unwrap_or(0.0), comps.get(2).copied().unwrap_or(0.0)])
            }
            Self::Color(_) => Self::Color([
                comps.first().copied().unwrap_or(0.0),
                comps.get(1).copied().unwrap_or(0.0),
                comps.get(2).copied().unwrap_or(0.0),
                comps.get(3).copied().unwrap_or(1.0),
            ]),
            _ => self.clone(),
        }
    }

    /// Returns a zero-valued `PropValue` of the same variant (useful for velocity/deltas).
    pub fn zero_like(&self) -> Self {
        match self {
            Self::Scalar(_) => Self::Scalar(0.0),
            Self::Vec2(_) => Self::Vec2([0.0; 2]),
            Self::Vec3(_) => Self::Vec3([0.0; 3]),
            Self::Color(_) => Self::Color([0.0; 4]),
            _ => self.clone(),
        }
    }

    /// Linearly interpolates between `self` and `other` at parameter `t`.
    pub fn lerp(&self, other: &Self, t: f64) -> Self {
        match (self, other) {
            (Self::Scalar(a), Self::Scalar(b)) => Self::Scalar(lerp_f64(*a, *b, t)),
            (Self::Vec2(a), Self::Vec2(b)) => Self::Vec2([lerp_f64(a[0], b[0], t), lerp_f64(a[1], b[1], t)]),
            (Self::Vec3(a), Self::Vec3(b)) => Self::Vec3([lerp_f64(a[0], b[0], t), lerp_f64(a[1], b[1], t), lerp_f64(a[2], b[2], t)]),
            (Self::Vec2(a), Self::Vec3(b)) => Self::Vec3([lerp_f64(a[0], b[0], t), lerp_f64(a[1], b[1], t), lerp_f64(0.0, b[2], t)]),
            (Self::Vec3(a), Self::Vec2(b)) => Self::Vec3([lerp_f64(a[0], b[0], t), lerp_f64(a[1], b[1], t), lerp_f64(a[2], 0.0, t)]),
            (Self::Color(a), Self::Color(b)) => {
                Self::Color([lerp_f64(a[0], b[0], t), lerp_f64(a[1], b[1], t), lerp_f64(a[2], b[2], t), lerp_f64(a[3], b[3], t)])
            }
            (Self::Path(a), Self::Path(b)) => Self::Path(a.lerp(b, t)),
            _ => {
                if t < 0.5 {
                    self.clone()
                } else {
                    other.clone()
                }
            }
        }
    }

    /// Euclidean distance between two numeric values (0.0 for discrete/mismatched types).
    fn distance(&self, other: &Self) -> f64 {
        let a = self.to_components();
        let b = other.to_components();
        if a.is_empty() || a.len() != b.len() {
            return 0.0;
        }
        a.iter().zip(b.iter()).map(|(x, y)| (x - y) * (x - y)).sum::<f64>().sqrt()
    }
}

/// Keyframe temporal interpolation mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyInterp {
    #[default]
    Linear,
    Bezier,
    Hold,
    AutoBezier,
    ContinuousBezier,
}

/// Temporal ease handle specifying velocity (`speed` in units/sec) and `influence` (`0.1..=100.0` percent).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyframeEase {
    pub speed: f64,
    pub influence: f64,
}

impl KeyframeEase {
    /// Standard F9 Easy Ease handle (`speed = 0.0`, `influence = 33.333333...%`).
    pub const EASY_EASE_INFLUENCE: f64 = 100.0 / 3.0;

    pub const fn new(speed: f64, influence: f64) -> Self {
        Self { speed, influence }
    }

    /// F9 Easy Ease preset: zero velocity, 33.33% influence.
    pub const fn easy_ease() -> Self {
        Self { speed: 0.0, influence: Self::EASY_EASE_INFLUENCE }
    }

    /// Default linear ease handle.
    pub const fn linear() -> Self {
        Self { speed: 0.0, influence: 16.666_666_666_666_668 }
    }

    /// Returns influence normalized to `[0.001, 1.0]`.
    #[inline]
    pub fn influence_fraction(&self) -> f64 {
        (self.influence / 100.0).clamp(0.001, 1.0)
    }
}

impl Default for KeyframeEase {
    fn default() -> Self {
        Self::easy_ease()
    }
}

/// A single keyframe on an animatable [`Property`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    pub id: u64,
    /// Time in composition seconds.
    pub time: f64,
    pub value: PropValue,
    pub in_interp: KeyInterp,
    pub out_interp: KeyInterp,
    /// Per-dimension incoming speed & influence (`0.1..=100.0`).
    pub in_ease: Vec<KeyframeEase>,
    /// Per-dimension outgoing speed & influence (`0.1..=100.0`).
    pub out_ease: Vec<KeyframeEase>,
    /// Spatial Bezier incoming tangent offset for `Vec2`/`Vec3` motion paths.
    pub spatial_in_tangent: [f64; 3],
    /// Spatial Bezier outgoing tangent offset for `Vec2`/`Vec3` motion paths.
    pub spatial_out_tangent: [f64; 3],
    /// When `true`, this interior keyframe roves in time to maintain uniform speed across its span.
    pub roving: bool,
    /// Timeline label color index (`0..=16`).
    pub label: u8,
}

impl Keyframe {
    /// Creates a linear keyframe with default ease handles matching `value`'s dimensionality.
    pub fn new(id: u64, time: f64, value: PropValue) -> Self {
        let dims = value.dimension_count().max(1);
        Self {
            id,
            time,
            value,
            in_interp: KeyInterp::Linear,
            out_interp: KeyInterp::Linear,
            in_ease: vec![KeyframeEase::linear(); dims],
            out_ease: vec![KeyframeEase::linear(); dims],
            spatial_in_tangent: [0.0; 3],
            spatial_out_tangent: [0.0; 3],
            roving: false,
            label: 0,
        }
    }

    fn ease_in_for(&self, dim: usize) -> KeyframeEase {
        self.in_ease.get(dim).or_else(|| self.in_ease.first()).copied().unwrap_or_else(KeyframeEase::easy_ease)
    }

    fn ease_out_for(&self, dim: usize) -> KeyframeEase {
        self.out_ease.get(dim).or_else(|| self.out_ease.first()).copied().unwrap_or_else(KeyframeEase::easy_ease)
    }
}

/// An animatable property with static value, sorted keyframes, optional expression, and dimension separation flag.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Property {
    pub uid: u64,
    pub name: String,
    pub match_name: String,
    pub value: PropValue,
    pub keyframes: Vec<Keyframe>,
    pub expression: Option<String>,
    pub expression_enabled: bool,
    pub dimensions_separated: bool,
}

impl Property {
    /// Creates a new static property with no keyframes or expression.
    pub fn new(uid: u64, name: impl Into<String>, match_name: impl Into<String>, value: PropValue) -> Self {
        Self {
            uid,
            name: name.into(),
            match_name: match_name.into(),
            value,
            keyframes: Vec::new(),
            expression: None,
            expression_enabled: false,
            dimensions_separated: false,
        }
    }

    /// True if this property has one or more keyframes.
    #[inline]
    pub fn is_animated(&self) -> bool {
        !self.keyframes.is_empty()
    }

    /// Adds or replaces a keyframe at `time`, keeping `keyframes` sorted by time. Returns its index.
    pub fn add_keyframe(&mut self, time: f64, value: PropValue) -> usize {
        let next_id = self.keyframes.iter().map(|k| k.id).max().unwrap_or(0) + 1;
        self.add_keyframe_with_id(next_id, time, value)
    }

    /// Adds or replaces a keyframe with an explicit `id`, keeping `keyframes` sorted by time.
    pub fn add_keyframe_with_id(&mut self, id: u64, time: f64, value: PropValue) -> usize {
        if let Some(idx) = self.keyframes.iter().position(|k| (k.time - time).abs() < 1e-6) {
            self.keyframes[idx].value = value;
            self.update_roving_times();
            return idx;
        }
        let kf = Keyframe::new(id, time, value);
        let pos = self.keyframes.partition_point(|k| k.time < time);
        self.keyframes.insert(pos, kf);
        self.update_roving_times();
        pos
    }

    /// Removes the keyframe at `index`, returning it if valid.
    pub fn remove_keyframe(&mut self, index: usize) -> Option<Keyframe> {
        if index >= self.keyframes.len() {
            return None;
        }
        let removed = self.keyframes.remove(index);
        if let Some(first) = self.keyframes.first_mut() {
            first.roving = false;
        }
        if let Some(last) = self.keyframes.last_mut() {
            last.roving = false;
        }
        self.update_roving_times();
        Some(removed)
    }

    /// Removes a keyframe within `eps` seconds of `time`, if present.
    pub fn remove_keyframe_at_time(&mut self, time: f64, eps: f64) -> Option<Keyframe> {
        let idx = self.keyframes.iter().position(|k| (k.time - time).abs() <= eps)?;
        self.remove_keyframe(idx)
    }

    /// Applies Easy Ease (or custom incoming/outgoing ease handles) to keyframe `idx`.
    ///
    /// Pass `None` for both `in_ease` and `out_ease` to apply standard F9 Easy Ease
    /// (33.33% influence, 0 speed on both sides).
    pub fn set_easy_ease(&mut self, idx: usize, in_ease: Option<KeyframeEase>, out_ease: Option<KeyframeEase>) -> bool {
        let Some(kf) = self.keyframes.get_mut(idx) else {
            return false;
        };
        let dims = kf.value.dimension_count().max(1);
        match (in_ease, out_ease) {
            (None, None) => {
                kf.in_interp = KeyInterp::Bezier;
                kf.out_interp = KeyInterp::Bezier;
                kf.in_ease = vec![KeyframeEase::easy_ease(); dims];
                kf.out_ease = vec![KeyframeEase::easy_ease(); dims];
            }
            (in_e, out_e) => {
                if let Some(e) = in_e {
                    kf.in_interp = KeyInterp::Bezier;
                    kf.in_ease = vec![KeyframeEase::new(e.speed, e.influence.clamp(0.1, 100.0)); dims];
                }
                if let Some(e) = out_e {
                    kf.out_interp = KeyInterp::Bezier;
                    kf.out_ease = vec![KeyframeEase::new(e.speed, e.influence.clamp(0.1, 100.0)); dims];
                }
            }
        }
        true
    }

    /// Applies standard F9 Easy Ease (33.33% influence, 0 speed) to keyframe `idx`.
    pub fn easy_ease(&mut self, idx: usize) -> bool {
        self.set_easy_ease(idx, None, None)
    }

    /// Toggles Hold interpolation on the outgoing side of keyframe `idx`.
    pub fn toggle_hold(&mut self, idx: usize) -> bool {
        let Some(kf) = self.keyframes.get_mut(idx) else {
            return false;
        };
        if kf.out_interp == KeyInterp::Hold {
            kf.out_interp = KeyInterp::Linear;
        } else {
            kf.out_interp = KeyInterp::Hold;
        }
        true
    }

    /// Enables or disables roving across time for keyframe `idx`.
    /// First and last keyframes are anchors and cannot rove.
    pub fn set_roving(&mut self, idx: usize, roving: bool) -> bool {
        if idx >= self.keyframes.len() {
            return false;
        }
        if roving && (idx == 0 || idx + 1 == self.keyframes.len()) {
            return false;
        }
        self.keyframes[idx].roving = roving;
        self.update_roving_times();
        true
    }

    /// Recomputes `time` for every interior roving keyframe span based on segment arc lengths
    /// so speed stays uniform across consecutive roving keyframes.
    pub fn update_roving_times(&mut self) {
        let times = compute_effective_times(&self.keyframes);
        for (kf, t) in self.keyframes.iter_mut().zip(times) {
            kf.time = t;
        }
    }

    /// Returns the index of the keyframe closest to `time`, or `None` if there are no keyframes.
    pub fn nearest_key_index(&self, time: f64) -> Option<usize> {
        self.keyframes.iter().enumerate().min_by(|(_, a), (_, b)| (a.time - time).abs().total_cmp(&(b.time - time).abs())).map(|(i, _)| i)
    }

    /// Evaluates the property value at `time` (composition seconds), handling Linear, Hold,
    /// Cubic Bezier (with speed/influence), AutoBezier (Catmull-Rom), ContinuousBezier,
    /// spatial Bezier motion paths (`Vec2`/`Vec3`), and roving keyframes.
    pub fn eval_at(&self, time: f64) -> PropValue {
        if self.keyframes.is_empty() {
            return self.value.clone();
        }
        let times = compute_effective_times(&self.keyframes);
        let n = self.keyframes.len();
        if n == 1 || time <= times[0] {
            return self.keyframes[0].value.clone();
        }
        if time >= times[n - 1] {
            return self.keyframes[n - 1].value.clone();
        }

        // Find segment i where times[i] <= time < times[i + 1].
        let seg = times.partition_point(|&t| t <= time).saturating_sub(1).min(n - 2);
        let k0 = &self.keyframes[seg];
        let k1 = &self.keyframes[seg + 1];
        let t0 = times[seg];
        let t1 = times[seg + 1];
        let dt = t1 - t0;
        if dt <= 1e-12 {
            return k1.value.clone();
        }
        if k0.out_interp == KeyInterp::Hold {
            return k0.value.clone();
        }

        let u = ((time - t0) / dt).clamp(0.0, 1.0);

        // Discrete or non-numeric types (Bool, Enum, Text, LayerRef, Custom, Path).
        let dims = k0.value.dimension_count();
        if dims == 0 || k1.value.dimension_count() != dims {
            if matches!(k0.value, PropValue::Path(_)) && matches!(k1.value, PropValue::Path(_)) {
                let s = self.eval_scalar_progress(seg, &times, u, dt);
                return k0.value.lerp(&k1.value, s);
            }
            return k0.value.lerp(&k1.value, u);
        }

        // Spatial Bezier motion path for Vec2 / Vec3 when either spatial tangent is non-zero.
        if (dims == 2 || dims == 3) && has_spatial_tangents(k0, k1) {
            let p0 = k0.value.as_vec3().unwrap_or([0.0; 3]);
            let p1 = k1.value.as_vec3().unwrap_or([0.0; 3]);
            let arc_len = spatial_cubic_arc_length(p0, k0.spatial_out_tangent, k1.spatial_in_tangent, p1);
            let frac = self.eval_spatial_progress(seg, &times, u, dt, arc_len);
            let pos = eval_spatial_cubic_by_arc_fraction(p0, k0.spatial_out_tangent, k1.spatial_in_tangent, p1, frac);
            return match k0.value {
                PropValue::Vec2(_) => PropValue::Vec2([pos[0], pos[1]]),
                PropValue::Vec3(_) => PropValue::Vec3(pos),
                _ => k0.value.clone(),
            };
        }

        // Pure linear fast path.
        if k0.out_interp == KeyInterp::Linear && k1.in_interp == KeyInterp::Linear {
            return k0.value.lerp(&k1.value, u);
        }

        // Per-dimension temporal cubic Bezier / AutoBezier / ContinuousBezier evaluation.
        let c0 = k0.value.to_components();
        let c1 = k1.value.to_components();
        let mut out = Vec::with_capacity(dims);
        for d in 0..dims {
            let v0 = c0[d];
            let v1 = c1[d];
            let (x1, s0) = self.outgoing_tangent_1d(seg, d, &times);
            let (x2_infl, s1) = self.incoming_tangent_1d(seg + 1, d, &times);
            let x2 = 1.0 - x2_infl;
            let y1 = v0 + s0 * dt * x1;
            let y2 = v1 - s1 * dt * x2_infl;
            let tau = solve_cubic_bezier_x(u, x1, x2);
            let val = eval_cubic_1d(tau, v0, y1, y2, v1);
            out.push(val);
        }
        k0.value.from_components_like(&out)
    }

    /// Evaluates the instantaneous velocity (first derivative with respect to time) at `time`.
    pub fn velocity_at(&self, time: f64) -> PropValue {
        if self.keyframes.len() < 2 {
            return self.value.zero_like();
        }
        let dims = self.keyframes[0].value.dimension_count();
        if dims == 0 {
            return self.value.zero_like();
        }
        let times = compute_effective_times(&self.keyframes);
        let t_first = times[0];
        let t_last = times[times.len() - 1];
        if time < t_first || time > t_last {
            return self.keyframes[0].value.zero_like();
        }

        let eps = 1e-4_f64;
        // Keep finite differences inside the current segment so Hold/discontinuities don't spike.
        let seg = times.partition_point(|&t| t <= time).saturating_sub(1).min(times.len() - 2);
        if self.keyframes[seg].out_interp == KeyInterp::Hold {
            return self.keyframes[seg].value.zero_like();
        }
        let seg_start = times[seg];
        let seg_end = times[seg + 1];
        let h = eps.min((seg_end - seg_start) * 0.25);
        if h <= 1e-12 {
            return self.keyframes[seg].value.zero_like();
        }

        let (ta, tb) = if time - h < seg_start {
            (seg_start, (seg_start + h).min(seg_end))
        } else if time + h > seg_end {
            ((seg_end - h).max(seg_start), seg_end)
        } else {
            (time - h, time + h)
        };
        let dt = tb - ta;
        if dt <= 1e-12 {
            return self.keyframes[seg].value.zero_like();
        }

        let va = self.eval_at(ta).to_components();
        let vb = self.eval_at(tb).to_components();
        if va.len() != dims || vb.len() != dims {
            return self.keyframes[seg].value.zero_like();
        }
        let vel: Vec<f64> = va.iter().zip(vb.iter()).map(|(a, b)| (b - a) / dt).collect();
        self.keyframes[seg].value.from_components_like(&vel)
    }

    /// Evaluates the instantaneous scalar speed (`||velocity_at(time)||_2`) in units/second.
    pub fn speed_at(&self, time: f64) -> f64 {
        let vel = self.velocity_at(time).to_components();
        if vel.is_empty() {
            return 0.0;
        }
        vel.iter().map(|v| v * v).sum::<f64>().sqrt()
    }

    /// Samples `(time, value)` pairs across `[t0, t1]` for the Graph Editor Value Graph.
    pub fn sample_value_curve(&self, t0: f64, t1: f64, steps: usize) -> Vec<(f64, PropValue)> {
        let count = steps.max(2);
        let mut out = Vec::with_capacity(count);
        let span = t1 - t0;
        for i in 0..count {
            let frac = i as f64 / (count - 1) as f64;
            let t = t0 + span * frac;
            out.push((t, self.eval_at(t)));
        }
        out
    }

    /// Samples `(time, speed)` pairs across `[t0, t1]` for the Graph Editor Speed Graph.
    pub fn sample_speed_curve(&self, t0: f64, t1: f64, steps: usize) -> Vec<(f64, f64)> {
        let count = steps.max(2);
        let mut out = Vec::with_capacity(count);
        let span = t1 - t0;
        for i in 0..count {
            let frac = i as f64 / (count - 1) as f64;
            let t = t0 + span * frac;
            out.push((t, self.speed_at(t)));
        }
        out
    }

    /// Computes `(x1_fraction, outgoing_slope)` at keyframe `idx` for dimension `dim`.
    fn outgoing_tangent_1d(&self, idx: usize, dim: usize, times: &[f64]) -> (f64, f64) {
        let k0 = &self.keyframes[idx];
        let k1 = &self.keyframes[idx + 1];
        let dt = (times[idx + 1] - times[idx]).max(1e-12);
        let v0 = k0.value.to_components()[dim];
        let v1 = k1.value.to_components()[dim];
        let linear_slope = (v1 - v0) / dt;

        match k0.out_interp {
            KeyInterp::Linear => (1.0 / 3.0, linear_slope),
            KeyInterp::Hold => (0.001, 0.0),
            KeyInterp::Bezier => {
                let ease = k0.ease_out_for(dim);
                (ease.influence_fraction(), ease.speed)
            }
            KeyInterp::AutoBezier => {
                let slope = auto_bezier_slope_1d(&self.keyframes, times, idx, dim);
                (KeyframeEase::EASY_EASE_INFLUENCE / 100.0, slope)
            }
            KeyInterp::ContinuousBezier => {
                let ease = k0.ease_out_for(dim);
                let speed = if ease.speed.abs() > 1e-12 { ease.speed } else { auto_bezier_slope_1d(&self.keyframes, times, idx, dim) };
                (ease.influence_fraction(), speed)
            }
        }
    }

    /// Computes `(in_influence_fraction, incoming_slope)` at keyframe `idx` for dimension `dim`.
    fn incoming_tangent_1d(&self, idx: usize, dim: usize, times: &[f64]) -> (f64, f64) {
        let k0 = &self.keyframes[idx - 1];
        let k1 = &self.keyframes[idx];
        let dt = (times[idx] - times[idx - 1]).max(1e-12);
        let v0 = k0.value.to_components()[dim];
        let v1 = k1.value.to_components()[dim];
        let linear_slope = (v1 - v0) / dt;

        match k1.in_interp {
            KeyInterp::Linear => (1.0 / 3.0, linear_slope),
            KeyInterp::Hold => (0.001, 0.0),
            KeyInterp::Bezier => {
                let ease = k1.ease_in_for(dim);
                (ease.influence_fraction(), ease.speed)
            }
            KeyInterp::AutoBezier => {
                let slope = auto_bezier_slope_1d(&self.keyframes, times, idx, dim);
                (KeyframeEase::EASY_EASE_INFLUENCE / 100.0, slope)
            }
            KeyInterp::ContinuousBezier => {
                let ease = k1.ease_in_for(dim);
                let speed = if ease.speed.abs() > 1e-12 { ease.speed } else { auto_bezier_slope_1d(&self.keyframes, times, idx, dim) };
                (ease.influence_fraction(), speed)
            }
        }
    }

    /// Scalar normalized progress in `[0, 1]` for non-numeric morphs (like `BezierPath`).
    fn eval_scalar_progress(&self, seg: usize, _times: &[f64], u: f64, dt: f64) -> f64 {
        let k0 = &self.keyframes[seg];
        let k1 = &self.keyframes[seg + 1];
        if k0.out_interp == KeyInterp::Linear && k1.in_interp == KeyInterp::Linear {
            return u;
        }
        let x1 = match k0.out_interp {
            KeyInterp::Linear => 1.0 / 3.0,
            _ => k0.ease_out_for(0).influence_fraction(),
        };
        let x2_infl = match k1.in_interp {
            KeyInterp::Linear => 1.0 / 3.0,
            _ => k1.ease_in_for(0).influence_fraction(),
        };
        let s0 = match k0.out_interp {
            KeyInterp::Linear => 1.0 / dt,
            _ => k0.ease_out_for(0).speed,
        };
        let s1 = match k1.in_interp {
            KeyInterp::Linear => 1.0 / dt,
            _ => k1.ease_in_for(0).speed,
        };
        let y1 = (s0 * dt * x1).clamp(0.0, 1.0);
        let y2 = (1.0 - s1 * dt * x2_infl).clamp(0.0, 1.0);
        let tau = solve_cubic_bezier_x(u, x1, 1.0 - x2_infl);
        eval_cubic_1d(tau, 0.0, y1, y2, 1.0)
    }

    /// Normalized arc-length progress `[0, 1]` along a curved spatial motion path.
    fn eval_spatial_progress(&self, seg: usize, _times: &[f64], u: f64, dt: f64, arc_len: f64) -> f64 {
        let k0 = &self.keyframes[seg];
        let k1 = &self.keyframes[seg + 1];
        if arc_len <= 1e-9 || (k0.out_interp == KeyInterp::Linear && k1.in_interp == KeyInterp::Linear) {
            return u;
        }
        let avg_speed = arc_len / dt;
        let (x1, s0) = match k0.out_interp {
            KeyInterp::Linear => (1.0 / 3.0, avg_speed),
            KeyInterp::Bezier | KeyInterp::ContinuousBezier => {
                let e = k0.ease_out_for(0);
                (e.influence_fraction(), e.speed)
            }
            KeyInterp::AutoBezier => (KeyframeEase::EASY_EASE_INFLUENCE / 100.0, avg_speed),
            KeyInterp::Hold => return 0.0,
        };
        let (x2_infl, s1) = match k1.in_interp {
            KeyInterp::Linear => (1.0 / 3.0, avg_speed),
            KeyInterp::Bezier | KeyInterp::ContinuousBezier => {
                let e = k1.ease_in_for(0);
                (e.influence_fraction(), e.speed)
            }
            KeyInterp::AutoBezier => (KeyframeEase::EASY_EASE_INFLUENCE / 100.0, avg_speed),
            KeyInterp::Hold => (1.0 / 3.0, avg_speed),
        };
        let y1 = (s0 * dt * x1) / arc_len;
        let y2 = 1.0 - (s1 * dt * x2_infl) / arc_len;
        let tau = solve_cubic_bezier_x(u, x1, 1.0 - x2_infl);
        eval_cubic_1d(tau, 0.0, y1, y2, 1.0).clamp(0.0, 1.0)
    }
}

/// Computes Catmull-Rom / monotone-clamped AutoBezier slope at keyframe `idx` for dimension `dim`.
fn auto_bezier_slope_1d(keys: &[Keyframe], times: &[f64], idx: usize, dim: usize) -> f64 {
    let n = keys.len();
    if n < 2 {
        return 0.0;
    }
    if idx == 0 {
        let dt = (times[1] - times[0]).max(1e-12);
        return (keys[1].value.to_components()[dim] - keys[0].value.to_components()[dim]) / dt;
    }
    if idx + 1 >= n {
        let dt = (times[n - 1] - times[n - 2]).max(1e-12);
        return (keys[n - 1].value.to_components()[dim] - keys[n - 2].value.to_components()[dim]) / dt;
    }
    let v_prev = keys[idx - 1].value.to_components()[dim];
    let v_curr = keys[idx].value.to_components()[dim];
    let v_next = keys[idx + 1].value.to_components()[dim];
    let s_prev = (v_curr - v_prev) / (times[idx] - times[idx - 1]).max(1e-12);
    let s_next = (v_next - v_curr) / (times[idx + 1] - times[idx]).max(1e-12);

    // Clamp to zero at local extrema (prevents overshoot, matching AE Auto Bezier).
    if s_prev * s_next <= 0.0 {
        return 0.0;
    }
    // Time-weighted Catmull-Rom tangent.
    let span = (times[idx + 1] - times[idx - 1]).max(1e-12);
    (v_next - v_prev) / span
}

/// Computes effective keyframe times, redistributing interior `roving == true` spans by arc length.
fn compute_effective_times(keys: &[Keyframe]) -> Vec<f64> {
    let n = keys.len();
    let mut times: Vec<f64> = keys.iter().map(|k| k.time).collect();
    if n < 3 {
        return times;
    }
    let mut i = 1;
    while i < n - 1 {
        if !keys[i].roving {
            i += 1;
            continue;
        }
        let anchor_start = i - 1;
        let mut anchor_end = i + 1;
        while anchor_end < n - 1 && keys[anchor_end].roving {
            anchor_end += 1;
        }
        let t_start = times[anchor_start];
        let t_end = times[anchor_end];
        let mut cum_dist = vec![0.0_f64; anchor_end - anchor_start + 1];
        for k in anchor_start..anchor_end {
            let d = segment_distance(&keys[k], &keys[k + 1]);
            cum_dist[k - anchor_start + 1] = cum_dist[k - anchor_start] + d;
        }
        let total = *cum_dist.last().unwrap_or(&0.0);
        let span_count = (anchor_end - anchor_start) as f64;
        for j in (anchor_start + 1)..anchor_end {
            let frac = if total > 1e-9 { cum_dist[j - anchor_start] / total } else { (j - anchor_start) as f64 / span_count };
            times[j] = t_start + (t_end - t_start) * frac;
        }
        i = anchor_end + 1;
    }
    times
}

fn segment_distance(k0: &Keyframe, k1: &Keyframe) -> f64 {
    let dims = k0.value.dimension_count();
    if (dims == 2 || dims == 3) && has_spatial_tangents(k0, k1) {
        let p0 = k0.value.as_vec3().unwrap_or([0.0; 3]);
        let p1 = k1.value.as_vec3().unwrap_or([0.0; 3]);
        spatial_cubic_arc_length(p0, k0.spatial_out_tangent, k1.spatial_in_tangent, p1)
    } else {
        k0.value.distance(&k1.value)
    }
}

#[inline]
fn has_spatial_tangents(k0: &Keyframe, k1: &Keyframe) -> bool {
    let t0 = k0.spatial_out_tangent;
    let t1 = k1.spatial_in_tangent;
    (t0[0] * t0[0] + t0[1] * t0[1] + t0[2] * t0[2]) > 1e-12 || (t1[0] * t1[0] + t1[1] * t1[1] + t1[2] * t1[2]) > 1e-12
}

#[inline]
fn lerp_f64(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Evaluates 1D cubic Bezier `B(tau)` for control points `(p0, p1, p2, p3)`.
#[inline]
pub fn eval_cubic_1d(tau: f64, p0: f64, p1: f64, p2: f64, p3: f64) -> f64 {
    let u = 1.0 - tau;
    u * u * u * p0 + 3.0 * u * u * tau * p1 + 3.0 * u * tau * tau * p2 + tau * tau * tau * p3
}

/// Evaluates the derivative `dB/dtau` of a 1D cubic Bezier with endpoints `0` and `1`.
#[inline]
fn eval_cubic_x_deriv(tau: f64, x1: f64, x2: f64) -> f64 {
    let u = 1.0 - tau;
    3.0 * u * u * x1 + 6.0 * u * tau * (x2 - x1) + 3.0 * tau * tau * (1.0 - x2)
}

/// Solves `B_x(tau) = target_x` on `[0, 1]` for a normalized timing Bezier `(0, x1, x2, 1)`
/// using Newton-Raphson with bracketed bisection fallback.
pub fn solve_cubic_bezier_x(target_x: f64, x1: f64, x2: f64) -> f64 {
    let x = target_x.clamp(0.0, 1.0);
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let c1 = x1.clamp(0.0, 1.0);
    let c2 = x2.clamp(0.0, 1.0);

    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    let mut tau = x;

    for _ in 0..16 {
        let bx = eval_cubic_1d(tau, 0.0, c1, c2, 1.0);
        let err = bx - x;
        if err.abs() < 1e-12 {
            return tau;
        }
        if err < 0.0 {
            lo = tau;
        } else {
            hi = tau;
        }
        let deriv = eval_cubic_x_deriv(tau, c1, c2);
        if deriv.abs() > 1e-9 {
            let next = tau - err / deriv;
            if next > lo && next < hi {
                tau = next;
                continue;
            }
        }
        tau = 0.5 * (lo + hi);
    }
    tau
}

const SPATIAL_ARC_STEPS: usize = 64;

fn eval_spatial_cubic(p0: [f64; 3], out_t: [f64; 3], in_t: [f64; 3], p1: [f64; 3], s: f64) -> [f64; 3] {
    let c1 = [p0[0] + out_t[0], p0[1] + out_t[1], p0[2] + out_t[2]];
    let c2 = [p1[0] + in_t[0], p1[1] + in_t[1], p1[2] + in_t[2]];
    [eval_cubic_1d(s, p0[0], c1[0], c2[0], p1[0]), eval_cubic_1d(s, p0[1], c1[1], c2[1], p1[1]), eval_cubic_1d(s, p0[2], c1[2], c2[2], p1[2])]
}

fn spatial_cubic_arc_table(p0: [f64; 3], out_t: [f64; 3], in_t: [f64; 3], p1: [f64; 3]) -> [f64; SPATIAL_ARC_STEPS + 1] {
    let mut table = [0.0_f64; SPATIAL_ARC_STEPS + 1];
    let mut prev = p0;
    let mut acc = 0.0_f64;
    for i in 1..=SPATIAL_ARC_STEPS {
        let s = i as f64 / SPATIAL_ARC_STEPS as f64;
        let cur = eval_spatial_cubic(p0, out_t, in_t, p1, s);
        let dx = cur[0] - prev[0];
        let dy = cur[1] - prev[1];
        let dz = cur[2] - prev[2];
        acc += (dx * dx + dy * dy + dz * dz).sqrt();
        table[i] = acc;
        prev = cur;
    }
    table
}

fn spatial_cubic_arc_length(p0: [f64; 3], out_t: [f64; 3], in_t: [f64; 3], p1: [f64; 3]) -> f64 {
    spatial_cubic_arc_table(p0, out_t, in_t, p1)[SPATIAL_ARC_STEPS]
}

fn eval_spatial_cubic_by_arc_fraction(p0: [f64; 3], out_t: [f64; 3], in_t: [f64; 3], p1: [f64; 3], frac: f64) -> [f64; 3] {
    let f = frac.clamp(0.0, 1.0);
    let table = spatial_cubic_arc_table(p0, out_t, in_t, p1);
    let total = table[SPATIAL_ARC_STEPS];
    if total <= 1e-12 {
        return p0;
    }
    let target = f * total;
    let idx = table.partition_point(|&d| d < target);
    if idx == 0 {
        return p0;
    }
    if idx >= SPATIAL_ARC_STEPS {
        return p1;
    }
    let d0 = table[idx - 1];
    let d1 = table[idx];
    let local = if (d1 - d0) > 1e-12 { (target - d0) / (d1 - d0) } else { 0.0 };
    let s = ((idx - 1) as f64 + local) / SPATIAL_ARC_STEPS as f64;
    eval_spatial_cubic(p0, out_t, in_t, p1, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_hold_and_easy_ease_evaluation() {
        let mut prop = Property::new(1, "Opacity", "ADBE Opacity", PropValue::Scalar(100.0));
        prop.add_keyframe(0.0, PropValue::Scalar(0.0));
        prop.add_keyframe(2.0, PropValue::Scalar(100.0));
        assert!((prop.eval_at(1.0).as_f64().unwrap() - 50.0).abs() < 1e-9);
        assert!((prop.speed_at(1.0) - 50.0).abs() < 1e-4);

        // Easy Ease (F9): symmetric S-curve, midpoint is 50, endpoints have ~0 velocity, peak speed > 50 at t=1.
        prop.easy_ease(0);
        prop.easy_ease(1);
        assert!((prop.eval_at(1.0).as_f64().unwrap() - 50.0).abs() < 1e-6);
        assert!(prop.speed_at(0.001) < 2.0);
        assert!(prop.speed_at(1.0) > 65.0);

        // Hold keyframe keeps value constant until next keyframe.
        prop.toggle_hold(0);
        assert_eq!(prop.eval_at(1.5).as_f64().unwrap(), 0.0);
        assert_eq!(prop.eval_at(2.0).as_f64().unwrap(), 100.0);
    }

    #[test]
    fn spatial_bezier_and_roving_keyframes() {
        let mut pos = Property::new(2, "Position", "ADBE Position", PropValue::Vec2([0.0, 0.0]));
        pos.add_keyframe(0.0, PropValue::Vec2([0.0, 0.0]));
        pos.add_keyframe(1.0, PropValue::Vec2([100.0, 0.0]));
        pos.keyframes[0].spatial_out_tangent = [0.0, 100.0, 0.0];
        pos.keyframes[1].spatial_in_tangent = [0.0, 100.0, 0.0];
        let mid = pos.eval_at(0.5).as_vec2().unwrap();
        assert!((mid[0] - 50.0).abs() < 1e-2);
        assert!(mid[1] > 70.0, "spatial curve should arch upward, got {mid:?}");

        // Roving keyframe between 0s (x=0) and 4s (x=400): waypoint at x=100 should rove to t=1.0s.
        let mut rove = Property::new(3, "Position", "ADBE Position", PropValue::Vec2([0.0, 0.0]));
        rove.add_keyframe(0.0, PropValue::Vec2([0.0, 0.0]));
        rove.add_keyframe(3.0, PropValue::Vec2([100.0, 0.0]));
        rove.add_keyframe(4.0, PropValue::Vec2([400.0, 0.0]));
        assert!(rove.set_roving(1, true));
        assert!((rove.keyframes[1].time - 1.0).abs() < 1e-6);
        assert!((rove.eval_at(2.0).as_vec2().unwrap()[0] - 200.0).abs() < 1e-6);
    }

    #[test]
    fn graph_editor_sampling_and_auto_bezier() {
        let mut p = Property::new(4, "X", "X", PropValue::Scalar(0.0));
        p.add_keyframe(0.0, PropValue::Scalar(0.0));
        p.add_keyframe(1.0, PropValue::Scalar(100.0));
        p.add_keyframe(2.0, PropValue::Scalar(0.0));
        for k in &mut p.keyframes {
            k.in_interp = KeyInterp::AutoBezier;
            k.out_interp = KeyInterp::AutoBezier;
        }
        // At local peak (t=1.0), AutoBezier must not overshoot 100.0.
        let curve = p.sample_value_curve(0.0, 2.0, 41);
        assert_eq!(curve.len(), 41);
        for &(_, ref v) in &curve {
            assert!(v.as_f64().unwrap() <= 100.0 + 1e-6);
        }
        let speeds = p.sample_speed_curve(0.0, 2.0, 21);
        assert_eq!(speeds.len(), 21);
    }
}
