//! Where each element's box really lands at a given time, as the compositor draws it.

use std::collections::BTreeMap;

use hyperframes_bridge::api::CompositionDocument;
use serde::Serialize;

use crate::bridge::Compiled;

/// Mirrors `LayerGeometry` in `web-studio/src/core/types.ts`.
#[derive(Debug, Clone, Serialize)]
pub struct LayerGeometry {
    pub quad: [[f64; 2]; 4],
    pub anchor: [f64; 2],
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub rotation: f64,
    pub opacity: f64,
    pub visible: bool,
}

/// Keyed by element id.
pub fn layer_geometry(_doc: &CompositionDocument, _compiled: &Compiled, _time: f64) -> BTreeMap<String, LayerGeometry> {
    BTreeMap::new()
}
