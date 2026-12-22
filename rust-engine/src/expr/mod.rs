//! Pure-Rust sandboxed JavaScript Expression Engine for RattleFX.
//!
//! Supports full JavaScript expression syntax, Legacy After Effects vector array maths,
//! deterministic Perlin wiggle/noise/PRNG, `loopIn`/`loopOut`, `posterizeTime`, `smooth`,
//! 2D/3D coordinate transforms, `sampleImage`, `footage().sourceData`, and strict execution
//! step/recursion limits.

#![forbid(unsafe_code)]

pub mod builtins;
pub mod eval;
pub mod lexer;
pub mod parser;

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::model::{Comp, Layer, Project, PropValue, Property};

use self::builtins::{ExprHost, js_to_prop_value};
use self::eval::{EvalConfig, EvalError, Evaluator, HostBridge, JsValue};
use self::parser::parse_program;

/// Error returned when parsing or evaluating a property expression.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExprError {
    Syntax { line: u32, col: u32, message: String },
    StepLimitExceeded(usize),
    RecursionLimitExceeded(usize),
    Runtime(String),
}

impl fmt::Display for ExprError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax { line, col, message } => write!(f, "Syntax error at {line}:{col}: {message}"),
            Self::StepLimitExceeded(n) => write!(f, "Expression exceeded maximum execution limit ({n} steps)"),
            Self::RecursionLimitExceeded(n) => write!(f, "Expression exceeded maximum recursion depth ({n})"),
            Self::Runtime(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for ExprError {}

impl From<EvalError> for ExprError {
    fn from(e: EvalError) -> Self {
        match e {
            EvalError::StepLimitExceeded(n) => Self::StepLimitExceeded(n),
            EvalError::RecursionLimitExceeded(n) => Self::RecursionLimitExceeded(n),
            EvalError::Runtime(m) | EvalError::Thrown(m) => Self::Runtime(m),
        }
    }
}

/// Evaluates a JavaScript motion-graphics expression on `prop` at `time` (in composition seconds).
///
/// The evaluator is strictly sandboxed with instruction-step and recursion-depth limits so
/// user expressions can never hang or crash the host application.
pub fn evaluate_expression(
    code: &str,
    project: &Project,
    comp: &Comp,
    layer: &Layer,
    prop: &Property,
    time: f64,
) -> Result<PropValue, ExprError> {
    evaluate_expression_with_config(code, project, comp, layer, prop, time, EvalConfig::expression_default())
}

/// Evaluates a JavaScript motion-graphics expression with custom sandbox limits.
pub fn evaluate_expression_with_config(
    code: &str,
    project: &Project,
    comp: &Comp,
    layer: &Layer,
    prop: &Property,
    time: f64,
    config: EvalConfig,
) -> Result<PropValue, ExprError> {
    if code.trim().is_empty() {
        return Ok(prop.eval_at(time));
    }
    let program = parse_program(code).map_err(|e| ExprError::Syntax { line: e.span.line, col: e.span.col, message: e.message })?;
    let mut evaluator = Evaluator::new(config);
    let mut host = ExprHost::new(project, comp, layer, prop, time);
    host.install_globals(&mut evaluator);

    let raw = evaluator.exec_program(&program, &mut host)?;
    let resolved = match raw {
        JsValue::Host(ref h) => host.coerce_host_value(h).unwrap_or(raw),
        JsValue::Undefined => return Ok(prop.eval_at(time)),
        other => other,
    };
    let template = prop.eval_at(time);
    js_to_prop_value(&resolved, &template).map_err(ExprError::from)
}

/// Returns the categorized After Effects-compatible Expression Language Menu entries for the UI.
pub fn expression_language_menu() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        (
            "Global",
            vec![
                "comp(name)",
                "footage(name)",
                "thisComp",
                "thisLayer",
                "thisProperty",
                "time",
                "colorDepth",
                "posterizeTime(framesPerSecond)",
                "value",
                "index",
            ],
        ),
        (
            "Vector Math",
            vec![
                "add(vec1, vec2)",
                "sub(vec1, vec2)",
                "mul(vec, amount)",
                "div(vec, amount)",
                "clamp(value, limit1, limit2)",
                "dot(vec1, vec2)",
                "cross(vec1, vec2)",
                "normalize(vec)",
                "length(vec)",
                "length(point1, point2)",
                "lookAt(fromPoint, atPoint)",
            ],
        ),
        (
            "Random Numbers",
            vec![
                "seedRandom(seed, timeless=false)",
                "random()",
                "random(maxValOrArray)",
                "random(minValOrArray, maxValOrArray)",
                "gaussRandom()",
                "gaussRandom(maxValOrArray)",
                "gaussRandom(minValOrArray, maxValOrArray)",
                "noise(valOrArray)",
            ],
        ),
        (
            "Interpolation",
            vec![
                "linear(t, value1, value2)",
                "linear(t, tMin, tMax, value1, value2)",
                "ease(t, value1, value2)",
                "ease(t, tMin, tMax, value1, value2)",
                "easeIn(t, value1, value2)",
                "easeIn(t, tMin, tMax, value1, value2)",
                "easeOut(t, value1, value2)",
                "easeOut(t, tMin, tMax, value1, value2)",
            ],
        ),
        (
            "Color Conversion",
            vec!["rgbToHsl(rgbaArray)", "hslToRgb(hslaArray)"],
        ),
        (
            "Other Math",
            vec!["degreesToRadians(degrees)", "radiansToDegrees(radians)"],
        ),
        (
            "Time Conversion",
            vec![
                "timeToFrames(t=time+thisComp.displayStartTime, fps=1.0/thisComp.frameDuration, isDuration=false)",
                "framesToTime(frames, fps=1.0/thisComp.frameDuration)",
                "timeToTimecode(t=time+thisComp.displayStartTime, timecodeBase=30, isDuration=false)",
                "timeToCurrentFormat(t=time+thisComp.displayStartTime, fps=1.0/thisComp.frameDuration, isDuration=false)",
            ],
        ),
        (
            "Comp",
            vec![
                "layer(index)",
                "layer(name)",
                "layer(otherLayer, relIndex)",
                "marker",
                "numLayers",
                "activeCamera",
                "width",
                "height",
                "duration",
                "frameDuration",
                "pixelAspect",
                "shutterAngle",
                "shutterPhase",
                "bgColor",
                "displayStartTime",
                "name",
            ],
        ),
        (
            "Footage",
            vec!["width", "height", "duration", "frameDuration", "name", "sourceData", "dataValue(dataPath)"],
        ),
        (
            "Layer",
            vec![
                "source",
                "effect(name)",
                "mask(name)",
                "width",
                "height",
                "index",
                "parent",
                "hasParent",
                "inPoint",
                "outPoint",
                "startTime",
                "hasVideo",
                "hasAudio",
                "enabled",
                "active",
                "audioActive",
                "sampleImage(point, radius=[0.5, 0.5], postEffect=true, t=time)",
                "sourceRectAtTime(t=time, includeExtents=false)",
                "marker",
            ],
        ),
        (
            "Layer Properties",
            vec![
                "anchorPoint",
                "position",
                "scale",
                "rotation",
                "xRotation",
                "yRotation",
                "zRotation",
                "orientation",
                "opacity",
                "audioLevels",
                "timeRemap",
                "text.sourceText",
            ],
        ),
        (
            "Layer Space Transforms",
            vec![
                "toComp(point, t=time)",
                "fromComp(point, t=time)",
                "toWorld(point, t=time)",
                "fromWorld(point, t=time)",
                "toCompVec(vec, t=time)",
                "fromCompVec(vec, t=time)",
                "toWorldVec(vec, t=time)",
                "fromWorldVec(vec, t=time)",
            ],
        ),
        (
            "Property",
            vec![
                "value",
                "valueAtTime(t)",
                "velocity",
                "velocityAtTime(t)",
                "speed",
                "speedAtTime(t)",
                "wiggle(freq, amp, octaves=1, amp_mult=0.5, t=time)",
                "temporalWiggle(freq, amp, octaves=1, amp_mult=0.5, t=time)",
                "smooth(width=0.2, samples=5, t=time)",
                "loopIn(type=\"cycle\", numKeyframes=0)",
                "loopOut(type=\"cycle\", numKeyframes=0)",
                "loopInDuration(type=\"cycle\", duration=0)",
                "loopOutDuration(type=\"cycle\", duration=0)",
                "key(index)",
                "nearestKey(t)",
                "numKeys",
                "propertyGroup(countUp=1)",
                "propertyIndex",
                "name",
            ],
        ),
        (
            "Path Property",
            vec!["createPath(points, inTangents, outTangents, isClosed=true)", "points(t=time)", "inTangents(t=time)", "outTangents(t=time)", "isClosed()"],
        ),
        (
            "JavaScript Math",
            vec![
                "Math.PI",
                "Math.sin(value)",
                "Math.cos(value)",
                "Math.tan(value)",
                "Math.atan2(y, x)",
                "Math.abs(value)",
                "Math.sqrt(value)",
                "Math.pow(value, exponent)",
                "Math.min(value1, value2)",
                "Math.max(value1, value2)",
                "Math.round(value)",
                "Math.floor(value)",
                "Math.ceil(value)",
            ],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EffectInstance, FootageItem, FootageKind, FrameRate, ImageF32, Layer, Marker, ProjectItem};

    fn sample_fixture() -> (Project, u64) {
        let mut proj = Project::new("Expr Test");
        proj.bits_per_channel = 32;
        let comp_id = proj.create_comp("Main", 1920, 1080, FrameRate::FPS_30, 10.0);

        let mut l1 = Layer::new_solid(proj.alloc_uid(), "Hero", 400, 200, [1.0, 0.25, 0.5, 1.0], 10.0);
        l1.transform.position.value = PropValue::Vec3([100.0, 200.0, 0.0]);
        l1.transform.opacity.add_keyframe(0.0, PropValue::Scalar(0.0));
        l1.transform.opacity.add_keyframe(1.0, PropValue::Scalar(100.0));
        l1.effects.push(EffectInstance::new(
            proj.alloc_uid(),
            "ADBE Slider Control",
            "Slider Control",
            vec![Property::new(proj.alloc_uid(), "Slider", "ADBE Slider Control-0001", PropValue::Scalar(42.0))],
        ));

        let mut l2 = Layer::new_solid(proj.alloc_uid(), "Follower", 200, 200, [0.0, 1.0, 0.0, 1.0], 10.0);
        l2.parent_id = Some(l1.uid);
        l2.transform.anchor_point.value = PropValue::Vec3([0.0, 0.0, 0.0]);
        l2.transform.position.value = PropValue::Vec3([50.0, 25.0, 0.0]);

        let mut data_f = FootageItem::new(proj.alloc_uid(), "data.json", "/tmp/data.json", FootageKind::Data);
        data_f.data_json = Some(serde_json::json!({ "title": "RattleFX", "score": 98.5, "items": [10, 20, 30] }));
        proj.add_item(ProjectItem::Footage(data_f));

        let mut img_f = FootageItem::new(proj.alloc_uid(), "tex.png", "/tmp/tex.png", FootageKind::Still);
        img_f.width = 4;
        img_f.height = 4;
        img_f.cached_image = Some(ImageF32::filled(4, 4, [0.2, 0.4, 0.8, 1.0]));
        let img_id = proj.add_item(ProjectItem::Footage(img_f));

        let mut l3 = Layer::new_footage(proj.alloc_uid(), "TexLayer", img_id, 1920, 1080, 10.0);
        l3.transform.position.value = PropValue::Vec3([0.0, 0.0, 0.0]);

        let comp = proj.comp_by_id_mut(comp_id).unwrap();
        comp.markers.push(Marker::new(2.0, "Beat"));
        comp.layers.push(l1);
        comp.layers.push(l2);
        comp.layers.push(l3);

        (proj, comp_id)
    }

    #[test]
    fn legacy_vector_maths_and_js_features() {
        let (proj, comp_id) = sample_fixture();
        let comp = proj.comp_by_id(comp_id).unwrap();
        let layer = &comp.layers[0];
        let prop = &layer.transform.position;

        let res = evaluate_expression("value + [10, 20]", &proj, comp, layer, prop, 0.0).unwrap();
        assert_eq!(res, PropValue::Vec3([110.0, 220.0, 0.0]));

        let res2 = evaluate_expression("[10, 20] * 2 + [5, 0]", &proj, comp, layer, prop, 0.0).unwrap();
        assert_eq!(res2, PropValue::Vec3([25.0, 40.0, 0.0]));

        // Arrow functions, template literals, closures, destructuring, try/catch
        let txt_prop = Property::new(999, "Source Text", "ADBE Text Document", PropValue::Text(String::new()));
        let code = r#"
            const [a, b] = [3, 4];
            const sq = x => x * x;
            let total = [a, b].map(sq).reduce((acc, v) => acc + v, 0);
            let msg = "";
            try { throw "boom"; } catch (e) { msg = e; }
            `sum=${total}:${msg}`
        "#;
        let out = evaluate_expression(code, &proj, comp, layer, &txt_prop, 1.0).unwrap();
        assert_eq!(out, PropValue::Text("sum=25:boom".to_string()));
    }

    #[test]
    fn callable_objects_and_property_group_rigging() {
        let (proj, comp_id) = sample_fixture();
        let comp = proj.comp_by_id(comp_id).unwrap();
        let layer = &comp.layers[0];
        let slider_prop = &layer.effects[0].params[0];

        // layer("Effects")(1)(1) and effect("Slider Control")("Slider")
        let r1 = evaluate_expression(r#"thisLayer("Effects")(1)(1) * 2"#, &proj, comp, layer, slider_prop, 0.0).unwrap();
        assert_eq!(r1, PropValue::Scalar(84.0));

        let r2 = evaluate_expression(r#"effect("Slider Control")("Slider") + 8"#, &proj, comp, layer, slider_prop, 0.0).unwrap();
        assert_eq!(r2, PropValue::Scalar(50.0));

        // propertyGroup & propertyIndex
        let r3 = evaluate_expression(r#"thisProperty.propertyGroup(1).propertyIndex * 10 + thisProperty.propertyIndex"#, &proj, comp, layer, slider_prop, 0.0).unwrap();
        assert_eq!(r3, PropValue::Scalar(11.0));
    }

    #[test]
    fn interpolation_vector_math_and_color_conversion() {
        let (proj, comp_id) = sample_fixture();
        let comp = proj.comp_by_id(comp_id).unwrap();
        let layer = &comp.layers[0];
        let s_prop = &layer.transform.opacity;

        assert_eq!(evaluate_expression("linear(0.5, 0, 1, 10, 30)", &proj, comp, layer, s_prop, 0.5).unwrap(), PropValue::Scalar(20.0));
        assert_eq!(evaluate_expression("ease(0.5, 0, 1, 0, 100)", &proj, comp, layer, s_prop, 0.5).unwrap(), PropValue::Scalar(50.0));
        assert_eq!(evaluate_expression("length([0, 0], [3, 4])", &proj, comp, layer, s_prop, 0.0).unwrap(), PropValue::Scalar(5.0));
        assert_eq!(evaluate_expression("dot([1, 2, 3], [4, 5, 6])", &proj, comp, layer, s_prop, 0.0).unwrap(), PropValue::Scalar(32.0));
        assert_eq!(evaluate_expression("clamp(150, 0, 100)", &proj, comp, layer, s_prop, 0.0).unwrap(), PropValue::Scalar(100.0));

        let col_prop = Property::new(777, "Color", "color", PropValue::Color([0.0; 4]));
        let c = evaluate_expression("hslToRgb(rgbToHsl([1, 0.5, 0.25, 0.8]))", &proj, comp, layer, &col_prop, 0.0).unwrap();
        if let PropValue::Color(rgba) = c {
            assert!((rgba[0] - 1.0).abs() < 1e-6);
            assert!((rgba[1] - 0.5).abs() < 1e-6);
            assert!((rgba[2] - 0.25).abs() < 1e-6);
            assert!((rgba[3] - 0.8).abs() < 1e-6);
        } else {
            panic!("Expected Color");
        }
    }

    #[test]
    fn wiggle_posterize_random_and_loops() {
        let (proj, comp_id) = sample_fixture();
        let comp = proj.comp_by_id(comp_id).unwrap();
        let layer = &comp.layers[0];
        let pos_prop = &layer.transform.position;
        let op_prop = &layer.transform.opacity;

        // Deterministic wiggle: identical across repeated evaluations, smooth across time
        let w1 = evaluate_expression("wiggle(2, 40, 2, 0.5)", &proj, comp, layer, pos_prop, 1.25).unwrap();
        let w2 = evaluate_expression("wiggle(2, 40, 2, 0.5)", &proj, comp, layer, pos_prop, 1.25).unwrap();
        assert_eq!(w1, w2);

        // posterizeTime quantizes time & wiggle across frames within the same quantized bucket
        let p1 = evaluate_expression("posterizeTime(2); wiggle(3, 50)", &proj, comp, layer, pos_prop, 0.6).unwrap();
        let p2 = evaluate_expression("posterizeTime(2); wiggle(3, 50)", &proj, comp, layer, pos_prop, 0.9).unwrap();
        assert_eq!(p1, p2);

        // seedRandom(seed, timeless=true) gives identical values at different times
        let r1 = evaluate_expression("seedRandom(7, true); random(10, 20)", &proj, comp, layer, op_prop, 0.0).unwrap();
        let r2 = evaluate_expression("seedRandom(7, true); random(10, 20)", &proj, comp, layer, op_prop, 5.5).unwrap();
        assert_eq!(r1, r2);

        // loopOut cycle, pingpong, offset, continue on opacity (0 at t=0 -> 100 at t=1)
        assert_eq!(evaluate_expression(r#"loopOut("cycle")"#, &proj, comp, layer, op_prop, 1.25).unwrap(), PropValue::Scalar(25.0));
        assert_eq!(evaluate_expression(r#"loopOut("pingpong")"#, &proj, comp, layer, op_prop, 1.25).unwrap(), PropValue::Scalar(75.0));
        assert_eq!(evaluate_expression(r#"loopOut("offset")"#, &proj, comp, layer, op_prop, 2.5).unwrap(), PropValue::Scalar(250.0));
        let cont = evaluate_expression(r#"loopOut("continue")"#, &proj, comp, layer, op_prop, 2.0).unwrap();
        assert!((cont.as_f64().unwrap() - 200.0).abs() < 1e-6, "got {cont:?}");
    }

    #[test]
    fn space_transforms_sample_image_footage_and_sandbox_limits() {
        let (proj, comp_id) = sample_fixture();
        let comp = proj.comp_by_id(comp_id).unwrap();
        let child = &comp.layers[1];
        let tex_layer = &comp.layers[2];

        // Child at (50, 25) parented to Hero at (100, 200) with Hero anchor (200, 100):
        // World pos of child (0, 0) = (100 - 200 + 50, 200 - 100 + 25) = (-50, 125)
        let world = evaluate_expression("toComp([0, 0])", &proj, comp, child, &child.transform.position, 0.0).unwrap();
        assert_eq!(world, PropValue::Vec3([-50.0, 125.0, 0.0]));

        let back = evaluate_expression("fromComp(toComp([12, 34]))", &proj, comp, child, &child.transform.position, 0.0).unwrap();
        if let PropValue::Vec3(v) = back {
            assert!((v[0] - 12.0).abs() < 1e-6);
            assert!((v[1] - 34.0).abs() < 1e-6);
        } else {
            panic!("Expected Vec3");
        }

        // sampleImage on footage layer
        let col_prop = Property::new(501, "Col", "col", PropValue::Color([0.0; 4]));
        let px = evaluate_expression("sampleImage([2, 2], [0.5, 0.5])", &proj, comp, tex_layer, &col_prop, 0.0).unwrap();
        if let PropValue::Color(rgba) = px {
            assert!((rgba[0] - 0.2).abs() < 1e-4);
            assert!((rgba[2] - 0.8).abs() < 1e-4);
        } else {
            panic!("Expected Color");
        }

        // footage("data.json").sourceData
        let num_prop = Property::new(502, "Score", "score", PropValue::Scalar(0.0));
        let score = evaluate_expression(r#"footage("data.json").sourceData.score + footage("data.json").sourceData.items[1]"#, &proj, comp, child, &num_prop, 0.0).unwrap();
        assert_eq!(score, PropValue::Scalar(118.5));

        // Infinite loop MUST hit StepLimitExceeded and NOT hang (even inside try/catch!)
        let err = evaluate_expression("try { while (true) {} } catch (e) { 1 }", &proj, comp, child, &num_prop, 0.0).unwrap_err();
        assert!(matches!(err, ExprError::StepLimitExceeded(_)));

        // Infinite recursion MUST hit RecursionLimitExceeded
        let rec_err = evaluate_expression("function f() { return f(); } f()", &proj, comp, child, &num_prop, 0.0).unwrap_err();
        assert!(matches!(rec_err, ExprError::RecursionLimitExceeded(_)));

        // Expression language menu is populated
        let menu = expression_language_menu();
        assert!(menu.len() >= 10);
    }

    #[test]
    fn loop_in_smooth_noise_timecode_markers_masks_and_paths() {
        let (mut proj, comp_id) = sample_fixture();
        let mask_uid = proj.alloc_uid();
        {
            let comp = proj.comp_by_id_mut(comp_id).unwrap();
            let hero = &mut comp.layers[0];
            hero.masks.push(crate::model::Mask::new(mask_uid, "Mask 1", crate::model::BezierPath::rect(0.0, 0.0, 50.0, 50.0)));
            // Shift opacity keyframes to [1.0, 2.0] for loopIn testing
            hero.transform.opacity.keyframes.clear();
            hero.transform.opacity.add_keyframe(1.0, PropValue::Scalar(10.0));
            hero.transform.opacity.add_keyframe(2.0, PropValue::Scalar(50.0));
        }

        let comp = proj.comp_by_id(comp_id).unwrap();
        let hero = &comp.layers[0];
        let op = &hero.transform.opacity;

        // loopIn modes at t = 0.75 (0.25s before first key at t=1.0)
        assert_eq!(evaluate_expression(r#"loopIn("cycle")"#, &proj, comp, hero, op, 0.75).unwrap(), PropValue::Scalar(40.0));
        assert_eq!(evaluate_expression(r#"loopIn("pingpong")"#, &proj, comp, hero, op, 0.75).unwrap(), PropValue::Scalar(20.0));
        assert_eq!(evaluate_expression(r#"loopIn("offset")"#, &proj, comp, hero, op, 0.5).unwrap(), PropValue::Scalar(-10.0));
        let lin_cont = evaluate_expression(r#"loopIn("continue")"#, &proj, comp, hero, op, 0.5).unwrap();
        assert!((lin_cont.as_f64().unwrap() - (-10.0)).abs() < 1e-5);

        // smooth, temporalWiggle, velocity, speed, key, nearestKey, valueAtTime
        let sm = evaluate_expression("smooth(0.2, 5)", &proj, comp, hero, op, 1.5).unwrap();
        assert!((sm.as_f64().unwrap() - 30.0).abs() < 1e-6);
        let tw = evaluate_expression("temporalWiggle(2, 0.1)", &proj, comp, hero, op, 1.5).unwrap();
        assert!(tw.as_f64().unwrap().is_finite());
        assert_eq!(evaluate_expression("valueAtTime(1.5)", &proj, comp, hero, op, 0.0).unwrap(), PropValue::Scalar(30.0));
        assert_eq!(evaluate_expression("key(2).value + nearestKey(1.1).time", &proj, comp, hero, op, 0.0).unwrap(), PropValue::Scalar(51.0));
        let spd = evaluate_expression("speedAtTime(1.5)", &proj, comp, hero, op, 1.5).unwrap();
        assert!((spd.as_f64().unwrap() - 40.0).abs() < 1e-4);

        // 1D/2D/3D noise, cross, normalize, lookAt, easeIn/easeOut, degrees/radians
        let n1 = evaluate_expression("noise(1.23)", &proj, comp, hero, op, 0.0).unwrap().as_f64().unwrap();
        let n2 = evaluate_expression("noise([1.2, 3.4])", &proj, comp, hero, op, 0.0).unwrap().as_f64().unwrap();
        let n3 = evaluate_expression("noise([1.2, 3.4, 5.6])", &proj, comp, hero, op, 0.0).unwrap().as_f64().unwrap();
        assert!((-1.0..=1.0).contains(&n1) && (-1.0..=1.0).contains(&n2) && (-1.0..=1.0).contains(&n3));
        assert_eq!(evaluate_expression("radiansToDegrees(degreesToRadians(90))", &proj, comp, hero, op, 0.0).unwrap(), PropValue::Scalar(90.0));

        let v3_prop = Property::new(800, "V3", "v3", PropValue::Vec3([0.0; 3]));
        assert_eq!(evaluate_expression("cross([1, 0, 0], [0, 1, 0])", &proj, comp, hero, &v3_prop, 0.0).unwrap(), PropValue::Vec3([0.0, 0.0, 1.0]));
        assert_eq!(evaluate_expression("normalize([0, 3, 4])", &proj, comp, hero, &v3_prop, 0.0).unwrap(), PropValue::Vec3([0.0, 0.6, 0.8]));
        let la = evaluate_expression("lookAt([0, 0, 0], [10, 0, 0])", &proj, comp, hero, &v3_prop, 0.0).unwrap();
        assert_eq!(la, PropValue::Vec3([0.0, 90.0, 0.0]));

        // Time conversions, comp(), marker, mask(), sourceRectAtTime()
        let txt_prop = Property::new(801, "T", "t", PropValue::Text(String::new()));
        assert_eq!(evaluate_expression("timeToTimecode(1.5, 30)", &proj, comp, hero, &txt_prop, 1.5).unwrap(), PropValue::Text("00:00:01:15".to_string()));
        assert_eq!(evaluate_expression("timeToFrames(1.5, 30)", &proj, comp, hero, op, 1.5).unwrap(), PropValue::Scalar(45.0));
        assert_eq!(evaluate_expression("framesToTime(45, 30)", &proj, comp, hero, op, 1.5).unwrap(), PropValue::Scalar(1.5));
        assert_eq!(evaluate_expression(r#"comp("Main").marker.key("Beat").time"#, &proj, comp, hero, op, 0.0).unwrap(), PropValue::Scalar(2.0));
        assert_eq!(evaluate_expression(r#"thisLayer.mask("Mask 1").maskOpacity"#, &proj, comp, hero, op, 0.0).unwrap(), PropValue::Scalar(100.0));
        assert_eq!(evaluate_expression("thisLayer.sourceRectAtTime(0).width", &proj, comp, hero, op, 0.0).unwrap(), PropValue::Scalar(400.0));

        // createPath
        let path_prop = Property::new(802, "Path", "path", PropValue::Path(crate::model::BezierPath::default()));
        let path_val = evaluate_expression("createPath([[0,0],[100,0],[100,100]], [], [], true)", &proj, comp, hero, &path_prop, 0.0).unwrap();
        assert_eq!(path_val.as_path().unwrap().vertices.len(), 3);
        assert!(path_val.as_path().unwrap().closed);
    }
}
