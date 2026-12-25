#![forbid(unsafe_code)]
//! Native HyperFrames HTML/CSS/SVG/GSAP/VFX compiler and lossless bidirectional patcher over RattleFX.

pub mod anim;
pub mod api;
pub mod compiler;
pub mod css;
pub mod dom;
pub mod gsap;
pub mod js;
pub mod lint;
pub mod media;
pub mod parser;
pub mod patch;
pub mod frame_stream;
pub mod render;
pub mod vfx;

pub use api::*;
