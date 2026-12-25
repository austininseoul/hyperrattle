//! `wgpu` compute device, compiled WGSL pipelines, slot-pooled buffers with BindGroup caching,
//! and decoupled staging readback.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};

use bytemuck::{Pod, Zeroable};

use crate::model::kernels::Edge;
use crate::model::{BlendMode, ImageF32};

use super::shaders::{
    BLEND38_WGSL, CONVOLVE_H_WGSL, CONVOLVE_V_WGSL, GLOW_BRIGHT_WGSL, GLOW_COMPOSITE_WGSL, GRADIENT_RAMP_WGSL, LIGHT_BURST_WGSL, WARP_2D_WGSL,
};
use super::{GpuAdapterInfo, GpuGlowParams};

static GPU_BG_CREATES: AtomicU64 = AtomicU64::new(0);
static GPU_BG_HITS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn bind_group_stats() -> (u64, u64) {
    (GPU_BG_CREATES.load(Ordering::Relaxed), GPU_BG_HITS.load(Ordering::Relaxed))
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ConvParams {
    w: u32,
    h: u32,
    ch: u32,
    radius: u32,
    edge_clamp: u32,
    x0: u32,
    y0: u32,
    cw: u32,
    ch_rows: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlowUniform {
    w: u32,
    h: u32,
    based_on: i32,
    color_mode: i32,
    comp_orig: i32,
    op: i32,
    thresh: f32,
    intensity: f32,
    col_a: [f32; 4],
    col_b: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LightBurstUniform {
    w: u32,
    h: u32,
    tap_count: u32,
    has_bounds: u32,
    cx: f32,
    cy: f32,
    inv: f32,
    _pad0: f32,
    bb: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RampUniform {
    w: u32,
    h: u32,
    shape: i32,
    _pad0: u32,
    p0: [f32; 2],
    v: [f32; 2],
    len2: f32,
    len: f32,
    scatter: f32,
    blend: f32,
    c0: [f32; 4],
    c1: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BlendUniform {
    w: u32,
    h: u32,
    dst_w: u32,
    src_w: u32,
    mode: u32,
    seed_mix: u32,
    opacity: f32,
    _pad0: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct WarpUniform {
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
    ia: f32,
    ib: f32,
    ic: f32,
    id: f32,
    itx: f32,
    ity: f32,
    quality_best: u32,
    _pad0: u32,
}

/// Computes a pooled buffer capacity in bytes satisfying `min_bytes <= cap <= max_size`
/// aligned to `align.max(4)` without exceeding non-power-of-two adapter limits.
pub(crate) fn compute_pooled_buffer_size(min_bytes: u64, max_size: u64, align: u64) -> Option<u64> {
    let align = align.max(4);
    let max_aligned = max_size - (max_size % align);
    if max_aligned < align {
        return None;
    }
    let floor = 16u64.min(max_aligned);
    let needed = min_bytes.max(floor).checked_next_multiple_of(align)?;
    if needed > max_aligned {
        return None;
    }
    let pow2 = needed.checked_next_power_of_two().unwrap_or(max_aligned);
    Some(pow2.min(max_aligned))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum BindGroupSlot {
    ConvH,
    ConvV,
    GlowBright,
    GlowH1,
    GlowV1,
    GlowH2,
    GlowV2,
    GlowComp,
    LightBurst,
    GradientRamp,
    Blend38,
    Warp2d,
}

struct PooledBuffer {
    cap: u64,
    generation: u64,
    buffer: wgpu::Buffer,
}

struct BufferPool {
    next_gen: u64,
    buffers: HashMap<&'static str, PooledBuffer>,
    bind_groups: HashMap<BindGroupSlot, ([u64; 5], wgpu::BindGroup)>,
}

impl BufferPool {
    fn new() -> Self {
        Self { next_gen: 1, buffers: HashMap::new(), bind_groups: HashMap::new() }
    }

    fn ensure(
        &mut self,
        device: &wgpu::Device,
        key: &'static str,
        min_bytes: u64,
        max_size: u64,
        align: u64,
        usage: wgpu::BufferUsages,
    ) -> Option<u64> {
        let align = align.max(4);
        let max_aligned = max_size - (max_size % align);
        let cap = compute_pooled_buffer_size(min_bytes, max_size, align)?;
        let floor = 16u64.min(max_aligned);
        let needed = min_bytes.max(floor).checked_next_multiple_of(align)?;
        if let Some(entry) = self.buffers.get(key)
            && entry.cap >= needed
            && entry.cap <= max_aligned
        {
            return Some(entry.generation);
        }
        let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some(key), size: cap, usage, mapped_at_creation: false });
        let generation = self.next_gen;
        self.next_gen += 1;
        self.buffers.insert(key, PooledBuffer { cap, generation, buffer });
        Some(generation)
    }

    fn buffer(&self, key: &'static str) -> &wgpu::Buffer {
        &self.buffers[key].buffer
    }

    fn ensure_bind_group(
        &mut self,
        device: &wgpu::Device,
        slot: BindGroupSlot,
        label: &'static str,
        pipeline: &wgpu::ComputePipeline,
        keys: &[&'static str],
    ) {
        debug_assert!(keys.len() <= 5);
        let mut gens = [0u64; 5];
        for (i, key) in keys.iter().enumerate() {
            gens[i] = self.buffers[key].generation;
        }
        if let Some((cached_gens, _)) = self.bind_groups.get(&slot)
            && *cached_gens == gens
        {
            GPU_BG_HITS.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let entries: Vec<wgpu::BindGroupEntry<'_>> = keys
            .iter()
            .enumerate()
            .map(|(i, key)| wgpu::BindGroupEntry { binding: i as u32, resource: self.buffers[key].buffer.as_entire_binding() })
            .collect();
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        self.bind_groups.insert(slot, (gens, bg));
        GPU_BG_CREATES.fetch_add(1, Ordering::Relaxed);
    }

    fn bind_group(&self, slot: BindGroupSlot) -> &wgpu::BindGroup {
        &self.bind_groups[&slot].1
    }
}

struct PooledStaging {
    cap: u64,
    buffer: wgpu::Buffer,
}

struct StagingCheckout<'a> {
    engine: &'a GpuEngine,
    staging: Option<PooledStaging>,
    clean: bool,
}

impl StagingCheckout<'_> {
    fn buffer(&self) -> Option<&wgpu::Buffer> {
        self.staging.as_ref().map(|s| &s.buffer)
    }

    fn unmap_and_mark_clean(&mut self) {
        if let Some(ref stg) = self.staging {
            stg.buffer.unmap();
            self.clean = true;
        }
    }
}

impl Drop for StagingCheckout<'_> {
    fn drop(&mut self) {
        let Some(buf) = self.staging.take() else {
            return;
        };
        if !self.clean {
            // Drop instead of recycling unless unmap() completed cleanly;
            // pending map_async, error returns, or panics must never re-enter the pool.
            return;
        }
        let max_cached = self.engine.slots.len() * 2;
        if let Ok(mut pool) = self.engine.staging_pool.lock() {
            if pool.len() < max_cached {
                pool.push(buf);
            } else if let Some((min_idx, min_buf)) = pool.iter().enumerate().min_by_key(|(_, b)| b.cap)
                && buf.cap > min_buf.cap
            {
                pool[min_idx] = buf;
            }
        }
    }
}

pub(crate) struct GpuEngine {
    device: wgpu::Device,
    queue: wgpu::Queue,
    info: GpuAdapterInfo,
    max_binding_size: u64,
    max_uniform_binding_size: u64,
    convolve_h: wgpu::ComputePipeline,
    convolve_v: wgpu::ComputePipeline,
    glow_bright: wgpu::ComputePipeline,
    glow_composite: wgpu::ComputePipeline,
    light_burst: wgpu::ComputePipeline,
    gradient_ramp: wgpu::ComputePipeline,
    blend38: wgpu::ComputePipeline,
    warp_2d: wgpu::ComputePipeline,
    slots: Vec<Mutex<BufferPool>>,
    next_wait_slot: AtomicUsize,
    staging_pool: Mutex<Vec<PooledStaging>>,
}

fn compile_pipeline(device: &wgpu::Device, label: &str, wgsl: &str) -> wgpu::ComputePipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(wgsl.into()) });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    })
}

