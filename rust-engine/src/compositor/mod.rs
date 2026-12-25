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
    apply_masks_to_image, apply_masks_to_image_scaled, apply_track_matte, evaluate_layer_masks,
    evaluate_layer_masks_scaled, expand_mask_buffer, flatten_bezier_path, gaussian_blur_mask,
    rasterize_polygons_ssaa, rasterize_polygons_ssaa_roi,
};
pub use pipeline::{BatchRenderPlan, EffectRunner, ExprEvalFn, RenderOptions, StaticMaskCache, StaticSourceCache, build_batch_render_plan, render_comp_frame, frame_state_fingerprint, render_comp_frame_to_yuv_with_plan, render_comp_frame_with_plan, render_comp_frames_batch};
pub use shapes::{Mat2D, render_shape_layer, render_shape_layer_scaled, render_shape_layer_tight};
pub use styles::{apply_layer_styles, apply_layer_styles_scaled, eval_gradient_stops};
pub use crate::gpu::RenderBackend;
pub use crate::model::kernels::RenderQuality;
