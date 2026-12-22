//! RattleFX 2D/3D Compositor: all 38 HDR float blend modes, Bezier masks & track mattes,
//! all 9 layer styles with Global Light, all 19 vector shape items, and the full composition pipeline.

#![forbid(unsafe_code)]

pub mod blend38;
pub mod masks;
pub mod pipeline;
pub mod shapes;
pub mod styles;

pub use blend38::{blend_pixel_f32, composite_image_blend, luma_rgb};
pub use masks::{
    apply_masks_to_image, apply_track_matte, evaluate_layer_masks, expand_mask_buffer,
    flatten_bezier_path, gaussian_blur_mask, rasterize_polygons_ssaa,
};
pub use pipeline::{EffectRunner, ExprEvalFn, RenderOptions, render_comp_frame};
pub use shapes::{Mat2D, render_shape_layer};
pub use styles::{apply_layer_styles, eval_gradient_stops};
