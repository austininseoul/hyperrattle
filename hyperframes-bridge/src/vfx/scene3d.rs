//! `<rfx-camera>` / `<rfx-light>` and 3D material attributes.
//!
//! Camera and light attributes use the engine's (After Effects) world: composition pixels with the origin at the
//! top left, `+x` right, `+y` down and `+z` *away* from the viewer, so a camera in front of the stage has a
//! negative z (`position="960 540 -1800"`). CSS `translateZ()` is positive *towards* the viewer: a CSS z of `100px`
//! is engine z `-100`, and CSS `rotateX` / `rotateY` angles are negated while `rotateZ` keeps its sign.
//!
//! A layer at distance `zoom` from the camera renders 1:1, which makes `zoom` the CSS `perspective` length.
use std::collections::BTreeMap;

use rattlefx_engine::model::{
    CameraKind, CameraOptions, IrisShape, Layer, LightFalloff, LightKind, LightOptions, PropValue, Property,
};

use crate::css::color::parse_color;

/// Full-frame sensor width used by After Effects' focal length.
const FILM_WIDTH_MM: f64 = 36.0;

/// Builds a camera layer from attributes (`data-pos-x/y/z`, `data-target-x/y/z` / `data-poi`, `zoom`, `fov`,
/// `focal-length`, `dof`, `focus-distance`, `aperture`, `blur-level`, `iris-shape`, ...; all accepted with or without
/// the `data-` prefix). Default matches CSS: untransformed z=0 layers render 1:1.
///
/// `fov` is the horizontal angle of view (`fov-y` the vertical one). Without an explicit z the camera sits `zoom` in
/// front of its target. Rotation without a target makes a one-node camera.
pub fn build_camera(
    attrs: &BTreeMap<String, String>,
    name: &str,
    comp: (u32, u32),
    duration: f64,
    uid: &mut u64,
) -> (Layer, Vec<String>) {
    let mut a = Attrs::new(attrs);
    let (w, h) = (f64::from(comp.0), f64::from(comp.1));
    let mut layer = Layer::new_camera(next(uid), name, comp.0, comp.1, duration);
    let mut o = CameraOptions::new_for_comp(w, h);

    let default_zoom = o.zoom.value.as_f64().unwrap_or(w);
    let focal = a.num(&["focal-length"]).filter(|v| *v > 0.0).map(|mm| w * mm / FILM_WIDTH_MM);
    let fov = a.num(&["fov", "angle-of-view", "fov-x"]).and_then(|deg| fov_to_zoom(deg, w));
    let fov_y = a.num(&["fov-y"]).and_then(|deg| fov_to_zoom(deg, h));
    let zoom = a.num(&["zoom", "perspective"]).filter(|v| *v > 0.0).or(fov).or(fov_y).or(focal).unwrap_or(default_zoom);

    let rotation = apply_rotation(&mut layer, &mut a);
    let target = a.vector(TARGET, TARGET_AXES);
    let one_node = a.text(&["kind", "type", "node"]).map(|k| matches!(key(&k).as_str(), "onenode" | "one" | "1" | "free"));
    if one_node.unwrap_or(rotation && target == [None; 3]) {
        o.kind = CameraKind::OneNode;
    }
    let target = fill(target, [w * 0.5, h * 0.5, 0.0]);
    let position = fill(a.vector(POSITION, POSITION_AXES), [w * 0.5, h * 0.5, target[2] - zoom]);
    layer.transform.position.value = PropValue::Vec3(position);

    o.point_of_interest.value = PropValue::Vec3(target);
    o.zoom.value = PropValue::Scalar(zoom);
    let distance = position.iter().zip(target).map(|(p, t)| (p - t).powi(2)).sum::<f64>().sqrt();
    o.focus_distance.value = PropValue::Scalar(if distance > 1.0 { distance } else { zoom });
    a.set_flag(&["dof", "depth-of-field"], &mut o.depth_of_field);
    a.set(&["focus-distance", "focus"], &mut o.focus_distance);
    a.set(&["aperture"], &mut o.aperture);
    a.set(&["blur-level"], &mut o.blur_level);
    a.set(&["iris-rotation"], &mut o.iris_rotation);
    a.set(&["iris-roundness", "roundness"], &mut o.iris_roundness);
    a.set(&["iris-aspect-ratio", "iris-aspect"], &mut o.iris_aspect_ratio);
    a.set(&["iris-diffraction-fringe", "diffraction-fringe"], &mut o.iris_diffraction_fringe);
    a.set(&["highlight-gain"], &mut o.highlight_gain);
    a.set(&["highlight-threshold"], &mut o.highlight_threshold);
    a.set(&["highlight-saturation"], &mut o.highlight_saturation);
    if let Some(s) = a.text(&["iris-shape", "iris"]) {
        match iris_shape(&s) {
            Some(shape) => o.iris_shape = shape,
            None => a.warnings.push(format!("unknown iris shape `{s}`")),
        }
    }
    layer.camera = Some(o);
    (layer, a.warnings)
}

