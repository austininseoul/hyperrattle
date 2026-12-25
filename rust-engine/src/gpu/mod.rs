//! Optional `wgpu` GPU compute backend for RattleFX hot compositor & effect stages.
//!
//! When compiled with the default `gpu` feature:
//! - `RenderBackend::Auto` automatically uses the GPU when a **hardware** Vulkan/Metal/DX12
//!   adapter is detected, and stays on the rayon CPU backend when only a software/CPU adapter
//!   (such as Mesa lavapipe on headless cloud VMs) is present.
//! - `RenderBackend::Gpu` (or `RATTLEFX_BACKEND=gpu`) forces execution through the WGSL compute
//!   pipelines on any available adapter (hardware or software Vulkan), falling back to CPU only
//!   if no adapter exists.
//! - `RenderBackend::Cpu` (or `RATTLEFX_BACKEND=cpu`) forces pure CPU execution.

#![forbid(unsafe_code)]

#[cfg(feature = "gpu")]
mod engine;
#[cfg(feature = "gpu")]
pub mod shaders;

use std::cell::Cell;
#[cfg(feature = "gpu")]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

use crate::model::kernels::Edge;
use crate::model::{BlendMode, ImageF32};

/// Compute execution backend selector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RenderBackend {
    /// Use GPU when a hardware GPU adapter is available; otherwise CPU.
    #[default]
    Auto,
    /// Force GPU compute shaders (falls back to CPU only if no adapter exists).
    Gpu,
    /// Force CPU execution.
    Cpu,
}

impl RenderBackend {
    pub fn from_str_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "gpu" | "wgpu" | "vulkan" | "metal" | "dx12" => Some(Self::Gpu),
            "cpu" => Some(Self::Cpu),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Gpu => "gpu",
            Self::Cpu => "cpu",
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            Self::Auto => 0,
            Self::Gpu => 1,
            Self::Cpu => 2,
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Gpu,
            2 => Self::Cpu,
            _ => Self::Auto,
        }
    }
}

/// Information about the active `wgpu` adapter (if compiled with `gpu` and an adapter exists).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GpuAdapterInfo {
    pub name: String,
    pub backend: String,
    pub device_type: String,
    pub is_hardware: bool,
}

/// Parameters for the fused GPU Glow pipeline.
#[derive(Clone, Copy, Debug)]
pub struct GpuGlowParams {
    pub based_on: i32,
    pub color_mode: i32,
    pub comp_orig: i32,
    pub op: i32,
    pub thresh: f32,
    pub intensity: f32,
    pub col_a: [f32; 4],
    pub col_b: [f32; 4],
}

static GLOBAL_BACKEND: AtomicU8 = AtomicU8::new(255);

thread_local! {
    static THREAD_BACKEND: Cell<Option<RenderBackend>> = const { Cell::new(None) };
}

fn init_global_backend() -> RenderBackend {
    let raw = GLOBAL_BACKEND.load(Ordering::Relaxed);
    if raw != 255 {
        return RenderBackend::from_u8(raw);
    }
    let parsed = std::env::var("RATTLEFX_BACKEND")
        .ok()
        .and_then(|s| RenderBackend::from_str_name(&s))
        .unwrap_or(RenderBackend::Auto);
    GLOBAL_BACKEND.store(parsed.to_u8(), Ordering::Relaxed);
    parsed
}

/// Sets the process-wide default compute backend (`Auto`, `Gpu`, or `Cpu`).
pub fn set_preferred_backend(backend: RenderBackend) {
    GLOBAL_BACKEND.store(backend.to_u8(), Ordering::Relaxed);
}

/// Returns the effective compute backend for the calling thread.
pub fn active_backend() -> RenderBackend {
    THREAD_BACKEND.with(|c| c.get()).unwrap_or_else(init_global_backend)
}

/// Runs `f` with a thread-local compute backend override (restored automatically on exit/panic).
pub fn with_backend<R>(backend: RenderBackend, f: impl FnOnce() -> R) -> R {
    struct Reset(Option<RenderBackend>);
    impl Drop for Reset {
        fn drop(&mut self) {
            THREAD_BACKEND.with(|c| c.set(self.0));
        }
    }
    let prev = THREAD_BACKEND.with(|c| c.replace(Some(backend)));
    let _guard = Reset(prev);
    f()
}

#[cfg(feature = "gpu")]
static ENGINE: OnceLock<Option<engine::GpuEngine>> = OnceLock::new();

#[cfg(feature = "gpu")]
fn get_engine() -> Option<&'static engine::GpuEngine> {
    ENGINE.get_or_init(engine::GpuEngine::init).as_ref()
}

/// Returns information about the detected `wgpu` adapter, if available.
pub fn adapter_info() -> Option<GpuAdapterInfo> {
    #[cfg(feature = "gpu")]
    {
        get_engine().map(|e| e.info().clone())
    }
    #[cfg(not(feature = "gpu"))]
    {
        None
    }
}

