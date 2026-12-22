//! Text engine: TrueType/OpenType font loading (`fontdue`) with procedural ASCII fallback,
//! Point & Paragraph typography layout, full Text Animator evaluation, stroke/fill rendering,
//! and `sourceRectAtTime`.

#![forbid(unsafe_code)]

pub mod animator;
pub mod font;

pub use animator::{SourceRect, render_text_layer, render_text_layer_auto, source_rect_at_time};
pub use font::{FontLibrary, GlyphBitmap, global_font_library};
