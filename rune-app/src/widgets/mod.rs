//! Reusable interactive VFX & motion graphics widgets:
//! - `graph_editor`: Value & Speed Graph Editor with Bezier tangent handles and easing toolbar
//! - `curve`: Cubic spline RGB/channel Curves editor
//! - `histogram`: 64-bin RGB + Luma live histogram
//! - `levels`: 3-handle Input + Output Levels editor with live histogram backdrop
//! - `gradient`: Multi-stop color Gradient ramp editor
//! - `params`: Generic Effect Parameter editor supporting all `EffectParamKind` types.

pub mod curve;
pub mod gradient;
pub mod graph_editor;
pub mod histogram;
pub mod levels;
pub mod params;
