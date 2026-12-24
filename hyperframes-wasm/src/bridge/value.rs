//! Engine `PropValue` <-> the plain JSON used in `data-vfx`, `data-keyframes` and catalogs.

use rattlefx_engine::model::{BezierPath, PropValue};
use serde_json::{Value, json};

pub fn prop_to_json(value: &PropValue) -> Value {
    match value {
        PropValue::Scalar(v) => json!(v),
        PropValue::Vec2(v) => json!(v),
        PropValue::Vec3(v) => json!(v),
        PropValue::Color(v) => json!(v),
        PropValue::Bool(v) => json!(v),
        PropValue::Enum(v) => json!(v),
        PropValue::Text(v) => json!(v),
        PropValue::LayerRef(v) => json!(v),
        PropValue::Path(p) => serde_json::to_value(p).unwrap_or(Value::Null),
        PropValue::Custom(v) => v.clone(),
    }
}

/// Reads `json` as the same variant as `like`; `None` when the shapes do not match.
pub fn json_to_prop(json: &Value, like: &PropValue) -> Option<PropValue> {
    let nums = || -> Option<Vec<f64>> { json.as_array()?.iter().map(Value::as_f64).collect() };
    Some(match like {
        PropValue::Scalar(_) => PropValue::Scalar(json.as_f64()?),
        PropValue::Vec2(_) => PropValue::Vec2(nums()?.get(..2)?.try_into().ok()?),
        PropValue::Vec3(_) => PropValue::Vec3(nums()?.get(..3)?.try_into().ok()?),
        PropValue::Color(_) => match *nums()?.as_slice() {
            [r, g, b] => PropValue::Color([r, g, b, 1.0]),
            [r, g, b, a] => PropValue::Color([r, g, b, a]),
            _ => return None,
        },
        PropValue::Bool(_) => PropValue::Bool(json.as_bool()?),
        PropValue::Enum(_) => PropValue::Enum(i32::try_from(json.as_i64()?).ok()?),
        PropValue::Text(_) => PropValue::Text(json.as_str()?.to_owned()),
        PropValue::LayerRef(_) => PropValue::LayerRef(json.as_u64()),
        PropValue::Path(_) => PropValue::Path(serde_json::from_value::<BezierPath>(json.clone()).ok()?),
        PropValue::Custom(_) => PropValue::Custom(json.clone()),
    })
}
