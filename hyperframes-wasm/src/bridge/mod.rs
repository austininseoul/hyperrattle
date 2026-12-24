//! HyperFrames HTML compiler and lossless patcher behind the frozen `hyperframes_bridge::api`
//! types. The bridge crate's own `parse_html` / `apply_patch_to_html` are still scaffolding
//! (no elements, no edits), so the working implementation lives here under the same signatures.
//!
//! # Dialect
//! Composition root: the first element with `data-composition-id`, plus `data-width`,
//! `data-height`, `data-duration`, `data-fps`; background from its inline/`<style>` CSS.
//! Every element child of the root is one layer (`<script>`/`<style>`/`<link>` skipped).
//!
//! Layer attributes:
//! - `id`, `data-hf-id`, `data-name` (display name), `data-kind` (forces an `HfElementKind`)
//! - `data-start`, `data-duration` (seconds), `data-track-index`, `data-media-start`,
//!   `data-playback-rate`, `data-volume`
//! - inline CSS (wins) and `<style>` `#id`/`.class`/tag rules: `left top width height` px or %,
//!   `transform: translate() rotate() scale()`, `opacity`, `color`, `background`,
//!   `font-*`, `text-align`, `border-radius`, `border`, `box-shadow`, `mix-blend-mode`, `z-index`
//! - `data-vfx` JSON array of `HfEffectSpec`
//! - `data-keyframes` JSON array of `HfKeyframeSpec`; `time` is COMPOSITION seconds.
//!   Properties: `x y` (absolute left/top px), `z`, `scale scale_x scale_y` (1 = 100%),
//!   `rotation rotation_x rotation_y` (deg), `opacity` (0..1), `vfx.<effect_index>.<param>`.
//!   `easing` shapes the segment LEAVING the key: `linear`, `hold`, `ease` (Easy Ease), `easeIn`,
//!   `easeOut`, `cubic-bezier(x1,y1,x2,y2)`.
//! - `data-expressions` JSON object: `position scale rotation opacity` -> JS (engine units)
//! - `data-mask-path` (SVG path in layer-local px), `data-mask-mode`, `data-track-matte`
//!   (`alpha`, `alpha-inverted`, `luma`, `luma-inverted`; matte = the layer directly above)
//! - `data-3d`, `data-pos-z`, `data-rot-x|y|z`, `data-casts-shadows`, `data-accepts-shadows`
//! - camera: `data-zoom`; light: `data-light-type` (`parallel spot point ambient`),
//!   `data-intensity`, `data-light-color`, `data-cone-angle`, `data-shadow-darkness`,
//!   `data-shadow-diffusion`; both use `left`/`top`/`data-pos-z` as position
//! - `data-hidden`, `data-solo`, `data-locked`, `data-label` (0..=16), `data-anchor-x|y`
//!   (0..1 of the box, default .5)
//!
//! Every `data-*` attribute is mirrored verbatim in `HfElementStyle::css_raw` under its full
//! attribute name, and `HtmlPatchOp::SetStyle` whose `property` starts with `data-` edits that
//! attribute (empty `value` removes it, for CSS properties too).
//!
//! `HtmlPatchOp::AddElement` appends to the root (in front). A snippet whose root element carries
//! `data-insert-after="<element id>"` goes directly after that element instead; the attribute is
//! dropped from the document.
//!
//! Inline GSAP (`tl.to/from/fromTo/set("#id", {...}, position)` with literal arguments) is read
//! into `keyframes`; `data-keyframes` replaces GSAP keys for the same property.
//! Stacking: `z-index`, then DOM order; later is in front.

pub mod compile;
pub(super) mod css;
mod content;
mod dom;
mod easing;
mod gsap;
pub mod parse;
pub mod patch;
pub mod sync;
pub mod value;

pub use compile::{Assets, Compiled, compile_document};
pub use hyperframes_bridge::api::*;
pub use parse::{lint_html, parse_html};
pub use patch::apply_patch_to_html;