fn blend_mode_code(mode: BlendMode) -> u32 {
    match mode {
        BlendMode::Normal => 0,
        BlendMode::Dissolve => 1,
        BlendMode::DancingDissolve => 2,
        BlendMode::Darken => 3,
        BlendMode::Multiply => 4,
        BlendMode::ColorBurn => 5,
        BlendMode::ClassicColorBurn => 6,
        BlendMode::LinearBurn => 7,
        BlendMode::DarkerColor => 8,
        BlendMode::Add => 9,
        BlendMode::Lighten => 10,
        BlendMode::Screen => 11,
        BlendMode::ColorDodge => 12,
        BlendMode::ClassicColorDodge => 13,
        BlendMode::LinearDodge => 14,
        BlendMode::LighterColor => 15,
        BlendMode::Overlay => 16,
        BlendMode::SoftLight => 17,
        BlendMode::HardLight => 18,
        BlendMode::LinearLight => 19,
        BlendMode::VividLight => 20,
        BlendMode::PinLight => 21,
        BlendMode::HardMix => 22,
        BlendMode::Difference => 23,
        BlendMode::ClassicDifference => 24,
        BlendMode::Exclusion => 25,
        BlendMode::Subtract => 26,
        BlendMode::Divide => 27,
        BlendMode::Hue => 28,
        BlendMode::Saturation => 29,
        BlendMode::Color => 30,
        BlendMode::Luminosity => 31,
        BlendMode::StencilAlpha => 32,
        BlendMode::StencilLuma => 33,
        BlendMode::SilhouetteAlpha => 34,
        BlendMode::SilhouetteLuma => 35,
        BlendMode::AlphaAdd => 36,
        BlendMode::LuminescentPremul => 37,
    }
}