/// Returns `true` if GPU compute should be dispatched for a workload of `pixels` pixels.
pub fn should_dispatch_gpu(pixels: usize) -> bool {
    #[cfg(feature = "gpu")]
    {
        match active_backend() {
            RenderBackend::Cpu => false,
            RenderBackend::Gpu => get_engine().is_some(),
            RenderBackend::Auto => {
                // Only dispatch automatically on a real hardware GPU and above a small pixel floor
                // where GPU throughput outweighs upload/readback overhead.
                if pixels < 65_536 {
                    return false;
                }
                #[cfg(target_os = "linux")]
                {
                    static HAS_DRM_RENDER: OnceLock<bool> = OnceLock::new();
                    let has_hw = *HAS_DRM_RENDER.get_or_init(|| {
                        std::fs::read_dir("/dev/dri")
                            .ok()
                            .map(|rd| {
                                rd.filter_map(Result::ok).any(|e| {
                                    e.file_name().to_str().is_some_and(|n| n.starts_with("renderD"))
                                })
                            })
                            .unwrap_or(false)
                    });
                    if !has_hw {
                        return false;
                    }
                }
                get_engine().is_some_and(|e| e.info().is_hardware)
            }
        }
    }
    #[cfg(not(feature = "gpu"))]
    {
        let _ = pixels;
        false
    }
}

/// Attempts GPU separable convolution over ROI `[x0, y0, x1, y1)`. Returns `None` to fall back to CPU.
#[allow(clippy::too_many_arguments)]
pub fn try_convolve_separable(
    src: &[f32],
    w: usize,
    h: usize,
    ch: usize,
    kx: Option<&[f32]>,
    ky: Option<&[f32]>,
    edge: Edge,
    roi: [usize; 4],
) -> Option<Vec<f32>> {
    let cw = roi[2].saturating_sub(roi[0]);
    let ch_rows = roi[3].saturating_sub(roi[1]);
    if !should_dispatch_gpu(cw * ch_rows) {
        return None;
    }
    #[cfg(feature = "gpu")]
    {
        get_engine()?.convolve_separable(src, w, h, ch, kx, ky, edge, roi)
    }
    #[cfg(not(feature = "gpu"))]
    {
        let _ = (src, w, h, ch, kx, ky, edge);
        None
    }
}

/// Attempts fused 6-pass GPU Glow (1 upload + 1 readback). Returns `None` to fall back to CPU.
pub fn try_glow(
    input: &ImageF32,
    params: GpuGlowParams,
    k1: &[f32],
    k2: &[f32],
    roi1: [usize; 4],
    roi2: [usize; 4],
) -> Option<ImageF32> {
    if !should_dispatch_gpu(input.width as usize * input.height as usize) {
        return None;
    }
    #[cfg(feature = "gpu")]
    {
        get_engine()?.glow(input, params, k1, k2, roi1, roi2)
    }
    #[cfg(not(feature = "gpu"))]
    {
        let _ = (params, k1, k2, roi1, roi2);
        None
    }
}

/// Attempts GPU CC Light Burst / CC Light Rays. Returns `None` to fall back to CPU.
pub fn try_light_burst(
    input: &ImageF32,
    center: [f32; 2],
    taps: &[(f32, f32)],
    inv: f32,
    bounds: Option<[f32; 4]>,
) -> Option<ImageF32> {
    if !should_dispatch_gpu(input.width as usize * input.height as usize) {
        return None;
    }
    #[cfg(feature = "gpu")]
    {
        get_engine()?.light_burst(input, center, taps, inv, bounds)
    }
    #[cfg(not(feature = "gpu"))]
    {
        let _ = (center, taps, inv, bounds);
        None
    }
}

/// Attempts GPU Gradient Ramp. Returns `None` to fall back to CPU.
#[allow(clippy::too_many_arguments)]
pub fn try_gradient_ramp(
    input: &ImageF32,
    p0: [f32; 2],
    p1: [f32; 2],
    c0: [f32; 4],
    c1: [f32; 4],
    shape: i32,
    scatter: f32,
    blend: f32,
) -> Option<ImageF32> {
    if !should_dispatch_gpu(input.width as usize * input.height as usize) {
        return None;
    }
    #[cfg(feature = "gpu")]
    {
        get_engine()?.gradient_ramp(input, p0, p1, c0, c1, shape, scatter, blend)
    }
    #[cfg(not(feature = "gpu"))]
    {
        let _ = (p0, p1, c0, c1, shape, scatter, blend);
        None
    }
}

/// Attempts GPU 38-mode layer blend compositing. Returns `true` if handled on GPU.
pub fn try_composite_blend(
    dst: &mut ImageF32,
    src: &ImageF32,
    mode: BlendMode,
    opacity: f32,
    frame_seed: u32,
) -> bool {
    let w = dst.width.min(src.width) as usize;
    let h = dst.height.min(src.height) as usize;
    if !should_dispatch_gpu(w * h) {
        return false;
    }
    #[cfg(feature = "gpu")]
    {
        get_engine().is_some_and(|e| e.composite_blend(dst, src, mode, opacity, frame_seed))
    }
    #[cfg(not(feature = "gpu"))]
    {
        let _ = (mode, opacity, frame_seed);
        false
    }
}

/// Attempts GPU 2D affine warp. Returns `None` to fall back to CPU.
pub fn try_warp_2d(
    src: &ImageF32,
    out_w: u32,
    out_h: u32,
    inv_mat: [f32; 6],
    bbox: [u32; 4],
    quality_best: bool,
) -> Option<ImageF32> {
    let bw = bbox[2].saturating_sub(bbox[0]) as usize;
    let bh = bbox[3].saturating_sub(bbox[1]) as usize;
    if !should_dispatch_gpu(bw * bh) {
        return None;
    }
    #[cfg(feature = "gpu")]
    {
        get_engine()?.warp_2d(src, out_w, out_h, inv_mat, bbox, quality_best)
    }
    #[cfg(not(feature = "gpu"))]
    {
        let _ = (src, out_w, out_h, inv_mat, bbox, quality_best);
        None
    }
}
