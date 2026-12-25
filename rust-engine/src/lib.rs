//! RattleFX Motion Graphics & VFX Compositing Engine.
//!
//! Layers (strict bottom-up dependency order):
//! - `rt_core`: 1:1 transpiled Anthropic Rattle core crates (`crates/*.rt`)
//! - `model` & `io_policy`: Project, Comp, Layer, Property, Keyframe, ImageF32, AudioClip, IoPolicy
//! - `effects`: All 308 built-in 32-bit float HDR visual & audio effects + 84 animation presets
//! - `compositor`, `render3d`, `text`, `puppet`: 2D/3D compositing, ray-traced soft shadows, TrueType text animators, puppet mesh
//! - `expr`, `script`: Pure-Rust JS expression evaluator + ExtendScript & ScriptUI engine
//! - `export`, `lottie`, `aep`, `render_queue`: Pure-Rust codecs (NO FFmpeg), OpenEXR, Lottie, AEP/AEPX, Render Queue
//! - `showcase`, `session`, `commands`, `mcp`, `control`: Flagship showcases, StudioSession, 450+ undoable commands, MCP stdio server, authenticated loopback TCP control channel

#![forbid(unsafe_code)]

pub mod aep;
pub mod commands;
pub mod compositor;
pub mod control;
pub mod ecproj_v2;
pub mod effects;
pub mod export;
pub mod expr;
pub mod gpu;
pub mod io_policy;
pub mod lottie;
pub mod mcp;
pub mod profile;
pub mod model;
pub mod puppet;
pub mod render3d;
pub mod render_queue;
pub mod rt_core;
pub mod script;
pub mod session;
pub mod showcase;
pub mod text;