/// `type="point|spot|parallel|ambient|..."`, `color`, `intensity`, `cone-angle`, `cone-feather`, `falloff`,
/// `casts-shadows`, `shadow-darkness`, `shadow-diffusion`, position and target.
///
/// Intensity, feather and darkness are percentages (`100` = `100%`). The engine has no image-based lighting:
/// `environment` becomes an ambient light with a warning. Defaults to a point light 500 px in front of the stage centre.
pub fn build_light(
    attrs: &BTreeMap<String, String>,
    name: &str,
    comp: (u32, u32),
    duration: f64,
    uid: &mut u64,
) -> (Layer, Vec<String>) {
    let mut a = Attrs::new(attrs);
    let center = [f64::from(comp.0) * 0.5, f64::from(comp.1) * 0.5];
    let kind = match a.text(&["type", "kind", "light-type"]) {
        None => LightKind::Point,
        Some(s) => match key(&s).as_str() {
            "point" => LightKind::Point,
            "spot" | "spotlight" => LightKind::Spot,
            "parallel" | "directional" | "distant" | "sun" => LightKind::Parallel,
            "ambient" => LightKind::Ambient,
            "environment" => {
                a.warnings.push("environment lights are approximated by an ambient light".to_string());
                LightKind::Ambient
            }
            _ => {
                a.warnings.push(format!("unknown light type `{s}`, using point"));
                LightKind::Point
            }
        },
    };
    let mut layer = Layer::new_light(next(uid), name, kind, comp.0, comp.1, duration);
    let mut o = LightOptions::new(kind);
    apply_rotation(&mut layer, &mut a);
    let position = fill(a.vector(POSITION, POSITION_AXES), [center[0], center[1], -500.0]);
    layer.transform.position.value = PropValue::Vec3(position);
    o.point_of_interest.value = PropValue::Vec3(fill(a.vector(TARGET, TARGET_AXES), [center[0], center[1], 0.0]));

    if let Some(s) = a.text(&["color", "colour"]) {
        match parse_color(&s) {
            Some(c) => o.color.value = PropValue::Color(c),
            None => a.warnings.push(format!("invalid light colour `{s}`")),
        }
    }
    a.set(&["intensity"], &mut o.intensity);
    a.set(&["cone-angle", "cone"], &mut o.cone_angle);
    a.set(&["cone-feather", "feather"], &mut o.cone_feather);
    a.set(&["radius", "falloff-radius", "falloff-start"], &mut o.radius);
    a.set(&["falloff-distance"], &mut o.falloff_distance);
    a.set_flag(&["casts-shadows", "cast-shadows", "shadows"], &mut o.casts_shadows);
    a.set(&["shadow-darkness"], &mut o.shadow_darkness);
    a.set(&["shadow-diffusion", "shadow-softness"], &mut o.shadow_diffusion);
    if let Some(s) = a.text(&["falloff"]) {
        match key(&s).as_str() {
            "none" => o.falloff = LightFalloff::None,
            "smooth" | "linear" => o.falloff = LightFalloff::Smooth,
            "inversesquareclamped" | "inversesquare" | "quadratic" => o.falloff = LightFalloff::InverseSquareClamped,
            _ => a.warnings.push(format!("unknown light falloff `{s}`")),
        }
    }
    layer.light = Some(o);
    (layer, a.warnings)
}