impl GpuEngine {
    pub(crate) fn init() -> Option<Self> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor { backends: wgpu::Backends::PRIMARY, ..Default::default() });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .or_else(|| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: true,
            }))
        })?;

        let raw_info = adapter.get_info();
        let is_hardware =
            matches!(raw_info.device_type, wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu | wgpu::DeviceType::VirtualGpu);
        let info = GpuAdapterInfo {
            name: raw_info.name.clone(),
            backend: format!("{:?}", raw_info.backend),
            device_type: format!("{:?}", raw_info.device_type),
            is_hardware,
        };

        let adapter_limits = adapter.limits();
        let mut req_limits = wgpu::Limits::downlevel_defaults();
        req_limits.max_storage_buffer_binding_size = adapter_limits.max_storage_buffer_binding_size;
        req_limits.max_buffer_size = adapter_limits.max_buffer_size;
        req_limits.max_compute_workgroup_size_x = adapter_limits.max_compute_workgroup_size_x;
        req_limits.max_compute_workgroup_size_y = adapter_limits.max_compute_workgroup_size_y;
        req_limits.max_compute_invocations_per_workgroup = adapter_limits.max_compute_invocations_per_workgroup;
        req_limits.max_compute_workgroups_per_dimension = adapter_limits.max_compute_workgroups_per_dimension;

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("rattlefx-gpu-compute"),
                required_features: wgpu::Features::empty(),
                required_limits: req_limits.clone(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .ok()?;

        let max_binding_size = (req_limits.max_storage_buffer_binding_size as u64).min(req_limits.max_buffer_size);
        let max_uniform_binding_size = (req_limits.max_uniform_buffer_binding_size as u64).min(req_limits.max_buffer_size);
        let convolve_h = compile_pipeline(&device, "rattlefx-convolve-h", CONVOLVE_H_WGSL);
        let convolve_v = compile_pipeline(&device, "rattlefx-convolve-v", CONVOLVE_V_WGSL);
        let glow_bright = compile_pipeline(&device, "rattlefx-glow-bright", GLOW_BRIGHT_WGSL);
        let glow_composite = compile_pipeline(&device, "rattlefx-glow-composite", GLOW_COMPOSITE_WGSL);
        let light_burst = compile_pipeline(&device, "rattlefx-light-burst", LIGHT_BURST_WGSL);
        let gradient_ramp = compile_pipeline(&device, "rattlefx-gradient-ramp", GRADIENT_RAMP_WGSL);
        let blend38 = compile_pipeline(&device, "rattlefx-blend38", BLEND38_WGSL);
        let warp_2d = compile_pipeline(&device, "rattlefx-warp-2d", WARP_2D_WGSL);

        let slot_count = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8));
        let slots = (0..slot_count).map(|_| Mutex::new(BufferPool::new())).collect();

        Some(Self {
            device,
            queue,
            info,
            max_binding_size,
            max_uniform_binding_size,
            convolve_h,
            convolve_v,
            glow_bright,
            glow_composite,
            light_burst,
            gradient_ramp,
            blend38,
            warp_2d,
            slots,
            next_wait_slot: AtomicUsize::new(0),
            staging_pool: Mutex::new(Vec::new()),
        })
    }

    pub(crate) fn info(&self) -> &GpuAdapterInfo {
        &self.info
    }

    pub(crate) fn max_binding_size(&self) -> u64 {
        self.max_binding_size
    }

    fn acquire_slot(&self) -> Option<MutexGuard<'_, BufferPool>> {
        for slot in &self.slots {
            match slot.try_lock() {
                Ok(guard) => return Some(guard),
                Err(TryLockError::WouldBlock | TryLockError::Poisoned(_)) => continue,
            }
        }
        let start = self.next_wait_slot.fetch_add(1, Ordering::Relaxed) % self.slots.len();
        for offset in 0..self.slots.len() {
            let idx = (start + offset) % self.slots.len();
            if let Ok(guard) = self.slots[idx].lock() {
                return Some(guard);
            }
        }
        None
    }

    fn checkout_staging(&self, min_bytes: u64) -> Option<StagingCheckout<'_>> {
        let cap = compute_pooled_buffer_size(min_bytes, self.max_binding_size, 4)?;
        let max_aligned = self.max_binding_size - (self.max_binding_size % 4);
        let floor = 16u64.min(max_aligned);
        let needed = min_bytes.max(floor).checked_next_multiple_of(4)?;
        if let Ok(mut pool) = self.staging_pool.lock()
            && let Some((idx, _)) = pool.iter().enumerate().filter(|(_, b)| b.cap >= needed && b.cap <= max_aligned).min_by_key(|(_, b)| b.cap)
        {
            let staging = pool.swap_remove(idx);
            return Some(StagingCheckout { engine: self, staging: Some(staging), clean: false });
        }
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rattlefx-staging"),
            size: cap,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Some(StagingCheckout { engine: self, staging: Some(PooledStaging { cap, buffer }), clean: false })
    }

    fn readback_f32(&self, mut staging: StagingCheckout<'_>, count: usize, submission: wgpu::SubmissionIndex) -> Option<Vec<f32>> {
        let byte_len = (count as u64).checked_mul(std::mem::size_of::<f32>() as u64)?;
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let slice = staging.buffer()?.slice(..byte_len);
            slice.map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
        }
        self.device.poll(wgpu::Maintain::WaitForSubmissionIndex(submission));
        let map_res = match rx.try_recv() {
            Ok(res) => res,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.device.poll(wgpu::Maintain::Wait);
                rx.recv().ok()?
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => return None,
        };
        map_res.ok()?;
        let out = {
            let slice = staging.buffer()?.slice(..byte_len);
            let view = slice.get_mapped_range();
            let floats: &[f32] = bytemuck::cast_slice(&view);
            floats.to_vec()
        };
        staging.unmap_and_mark_clean();
        Some(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn convolve_separable(
        &self,
        src: &[f32],
        w: usize,
        h: usize,
        ch: usize,
        kx: Option<&[f32]>,
        ky: Option<&[f32]>,
        edge: Edge,
        roi: [usize; 4],
    ) -> Option<Vec<f32>> {
        let total = w.checked_mul(h)?.checked_mul(ch)?;
        let total_bytes = (total as u64).checked_mul(4)?;
        if total == 0 || total_bytes > self.max_binding_size {
            return None;
        }
        let [x0, y0, x1, y1] = roi;
        let cw = x1.saturating_sub(x0);
        let ch_rows = y1.saturating_sub(y0);
        if cw == 0 || ch_rows == 0 {
            return Some(vec![0.0_f32; total]);
        }
        let tmp_bytes = (cw.checked_mul(ch_rows)?.checked_mul(ch)? as u64).checked_mul(4)?;
        if tmp_bytes > self.max_binding_size {
            return None;
        }

        let id_k = [1.0_f32];
        let kx_s = kx.unwrap_or(&id_k);
        let ky_s = ky.unwrap_or(&id_k);
        let rx = (kx_s.len() / 2) as u32;
        let ry = (ky_s.len() / 2) as u32;
        let edge_clamp = if edge == Edge::Clamp { 1 } else { 0 };

        let h_params = ConvParams {
            w: w as u32,
            h: h as u32,
            ch: ch as u32,
            radius: rx,
            edge_clamp,
            x0: x0 as u32,
            y0: y0 as u32,
            cw: cw as u32,
            ch_rows: ch_rows as u32,
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
        };
        let v_params = ConvParams { radius: ry, ..h_params };

        let staging = self.checkout_staging(total_bytes)?;
        let submission = {
            let mut pool = self.acquire_slot()?;
            let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
            let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;

            pool.ensure(&self.device, "conv_src", total_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "conv_tmp", tmp_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "conv_dst", total_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "conv_kx", (kx_s.len() * 4) as u64, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "conv_ky", (ky_s.len() * 4) as u64, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "conv_uh", std::mem::size_of::<ConvParams>() as u64, self.max_uniform_binding_size, 16, uni)?;
            pool.ensure(&self.device, "conv_uv", std::mem::size_of::<ConvParams>() as u64, self.max_uniform_binding_size, 16, uni)?;

            pool.ensure_bind_group(
                &self.device,
                BindGroupSlot::ConvH,
                "conv-h-bg",
                &self.convolve_h,
                &["conv_uh", "conv_src", "conv_kx", "conv_tmp"],
            );
            pool.ensure_bind_group(
                &self.device,
                BindGroupSlot::ConvV,
                "conv-v-bg",
                &self.convolve_v,
                &["conv_uv", "conv_tmp", "conv_ky", "conv_dst"],
            );

            self.queue.write_buffer(pool.buffer("conv_src"), 0, bytemuck::cast_slice(&src[..total]));
            self.queue.write_buffer(pool.buffer("conv_kx"), 0, bytemuck::cast_slice(kx_s));
            self.queue.write_buffer(pool.buffer("conv_ky"), 0, bytemuck::cast_slice(ky_s));
            self.queue.write_buffer(pool.buffer("conv_uh"), 0, bytemuck::bytes_of(&h_params));
            self.queue.write_buffer(pool.buffer("conv_uv"), 0, bytemuck::bytes_of(&v_params));

            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rattlefx-conv-encoder") });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("conv-h"), timestamp_writes: None });
                pass.set_pipeline(&self.convolve_h);
                pass.set_bind_group(0, pool.bind_group(BindGroupSlot::ConvH), &[]);
                pass.dispatch_workgroups((cw as u32).div_ceil(16), (ch_rows as u32).div_ceil(16), 1);
            }
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("conv-v"), timestamp_writes: None });
                pass.set_pipeline(&self.convolve_v);
                pass.set_bind_group(0, pool.bind_group(BindGroupSlot::ConvV), &[]);
                pass.dispatch_workgroups((w as u32).div_ceil(16), (h as u32).div_ceil(16), 1);
            }
            encoder.copy_buffer_to_buffer(pool.buffer("conv_dst"), 0, staging.buffer()?, 0, total_bytes);
            self.queue.submit(Some(encoder.finish()))
        };

        self.readback_f32(staging, total, submission)
    }

    /// Fused 6-dispatch GPU Glow: upload once -> bright-pass -> H1/V1 -> H2/V2 -> composite -> readback once.
    pub(crate) fn glow(&self, input: &ImageF32, p: GpuGlowParams, k1: &[f32], k2: &[f32], roi1: [usize; 4], roi2: [usize; 4]) -> Option<ImageF32> {
        let w = input.width as usize;
        let h = input.height as usize;
        let total = w.checked_mul(h)?.checked_mul(4)?;
        let total_bytes = (total as u64).checked_mul(4)?;
        if total == 0 || total_bytes > self.max_binding_size {
            return None;
        }
        let cw1 = roi1[2].saturating_sub(roi1[0]).max(1);
        let ch1 = roi1[3].saturating_sub(roi1[1]).max(1);
        let cw2 = roi2[2].saturating_sub(roi2[0]).max(1);
        let ch2 = roi2[3].saturating_sub(roi2[1]).max(1);
        let tmp_bytes = ((cw1.checked_mul(ch1)?).max(cw2.checked_mul(ch2)?) as u64).checked_mul(16)?;
        if tmp_bytes > self.max_binding_size {
            return None;
        }

        let glow_u = GlowUniform {
            w: input.width,
            h: input.height,
            based_on: p.based_on,
            color_mode: p.color_mode,
            comp_orig: p.comp_orig,
            op: p.op,
            thresh: p.thresh,
            intensity: p.intensity,
            col_a: p.col_a,
            col_b: p.col_b,
        };
        let c1 = ConvParams {
            w: input.width,
            h: input.height,
            ch: 4,
            radius: (k1.len() / 2) as u32,
            edge_clamp: 1,
            x0: roi1[0] as u32,
            y0: roi1[1] as u32,
            cw: cw1 as u32,
            ch_rows: ch1 as u32,
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
        };
        let c2 = ConvParams {
            w: input.width,
            h: input.height,
            ch: 4,
            radius: (k2.len() / 2) as u32,
            edge_clamp: 1,
            x0: roi2[0] as u32,
            y0: roi2[1] as u32,
            cw: cw2 as u32,
            ch_rows: ch2 as u32,
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
        };

        let staging = self.checkout_staging(total_bytes)?;
        let submission = {
            let mut pool = self.acquire_slot()?;
            let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
            let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;

            pool.ensure(&self.device, "glow_src", total_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "glow_bright", total_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "glow_tmp", tmp_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "glow_halo1", total_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "glow_halo2", total_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "glow_dst", total_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "glow_k1", (k1.len() * 4) as u64, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "glow_k2", (k2.len() * 4) as u64, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "glow_u", std::mem::size_of::<GlowUniform>() as u64, self.max_uniform_binding_size, 16, uni)?;
            pool.ensure(&self.device, "glow_c1", std::mem::size_of::<ConvParams>() as u64, self.max_uniform_binding_size, 16, uni)?;
            pool.ensure(&self.device, "glow_c2", std::mem::size_of::<ConvParams>() as u64, self.max_uniform_binding_size, 16, uni)?;

            pool.ensure_bind_group(
                &self.device,
                BindGroupSlot::GlowBright,
                "glow-bright-bg",
                &self.glow_bright,
                &["glow_u", "glow_src", "glow_bright"],
            );
            pool.ensure_bind_group(
                &self.device,
                BindGroupSlot::GlowH1,
                "glow-h1-bg",
                &self.convolve_h,
                &["glow_c1", "glow_bright", "glow_k1", "glow_tmp"],
            );
            pool.ensure_bind_group(
                &self.device,
                BindGroupSlot::GlowV1,
                "glow-v1-bg",
                &self.convolve_v,
                &["glow_c1", "glow_tmp", "glow_k1", "glow_halo1"],
            );
            pool.ensure_bind_group(
                &self.device,
                BindGroupSlot::GlowH2,
                "glow-h2-bg",
                &self.convolve_h,
                &["glow_c2", "glow_bright", "glow_k2", "glow_tmp"],
            );
            pool.ensure_bind_group(
                &self.device,
                BindGroupSlot::GlowV2,
                "glow-v2-bg",
                &self.convolve_v,
                &["glow_c2", "glow_tmp", "glow_k2", "glow_halo2"],
            );
            pool.ensure_bind_group(
                &self.device,
                BindGroupSlot::GlowComp,
                "glow-comp-bg",
                &self.glow_composite,
                &["glow_u", "glow_src", "glow_halo1", "glow_halo2", "glow_dst"],
            );

            self.queue.write_buffer(pool.buffer("glow_src"), 0, bytemuck::cast_slice(&input.data[..total]));
            self.queue.write_buffer(pool.buffer("glow_k1"), 0, bytemuck::cast_slice(k1));
            self.queue.write_buffer(pool.buffer("glow_k2"), 0, bytemuck::cast_slice(k2));
            self.queue.write_buffer(pool.buffer("glow_u"), 0, bytemuck::bytes_of(&glow_u));
            self.queue.write_buffer(pool.buffer("glow_c1"), 0, bytemuck::bytes_of(&c1));
            self.queue.write_buffer(pool.buffer("glow_c2"), 0, bytemuck::bytes_of(&c2));

            let wg_x = input.width.div_ceil(16);
            let wg_y = input.height.div_ceil(16);
            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rattlefx-glow-encoder") });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("glow-bright"), timestamp_writes: None });
                pass.set_pipeline(&self.glow_bright);
                pass.set_bind_group(0, pool.bind_group(BindGroupSlot::GlowBright), &[]);
                pass.dispatch_workgroups(wg_x, wg_y, 1);
            }
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("glow-h1"), timestamp_writes: None });
                pass.set_pipeline(&self.convolve_h);
                pass.set_bind_group(0, pool.bind_group(BindGroupSlot::GlowH1), &[]);
                pass.dispatch_workgroups((cw1 as u32).div_ceil(16), (ch1 as u32).div_ceil(16), 1);
            }
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("glow-v1"), timestamp_writes: None });
                pass.set_pipeline(&self.convolve_v);
                pass.set_bind_group(0, pool.bind_group(BindGroupSlot::GlowV1), &[]);
                pass.dispatch_workgroups(wg_x, wg_y, 1);
            }
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("glow-h2"), timestamp_writes: None });
                pass.set_pipeline(&self.convolve_h);
                pass.set_bind_group(0, pool.bind_group(BindGroupSlot::GlowH2), &[]);
                pass.dispatch_workgroups((cw2 as u32).div_ceil(16), (ch2 as u32).div_ceil(16), 1);
            }
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("glow-v2"), timestamp_writes: None });
                pass.set_pipeline(&self.convolve_v);
                pass.set_bind_group(0, pool.bind_group(BindGroupSlot::GlowV2), &[]);
                pass.dispatch_workgroups(wg_x, wg_y, 1);
            }
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("glow-comp"), timestamp_writes: None });
                pass.set_pipeline(&self.glow_composite);
                pass.set_bind_group(0, pool.bind_group(BindGroupSlot::GlowComp), &[]);
                pass.dispatch_workgroups(wg_x, wg_y, 1);
            }
            encoder.copy_buffer_to_buffer(pool.buffer("glow_dst"), 0, staging.buffer()?, 0, total_bytes);
            self.queue.submit(Some(encoder.finish()))
        };

        let data = self.readback_f32(staging, total, submission)?;
        Some(ImageF32 { width: input.width, height: input.height, data })
    }

    pub(crate) fn light_burst(
        &self,
        input: &ImageF32,
        center: [f32; 2],
        taps: &[(f32, f32)],
        inv: f32,
        bounds: Option<[f32; 4]>,
    ) -> Option<ImageF32> {
        let total = (input.width as usize).checked_mul(input.height as usize)?.checked_mul(4)?;
        let total_bytes = (total as u64).checked_mul(4)?;
        if total == 0 || taps.is_empty() || total_bytes > self.max_binding_size {
            return None;
        }
        let tap_pairs: Vec<[f32; 2]> = taps.iter().map(|&(t, wt)| [t, wt]).collect();
        let u = LightBurstUniform {
            w: input.width,
            h: input.height,
            tap_count: taps.len() as u32,
            has_bounds: if bounds.is_some() { 1 } else { 0 },
            cx: center[0],
            cy: center[1],
            inv,
            _pad0: 0.0,
            bb: bounds.unwrap_or([0.0; 4]),
        };

        let staging = self.checkout_staging(total_bytes)?;
        let submission = {
            let mut pool = self.acquire_slot()?;
            let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
            let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;

            pool.ensure(&self.device, "lb_src", total_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "lb_dst", total_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "lb_taps", (tap_pairs.len() * 8) as u64, self.max_binding_size, 8, rw)?;
            pool.ensure(&self.device, "lb_u", std::mem::size_of::<LightBurstUniform>() as u64, self.max_uniform_binding_size, 16, uni)?;

            pool.ensure_bind_group(
                &self.device,
                BindGroupSlot::LightBurst,
                "light-burst-bg",
                &self.light_burst,
                &["lb_u", "lb_src", "lb_taps", "lb_dst"],
            );

            self.queue.write_buffer(pool.buffer("lb_src"), 0, bytemuck::cast_slice(&input.data[..total]));
            self.queue.write_buffer(pool.buffer("lb_taps"), 0, bytemuck::cast_slice(&tap_pairs));
            self.queue.write_buffer(pool.buffer("lb_u"), 0, bytemuck::bytes_of(&u));

            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rattlefx-lb-encoder") });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("light-burst"), timestamp_writes: None });
                pass.set_pipeline(&self.light_burst);
                pass.set_bind_group(0, pool.bind_group(BindGroupSlot::LightBurst), &[]);
                pass.dispatch_workgroups(input.width.div_ceil(16), input.height.div_ceil(16), 1);
            }
            encoder.copy_buffer_to_buffer(pool.buffer("lb_dst"), 0, staging.buffer()?, 0, total_bytes);
            self.queue.submit(Some(encoder.finish()))
        };

        let data = self.readback_f32(staging, total, submission)?;
        Some(ImageF32 { width: input.width, height: input.height, data })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn gradient_ramp(
        &self,
        input: &ImageF32,
        p0: [f32; 2],
        p1: [f32; 2],
        c0: [f32; 4],
        c1: [f32; 4],
        shape: i32,
        scatter: f32,
        blend: f32,
    ) -> Option<ImageF32> {
        let total = (input.width as usize).checked_mul(input.height as usize)?.checked_mul(4)?;
        let total_bytes = (total as u64).checked_mul(4)?;
        if total == 0 || total_bytes > self.max_binding_size {
            return None;
        }
        let vx = p1[0] - p0[0];
        let vy = p1[1] - p0[1];
        let len2 = (vx * vx + vy * vy).max(1e-4);
        let u = RampUniform { w: input.width, h: input.height, shape, _pad0: 0, p0, v: [vx, vy], len2, len: len2.sqrt(), scatter, blend, c0, c1 };

        let staging = self.checkout_staging(total_bytes)?;
        let submission = {
            let mut pool = self.acquire_slot()?;
            let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
            let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;

            pool.ensure(&self.device, "ramp_src", total_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "ramp_dst", total_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "ramp_u", std::mem::size_of::<RampUniform>() as u64, self.max_uniform_binding_size, 16, uni)?;

            pool.ensure_bind_group(&self.device, BindGroupSlot::GradientRamp, "ramp-bg", &self.gradient_ramp, &["ramp_u", "ramp_src", "ramp_dst"]);

            self.queue.write_buffer(pool.buffer("ramp_src"), 0, bytemuck::cast_slice(&input.data[..total]));
            self.queue.write_buffer(pool.buffer("ramp_u"), 0, bytemuck::bytes_of(&u));

            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rattlefx-ramp-encoder") });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("ramp"), timestamp_writes: None });
                pass.set_pipeline(&self.gradient_ramp);
                pass.set_bind_group(0, pool.bind_group(BindGroupSlot::GradientRamp), &[]);
                pass.dispatch_workgroups(input.width.div_ceil(16), input.height.div_ceil(16), 1);
            }
            encoder.copy_buffer_to_buffer(pool.buffer("ramp_dst"), 0, staging.buffer()?, 0, total_bytes);
            self.queue.submit(Some(encoder.finish()))
        };

        let data = self.readback_f32(staging, total, submission)?;
        Some(ImageF32 { width: input.width, height: input.height, data })
    }

    pub(crate) fn composite_blend(&self, dst: &mut ImageF32, src: &ImageF32, mode: BlendMode, opacity: f32, frame_seed: u32) -> bool {
        let w = dst.width.min(src.width);
        let h = dst.height.min(src.height);
        let Some(dst_total) = (dst.width as usize).checked_mul(dst.height as usize).and_then(|p| p.checked_mul(4)) else {
            return false;
        };
        let Some(src_total) = (src.width as usize).checked_mul(src.height as usize).and_then(|p| p.checked_mul(4)) else {
            return false;
        };
        let Some(dst_bytes) = (dst_total as u64).checked_mul(4) else {
            return false;
        };
        let Some(src_bytes) = (src_total as u64).checked_mul(4) else {
            return false;
        };
        if w == 0 || h == 0 || dst_bytes > self.max_binding_size || src_bytes > self.max_binding_size {
            return false;
        }
        let seed_mix = if mode == BlendMode::DancingDissolve { frame_seed.wrapping_mul(0x9E37_79B9) } else { 0 };
        let u = BlendUniform { w, h, dst_w: dst.width, src_w: src.width, mode: blend_mode_code(mode), seed_mix, opacity, _pad0: 0 };

        let Some(staging) = self.checkout_staging(dst_bytes) else {
            return false;
        };
        let submission = {
            let Some(mut pool) = self.acquire_slot() else {
                return false;
            };
            let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
            let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;

            if pool.ensure(&self.device, "blend_src", src_bytes, self.max_binding_size, 4, rw).is_none()
                || pool.ensure(&self.device, "blend_dst", dst_bytes, self.max_binding_size, 4, rw).is_none()
                || pool.ensure(&self.device, "blend_u", std::mem::size_of::<BlendUniform>() as u64, self.max_uniform_binding_size, 16, uni).is_none()
            {
                return false;
            }

            pool.ensure_bind_group(&self.device, BindGroupSlot::Blend38, "blend38-bg", &self.blend38, &["blend_u", "blend_src", "blend_dst"]);

            self.queue.write_buffer(pool.buffer("blend_src"), 0, bytemuck::cast_slice(&src.data[..src_total]));
            self.queue.write_buffer(pool.buffer("blend_dst"), 0, bytemuck::cast_slice(&dst.data[..dst_total]));
            self.queue.write_buffer(pool.buffer("blend_u"), 0, bytemuck::bytes_of(&u));

            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rattlefx-blend38-encoder") });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("blend38"), timestamp_writes: None });
                pass.set_pipeline(&self.blend38);
                pass.set_bind_group(0, pool.bind_group(BindGroupSlot::Blend38), &[]);
                pass.dispatch_workgroups(w.div_ceil(16), h.div_ceil(16), 1);
            }
            let Some(staging_buf) = staging.buffer() else {
                return false;
            };
            encoder.copy_buffer_to_buffer(pool.buffer("blend_dst"), 0, staging_buf, 0, dst_bytes);
            self.queue.submit(Some(encoder.finish()))
        };

        if let Some(data) = self.readback_f32(staging, dst_total, submission) {
            dst.data = data;
            true
        } else {
            false
        }
    }

    pub(crate) fn warp_2d(&self, src: &ImageF32, out_w: u32, out_h: u32, inv_mat: [f32; 6], bbox: [u32; 4], quality_best: bool) -> Option<ImageF32> {
        let src_total = (src.width as usize).checked_mul(src.height as usize)?.checked_mul(4)?;
        let out_total = (out_w as usize).checked_mul(out_h as usize)?.checked_mul(4)?;
        let src_bytes = (src_total as u64).checked_mul(4)?;
        let out_bytes = (out_total as u64).checked_mul(4)?;
        if src_total == 0 || out_total == 0 || src_bytes > self.max_binding_size || out_bytes > self.max_binding_size {
            return None;
        }
        let u = WarpUniform {
            src_w: src.width,
            src_h: src.height,
            out_w,
            out_h,
            min_x: bbox[0],
            min_y: bbox[1],
            max_x: bbox[2],
            max_y: bbox[3],
            ia: inv_mat[0],
            ib: inv_mat[1],
            ic: inv_mat[2],
            id: inv_mat[3],
            itx: inv_mat[4],
            ity: inv_mat[5],
            quality_best: if quality_best { 1 } else { 0 },
            _pad0: 0,
        };

        let staging = self.checkout_staging(out_bytes)?;
        let submission = {
            let mut pool = self.acquire_slot()?;
            let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
            let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;

            pool.ensure(&self.device, "warp_src", src_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "warp_dst", out_bytes, self.max_binding_size, 4, rw)?;
            pool.ensure(&self.device, "warp_u", std::mem::size_of::<WarpUniform>() as u64, self.max_uniform_binding_size, 16, uni)?;

            pool.ensure_bind_group(&self.device, BindGroupSlot::Warp2d, "warp-2d-bg", &self.warp_2d, &["warp_u", "warp_src", "warp_dst"]);

            self.queue.write_buffer(pool.buffer("warp_src"), 0, bytemuck::cast_slice(&src.data[..src_total]));
            self.queue.write_buffer(pool.buffer("warp_u"), 0, bytemuck::bytes_of(&u));

            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rattlefx-warp-encoder") });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("warp-2d"), timestamp_writes: None });
                pass.set_pipeline(&self.warp_2d);
                pass.set_bind_group(0, pool.bind_group(BindGroupSlot::Warp2d), &[]);
                pass.dispatch_workgroups(out_w.div_ceil(16), out_h.div_ceil(16), 1);
            }
            encoder.copy_buffer_to_buffer(pool.buffer("warp_dst"), 0, staging.buffer()?, 0, out_bytes);
            self.queue.submit(Some(encoder.finish()))
        };

        let data = self.readback_f32(staging, out_total, submission)?;
        Some(ImageF32 { width: out_w, height: out_h, data })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_adapter() -> Option<wgpu::Adapter> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor { backends: wgpu::Backends::PRIMARY, ..Default::default() });
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .or_else(|| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: true,
            }))
        })
    }

    #[test]
    fn pooled_buffer_size_respects_non_power_of_two_max_binding_size() {
        let max_binding: u64 = 134_217_724;
        let over_half = max_binding / 2 + 4096;
        let cap = compute_pooled_buffer_size(over_half, max_binding, 4).expect("should fit");
        assert!(cap >= over_half);
        assert!(cap <= max_binding);
        assert_eq!(cap % 4, 0);
        assert_eq!(cap, max_binding);

        assert_eq!(compute_pooled_buffer_size(max_binding, max_binding, 4), Some(max_binding));
        assert_eq!(compute_pooled_buffer_size(max_binding + 4, max_binding, 4), None);

        let vec2_cap = compute_pooled_buffer_size(over_half, max_binding, 8).expect("vec2 fit");
        assert!(vec2_cap >= over_half);
        assert!(vec2_cap <= max_binding);
        assert_eq!(vec2_cap % 8, 0);
        assert_eq!(vec2_cap, 134_217_720);
    }

    #[test]
    fn non_power_of_two_max_binding_size_creates_valid_wgpu_bind_group() {
        let Some(adapter) = test_adapter() else {
            return;
        };

        let max_binding: u32 = 65_532;
        let mut limits = wgpu::Limits::downlevel_defaults();
        limits.max_storage_buffer_binding_size = max_binding;
        limits.max_buffer_size = 131_072;
        let (device, _queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("hr003-test-device"),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .expect("request_device with non-power-of-two max_binding_size");

        let pipeline = compile_pipeline(&device, "hr003-ramp", GRADIENT_RAMP_WGSL);
        let mut pool = BufferPool::new();
        let total_bytes: u64 = 49_152;
        let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;

        pool.ensure(&device, "u", std::mem::size_of::<RampUniform>() as u64, 16_384, 16, uni).expect("uniform alloc");
        pool.ensure(&device, "src", total_bytes, max_binding as u64, 4, rw).expect("src alloc");
        pool.ensure(&device, "dst", total_bytes, max_binding as u64, 4, rw).expect("dst alloc");

        assert!(pool.buffer("src").size() <= max_binding as u64);
        assert!(pool.buffer("dst").size() <= max_binding as u64);

        pool.ensure_bind_group(&device, BindGroupSlot::GradientRamp, "hr003-bg", &pipeline, &["u", "src", "dst"]);
        assert!(pool.ensure(&device, "too_big", max_binding as u64 + 4, max_binding as u64, 4, rw).is_none());
    }

    #[test]
    fn bind_group_cache_reuses_entries_and_invalidates_only_on_buffer_growth() {
        let Some(adapter) = test_adapter() else {
            return;
        };
        let (device, _queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("hr001-bg-cache-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .expect("request_device for bind group cache test");

        let pipeline = compile_pipeline(&device, "hr001-ramp", GRADIENT_RAMP_WGSL);
        let mut pool = BufferPool::new();
        let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;

        let g_u1 = pool.ensure(&device, "u", std::mem::size_of::<RampUniform>() as u64, 16_384, 16, uni).unwrap();
        let g_s1 = pool.ensure(&device, "src", 256, 65_536, 4, rw).unwrap();
        let g_d1 = pool.ensure(&device, "dst", 256, 65_536, 4, rw).unwrap();

        let (c0, h0) = bind_group_stats();
        pool.ensure_bind_group(&device, BindGroupSlot::GradientRamp, "bg", &pipeline, &["u", "src", "dst"]);
        let (c1, h1) = bind_group_stats();
        assert_eq!(c1, c0 + 1);
        assert_eq!(h1, h0);

        // Smaller or equal requests must keep the same generation and hit the cache.
        assert_eq!(pool.ensure(&device, "u", std::mem::size_of::<RampUniform>() as u64, 16_384, 16, uni), Some(g_u1));
        assert_eq!(pool.ensure(&device, "src", 128, 65_536, 4, rw), Some(g_s1));
        assert_eq!(pool.ensure(&device, "dst", 256, 65_536, 4, rw), Some(g_d1));
        pool.ensure_bind_group(&device, BindGroupSlot::GradientRamp, "bg", &pipeline, &["u", "src", "dst"]);
        let (c2, h2) = bind_group_stats();
        assert_eq!(c2, c1);
        assert_eq!(h2, h1 + 1);

        // Growing past capacity must bump generation and rebuild the BindGroup once.
        let g_s2 = pool.ensure(&device, "src", 1024, 65_536, 4, rw).unwrap();
        assert!(g_s2 > g_s1);
        pool.ensure_bind_group(&device, BindGroupSlot::GradientRamp, "bg", &pipeline, &["u", "src", "dst"]);
        let (c3, h3) = bind_group_stats();
        assert_eq!(c3, c2 + 1);
        assert_eq!(h3, h2);

        // Subsequent call at the new size hits the refreshed cache entry.
        pool.ensure_bind_group(&device, BindGroupSlot::GradientRamp, "bg", &pipeline, &["u", "src", "dst"]);
        let (c4, h4) = bind_group_stats();
        assert_eq!(c4, c3);
        assert_eq!(h4, h3 + 1);
    }

    #[test]
    fn uncleaned_staging_checkout_is_not_recycled_into_pool() {
        let Some(engine) = GpuEngine::init() else {
            return;
        };
        engine.staging_pool.lock().unwrap().clear();

        // Dropping a checkout whose map_async/readback did not complete cleanly must NOT recycle it.
        {
            let staging = engine.checkout_staging(256).expect("checkout staging");
            assert!(!staging.clean);
            let slice = staging.buffer().expect("active buffer").slice(..16);
            slice.map_async(wgpu::MapMode::Read, |_| {});
        }
        assert_eq!(
            engine.staging_pool.lock().unwrap().len(),
            0,
            "uncleaned staging buffer with pending map_async must not be recycled into staging_pool"
        );

        // Once unmap_and_mark_clean runs after a completed map, Drop recycles the buffer into staging_pool.
        {
            let mut staging = engine.checkout_staging(256).expect("checkout staging");
            let (tx, rx) = std::sync::mpsc::channel();
            {
                let slice = staging.buffer().expect("active buffer").slice(..16);
                slice.map_async(wgpu::MapMode::Read, move |res| {
                    let _ = tx.send(res);
                });
            }
            engine.device.poll(wgpu::Maintain::Wait);
            rx.recv().unwrap().expect("map_async succeeds");
            staging.unmap_and_mark_clean();
            assert!(staging.clean);
        }
        assert_eq!(
            engine.staging_pool.lock().unwrap().len(),
            1,
            "cleanly unmapped staging buffer must be recycled into staging_pool"
        );
    }
}