/// Applies `data-casts-shadows`, `data-accepts-shadows`, `data-accepts-lights`, `data-ambient`, `data-diffuse`,
/// `data-specular`, `data-shininess`, `data-metal`, `data-reflection` ... to `layer.material`.
///
/// Coefficients are percentages. `casts-shadows="only"` renders just the shadow. The engine has no reflections, so
/// `data-reflection` has no effect. Unparseable values keep the current setting.
pub fn apply_material(layer: &mut Layer, attrs: &BTreeMap<String, String>) {
    let mut a = Attrs::new(attrs);
    let m = &mut layer.material;
    if let Some(s) = a.text(&["casts-shadows", "cast-shadows"]) {
        let mode = if key(&s) == "only" { Some(2) } else { flag(&s).map(i32::from) };
        if let Some(mode) = mode {
            m.casts_shadows.value = PropValue::Enum(mode);
        }
    }
    a.set_flag(&["accepts-shadows", "receive-shadows", "receives-shadows"], &mut m.accepts_shadows);
    a.set_flag(&["accepts-lights", "receives-lights"], &mut m.accepts_lights);
    a.set(&["light-transmission"], &mut m.light_transmission);
    a.set(&["ambient"], &mut m.ambient);
    a.set(&["diffuse"], &mut m.diffuse);
    a.set(&["specular", "specular-intensity"], &mut m.specular_intensity);
    a.set(&["shininess", "specular-shininess"], &mut m.specular_shininess);
    a.set(&["metal", "metalness"], &mut m.metal);
}

const POSITION: &[&str] = &["position", "pos"];
const POSITION_AXES: [&[&str]; 3] = [&["pos-x", "position-x", "x"], &["pos-y", "position-y", "y"], &["pos-z", "position-z", "z"]];
const TARGET: &[&str] = &["target", "poi", "point-of-interest", "look-at"];
const TARGET_AXES: [&[&str]; 3] = [&["target-x", "poi-x"], &["target-y", "poi-y"], &["target-z", "poi-z"]];

struct Attrs<'a> {
    map: &'a BTreeMap<String, String>,
    warnings: Vec<String>,
}

impl<'a> Attrs<'a> {
    fn new(map: &'a BTreeMap<String, String>) -> Self {
        Self { map, warnings: Vec::new() }
    }

    fn text(&self, names: &[&str]) -> Option<String> {
        names
            .iter()
            .find_map(|n| self.map.get(&format!("data-{n}")).or_else(|| self.map.get(*n)))
            .map(|v| v.trim().to_string())
    }

    fn num(&mut self, names: &[&str]) -> Option<f64> {
        let s = self.text(names)?;
        let value = number(&s);
        if value.is_none() {
            self.warnings.push(format!("invalid number `{s}` for `{}`", names.first().copied().unwrap_or_default()));
        }
        value
    }

    fn set(&mut self, names: &[&str], prop: &mut Property) {
        if let Some(v) = self.num(names) {
            prop.value = PropValue::Scalar(v);
        }
    }

    fn set_flag(&mut self, names: &[&str], prop: &mut Property) {
        let Some(s) = self.text(names) else { return };
        match flag(&s) {
            Some(b) => prop.value = PropValue::Bool(b),
            None => self.warnings.push(format!("invalid flag `{s}`")),
        }
    }

    /// Whole-vector attribute overlaid with per-axis attributes.
    fn vector(&mut self, whole: &[&str], axes: [&[&str]; 3]) -> [Option<f64>; 3] {
        let mut out = [None; 3];
        if let Some(s) = self.text(whole) {
            let parts = s
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|p| !p.is_empty())
                .map(number)
                .collect::<Option<Vec<_>>>();
            match parts.as_deref() {
                Some([x, y]) => out = [Some(*x), Some(*y), None],
                Some([x, y, z]) => out = [Some(*x), Some(*y), Some(*z)],
                _ => self.warnings.push(format!("expected `x y z`, got `{s}`")),
            }
        }
        for (slot, names) in out.iter_mut().zip(axes) {
            *slot = self.num(names).or(*slot);
        }
        out
    }
}

fn apply_rotation(layer: &mut Layer, a: &mut Attrs) -> bool {
    let t = &mut layer.transform;
    let mut any = false;
    for (names, prop) in [
        (["rot-x", "rotation-x", "rotate-x", "pitch"], &mut t.x_rotation),
        (["rot-y", "rotation-y", "rotate-y", "yaw"], &mut t.y_rotation),
        (["rot-z", "rotation-z", "rotate-z", "roll"], &mut t.z_rotation),
    ] {
        if let Some(v) = a.num(&names) {
            prop.value = PropValue::Scalar(v);
            any = true;
        }
    }
    any
}

fn next(uid: &mut u64) -> u64 {
    let id = *uid;
    *uid += 1;
    id
}

fn fill(v: [Option<f64>; 3], default: [f64; 3]) -> [f64; 3] {
    [v[0].unwrap_or(default[0]), v[1].unwrap_or(default[1]), v[2].unwrap_or(default[2])]
}

fn fov_to_zoom(deg: f64, extent: f64) -> Option<f64> {
    (deg > 0.0 && deg < 180.0).then(|| extent * 0.5 / (deg.to_radians() * 0.5).tan())
}

fn number(s: &str) -> Option<f64> {
    let s = ["px", "deg", "mm", "%"].iter().find_map(|u| s.strip_suffix(u)).unwrap_or(s);
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn flag(s: &str) -> Option<bool> {
    match key(s).as_str() {
        "" | "true" | "on" | "yes" | "1" => Some(true),
        "false" | "off" | "no" | "0" | "none" => Some(false),
        _ => None,
    }
}

fn key(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

fn iris_shape(s: &str) -> Option<IrisShape> {
    Some(match key(s).as_str() {
        "fastrectangle" | "rectangle" | "fast" => IrisShape::FastRectangle,
        "triangle" | "3" => IrisShape::Triangle,
        "square" | "4" => IrisShape::Square,
        "pentagon" | "5" => IrisShape::Pentagon,
        "hexagon" | "6" => IrisShape::Hexagon,
        "heptagon" | "7" => IrisShape::Heptagon,
        "octagon" | "8" => IrisShape::Octagon,
        "nonagon" | "9" => IrisShape::Nonagon,
        "decagon" | "10" | "circle" => IrisShape::Decagon,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use rattlefx_engine::compositor::RenderOptions;
    use rattlefx_engine::model::{FrameRate, ImageF32, Project};
    use rattlefx_engine::session::StudioSession;

    use super::*;

    const COMP: (u32, u32) = (160, 90);

    fn attrs(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn render(layers: Vec<Layer>) -> ImageF32 {
        let mut project = Project::new("t");
        project.create_comp("c", COMP.0, COMP.1, FrameRate::FPS_30, 1.0);
        let comp = project.active_comp_mut().unwrap();
        comp.layers = layers;
        let id = comp.id;
        let mut session = StudioSession::new();
        session.project = project;
        session.render_frame_at(id, 0.0, &RenderOptions::default()).unwrap().color
    }

    fn solid(uid: u64, size: (u32, u32), pos: [f64; 3], is_3d: bool) -> Layer {
        let mut l = Layer::new_solid(uid, "s", size.0, size.1, [1.0, 1.0, 1.0, 1.0], 1.0);
        l.transform.position.value = PropValue::Vec3(pos);
        l.is_3d = is_3d;
        l
    }

    fn camera(pairs: &[(&str, &str)]) -> Layer {
        let (l, w) = build_camera(&attrs(pairs), "cam", COMP, 1.0, &mut 100);
        assert_eq!(w, Vec::<String>::new());
        l
    }

    #[test]
    fn default_camera_renders_z0_layers_like_2d() {
        let flat = render(vec![solid(1, (40, 20), [50.0, 30.0, 0.0], false)]);
        for cam in [camera(&[]), camera(&[("fov", "60")]), camera(&[("perspective", "800")])] {
            let three_d = render(vec![cam, solid(1, (40, 20), [50.0, 30.0, 0.0], true)]);
            for (x, y) in [(31, 21), (50, 30), (68, 38), (28, 30), (72, 30), (50, 18), (50, 42)] {
                assert!((flat.get_pixel(x, y)[0] - three_d.get_pixel(x, y)[0]).abs() < 0.02, "({x},{y})");
            }
            assert!(three_d.get_pixel(50, 30)[0] > 0.98 && three_d.get_pixel(28, 30)[0] < 0.02);
        }
    }

    #[test]
    fn negative_z_is_closer_to_the_camera() {
        let width = |z: f64| {
            let img = render(vec![camera(&[("zoom", "400")]), solid(1, (40, 20), [80.0, 45.0, z], true)]);
            (0..160).filter(|x| img.get_pixel(*x, 45)[0] > 0.5).count()
        };
        assert_eq!((width(0.0), width(-200.0), width(400.0)), (40, 80, 20));
    }

    #[test]
    fn camera_attributes() {
        let l = camera(&[
            ("position", "960 540 -1800"),
            ("data-target", "960,540,0"),
            ("data-pos-x", "100"),
            ("fov", "90"),
            ("dof", "true"),
            ("iris-shape", "hexagon"),
            ("data-aperture", "120px"),
        ]);
        assert_eq!(l.transform.position.value, PropValue::Vec3([100.0, 540.0, -1800.0]));
        let o = l.camera.unwrap();
        assert!((o.zoom.value.as_f64().unwrap() - 80.0).abs() < 1e-9);
        assert_eq!(o.kind, CameraKind::TwoNode);
        assert_eq!(o.iris_shape, IrisShape::Hexagon);
        assert_eq!(o.depth_of_field.value, PropValue::Bool(true));
        assert_eq!(o.aperture.value, PropValue::Scalar(120.0));
        assert_eq!(camera(&[("rotation-y", "10")]).camera.unwrap().kind, CameraKind::OneNode);
    }

    #[test]
    fn bad_values_warn_and_keep_defaults() {
        let a = attrs(&[("zoom", "wide"), ("iris-shape", "blob"), ("position", "1 2 3 4")]);
        let (l, w) = build_camera(&a, "cam", COMP, 1.0, &mut 1);
        assert_eq!(w.len(), 3, "{w:?}");
        assert_eq!(l.transform.position.value.as_vec3().unwrap()[0], 80.0);
        let (l, w) = build_light(&attrs(&[("type", "environment")]), "l", COMP, 1.0, &mut 1);
        assert_eq!((l.light.unwrap().kind, w.len()), (LightKind::Ambient, 1));
    }

    #[test]
    fn depth_of_field_blurs_out_of_focus_layers() {
        let edge = |dof: &str| {
            let cam = camera(&[("zoom", "300"), ("dof", dof), ("focus-distance", "100"), ("aperture", "10")]);
            render(vec![cam, solid(1, (60, 60), [80.0, 45.0, 0.0], true)]).get_pixel(52, 45)[0]
        };
        assert!(edge("false") > 0.98);
        assert!(edge("true") < 0.9);
    }

    #[test]
    fn shadow_casting_light_darkens_the_receiver() {
        let shaded = |casts: &str| {
            let a = attrs(&[("type", "point"), ("position", "20 45 -200"), ("intensity", "150%"), ("casts-shadows", casts)]);
            let (light, w) = build_light(&a, "l", COMP, 1.0, &mut 200);
            assert!(w.is_empty());
            let mut caster = solid(1, (20, 20), [60.0, 45.0, -80.0], true);
            apply_material(&mut caster, &attrs(&[("data-casts-shadows", "only")]));
            let mut floor = solid(2, COMP, [80.0, 45.0, 0.0], true);
            apply_material(&mut floor, &attrs(&[("data-diffuse", "80"), ("data-specular", "0")]));
            let img = render(vec![camera(&[]), light, caster, floor]);
            // Light (20,45,-200) through the caster centre (60,45,-80) reaches z=0 at x = 86.7.
            (img.get_pixel(87, 45)[0], img.get_pixel(20, 45)[0])
        };
        let (lit, open) = shaded("false");
        let (shadow, open_with_shadow) = shaded("true");
        assert!(lit > 0.5, "{lit}");
        assert!(shadow < 0.1, "{shadow}");
        assert!((open - open_with_shadow).abs() < 1e-4);
    }

    #[test]
    fn material_attributes() {
        let mut l = solid(1, (4, 4), [0.0; 3], true);
        apply_material(&mut l, &attrs(&[("data-casts-shadows", ""), ("data-accepts-lights", "false"), ("data-metal", "20%")]));
        assert_eq!(l.material.casts_shadows.value, PropValue::Enum(1));
        assert_eq!(l.material.accepts_lights.value, PropValue::Bool(false));
        assert_eq!(l.material.metal.value, PropValue::Scalar(20.0));
        assert_eq!(l.material.diffuse.value, PropValue::Scalar(50.0));
    }
}
