//! `wgpu` compute device, compiled WGSL pipelines, reusable buffer pool, and dispatch helpers.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::Mutex;

use bytemuck::{Pod, Zeroable};

use crate::model::kernels::Edge;
use crate::model::{BlendMode, ImageF32};

use super::shaders::{
    BLEND38_WGSL, CONVOLVE_H_WGSL, CONVOLVE_V_WGSL, GLOW_BRIGHT_WGSL, GLOW_COMPOSITE_WGSL, GRADIENT_RAMP_WGSL, LIGHT_BURST_WGSL, WARP_2D_WGSL,
};
use super::{GpuAdapterInfo, GpuGlowParams};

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

struct BufferPool {
    slots: HashMap<&'static str, (u64, wgpu::Buffer)>,
}

impl BufferPool {
    fn new() -> Self {
        Self { slots: HashMap::new() }
    }

    fn ensure(
        &mut self,
        device: &wgpu::Device,
        key: &'static str,
        min_bytes: u64,
        max_size: u64,
        align: u64,
        usage: wgpu::BufferUsages,
    ) -> Option<&wgpu::Buffer> {
        let align = align.max(4);
        let max_aligned = max_size - (max_size % align);
        let cap = compute_pooled_buffer_size(min_bytes, max_size, align)?;
        let floor = 16u64.min(max_aligned);
        let needed = min_bytes.max(floor).checked_next_multiple_of(align)?;
        let need_alloc = match self.slots.get(key) {
            Some((cur_cap, _)) => *cur_cap < needed || *cur_cap > max_aligned,
            None => true,
        };
        if need_alloc {
            let buf = device.create_buffer(&wgpu::BufferDescriptor { label: Some(key), size: cap, usage, mapped_at_creation: false });
            self.slots.insert(key, (cap, buf));
        }
        Some(&self.slots.get(key).expect("just inserted").1)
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
    pool: Mutex<BufferPool>,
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
        // Prefer a real high-performance hardware GPU first; fall back to software/CPU adapter
        // (e.g. Mesa lavapipe on headless Linux) so forced GPU mode & tests still execute on Vulkan.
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
            pool: Mutex::new(BufferPool::new()),
        })
    }

    pub(crate) fn info(&self) -> &GpuAdapterInfo {
        &self.info
    }

    pub(crate) fn max_binding_size(&self) -> u64 {
        self.max_binding_size
    }

    fn readback_f32(&self, staging: &wgpu::Buffer, count: usize) -> Option<Vec<f32>> {
        let byte_len = (count * std::mem::size_of::<f32>()) as u64;
        let slice = staging.slice(..byte_len);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv().ok()?.ok()?;
        let out = {
            let view = slice.get_mapped_range();
            let floats: &[f32] = bytemuck::cast_slice(&view);
            floats.to_vec()
        };
        staging.unmap();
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

        let mut pool = self.pool.lock().ok()?;
        let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let stg = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

        pool.ensure(&self.device, "conv_src", total_bytes, self.max_binding_size, 4, rw)?;
        pool.ensure(&self.device, "conv_tmp", tmp_bytes, self.max_binding_size, 4, rw)?;
        pool.ensure(&self.device, "conv_dst", total_bytes, self.max_binding_size, 4, rw)?;
        pool.ensure(&self.device, "conv_kx", (kx_s.len() * 4) as u64, self.max_binding_size, 4, rw)?;
        pool.ensure(&self.device, "conv_ky", (ky_s.len() * 4) as u64, self.max_binding_size, 4, rw)?;
        pool.ensure(&self.device, "conv_uh", std::mem::size_of::<ConvParams>() as u64, self.max_uniform_binding_size, 16, uni)?;
        pool.ensure(&self.device, "conv_uv", std::mem::size_of::<ConvParams>() as u64, self.max_uniform_binding_size, 16, uni)?;
        pool.ensure(&self.device, "staging", total_bytes, self.max_binding_size, 4, stg)?;

        let src_buf = &pool.slots["conv_src"].1;
        let tmp_buf = &pool.slots["conv_tmp"].1;
        let dst_buf = &pool.slots["conv_dst"].1;
        let kx_buf = &pool.slots["conv_kx"].1;
        let ky_buf = &pool.slots["conv_ky"].1;
        let uh_buf = &pool.slots["conv_uh"].1;
        let uv_buf = &pool.slots["conv_uv"].1;
        let staging = &pool.slots["staging"].1;

        self.queue.write_buffer(src_buf, 0, bytemuck::cast_slice(&src[..total]));
        self.queue.write_buffer(kx_buf, 0, bytemuck::cast_slice(kx_s));
        self.queue.write_buffer(ky_buf, 0, bytemuck::cast_slice(ky_s));
        self.queue.write_buffer(uh_buf, 0, bytemuck::bytes_of(&h_params));
        self.queue.write_buffer(uv_buf, 0, bytemuck::bytes_of(&v_params));

        let bg_h = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("conv-h-bg"),
            layout: &self.convolve_h.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uh_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: src_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: kx_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: tmp_buf.as_entire_binding() },
            ],
        });
        let bg_v = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("conv-v-bg"),
            layout: &self.convolve_v.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uv_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: tmp_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: ky_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: dst_buf.as_entire_binding() },
            ],
        });

        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rattlefx-conv-encoder") });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("conv-h"), timestamp_writes: None });
            pass.set_pipeline(&self.convolve_h);
            pass.set_bind_group(0, &bg_h, &[]);
            pass.dispatch_workgroups((cw as u32).div_ceil(16), (ch_rows as u32).div_ceil(16), 1);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("conv-v"), timestamp_writes: None });
            pass.set_pipeline(&self.convolve_v);
            pass.set_bind_group(0, &bg_v, &[]);
            pass.dispatch_workgroups((w as u32).div_ceil(16), (h as u32).div_ceil(16), 1);
        }
        encoder.copy_buffer_to_buffer(dst_buf, 0, staging, 0, total_bytes);
        self.queue.submit(Some(encoder.finish()));

        self.readback_f32(staging, total)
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
        let tmp_bytes = ((cw1 * ch1).max(cw2 * ch2) * 4 * 4) as u64;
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

        let mut pool = self.pool.lock().ok()?;
        let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let stg = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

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
        pool.ensure(&self.device, "staging", total_bytes, self.max_binding_size, 4, stg)?;

        let src_buf = &pool.slots["glow_src"].1;
        let bright_buf = &pool.slots["glow_bright"].1;
        let tmp_buf = &pool.slots["glow_tmp"].1;
        let halo1_buf = &pool.slots["glow_halo1"].1;
        let halo2_buf = &pool.slots["glow_halo2"].1;
        let dst_buf = &pool.slots["glow_dst"].1;
        let k1_buf = &pool.slots["glow_k1"].1;
        let k2_buf = &pool.slots["glow_k2"].1;
        let gu_buf = &pool.slots["glow_u"].1;
        let c1_buf = &pool.slots["glow_c1"].1;
        let c2_buf = &pool.slots["glow_c2"].1;
        let staging = &pool.slots["staging"].1;

        self.queue.write_buffer(src_buf, 0, bytemuck::cast_slice(&input.data[..total]));
        self.queue.write_buffer(k1_buf, 0, bytemuck::cast_slice(k1));
        self.queue.write_buffer(k2_buf, 0, bytemuck::cast_slice(k2));
        self.queue.write_buffer(gu_buf, 0, bytemuck::bytes_of(&glow_u));
        self.queue.write_buffer(c1_buf, 0, bytemuck::bytes_of(&c1));
        self.queue.write_buffer(c2_buf, 0, bytemuck::bytes_of(&c2));

        let bg_bright = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glow-bright-bg"),
            layout: &self.glow_bright.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: gu_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: src_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: bright_buf.as_entire_binding() },
            ],
        });
        let bg_h1 = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glow-h1-bg"),
            layout: &self.convolve_h.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: c1_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: bright_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: k1_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: tmp_buf.as_entire_binding() },
            ],
        });
        let bg_v1 = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glow-v1-bg"),
            layout: &self.convolve_v.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: c1_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: tmp_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: k1_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: halo1_buf.as_entire_binding() },
            ],
        });
        let bg_h2 = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glow-h2-bg"),
            layout: &self.convolve_h.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: c2_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: bright_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: k2_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: tmp_buf.as_entire_binding() },
            ],
        });
        let bg_v2 = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glow-v2-bg"),
            layout: &self.convolve_v.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: c2_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: tmp_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: k2_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: halo2_buf.as_entire_binding() },
            ],
        });
        let bg_comp = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glow-comp-bg"),
            layout: &self.glow_composite.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: gu_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: src_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: halo1_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: halo2_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: dst_buf.as_entire_binding() },
            ],
        });

        let wg_x = input.width.div_ceil(16);
        let wg_y = input.height.div_ceil(16);
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rattlefx-glow-encoder") });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("glow-bright"), timestamp_writes: None });
            pass.set_pipeline(&self.glow_bright);
            pass.set_bind_group(0, &bg_bright, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("glow-h1"), timestamp_writes: None });
            pass.set_pipeline(&self.convolve_h);
            pass.set_bind_group(0, &bg_h1, &[]);
            pass.dispatch_workgroups((cw1 as u32).div_ceil(16), (ch1 as u32).div_ceil(16), 1);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("glow-v1"), timestamp_writes: None });
            pass.set_pipeline(&self.convolve_v);
            pass.set_bind_group(0, &bg_v1, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("glow-h2"), timestamp_writes: None });
            pass.set_pipeline(&self.convolve_h);
            pass.set_bind_group(0, &bg_h2, &[]);
            pass.dispatch_workgroups((cw2 as u32).div_ceil(16), (ch2 as u32).div_ceil(16), 1);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("glow-v2"), timestamp_writes: None });
            pass.set_pipeline(&self.convolve_v);
            pass.set_bind_group(0, &bg_v2, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("glow-comp"), timestamp_writes: None });
            pass.set_pipeline(&self.glow_composite);
            pass.set_bind_group(0, &bg_comp, &[]);
            pass.dispatch_workgroups(wg_x, wg_y, 1);
        }
        encoder.copy_buffer_to_buffer(dst_buf, 0, staging, 0, total_bytes);
        self.queue.submit(Some(encoder.finish()));

        let data = self.readback_f32(staging, total)?;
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
        let total = input.width as usize * input.height as usize * 4;
        let total_bytes = (total * 4) as u64;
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

        let mut pool = self.pool.lock().ok()?;
        let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let stg = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

        pool.ensure(&self.device, "lb_src", total_bytes, self.max_binding_size, 4, rw)?;
        pool.ensure(&self.device, "lb_dst", total_bytes, self.max_binding_size, 4, rw)?;
        pool.ensure(&self.device, "lb_taps", (tap_pairs.len() * 8) as u64, self.max_binding_size, 8, rw)?;
        pool.ensure(&self.device, "lb_u", std::mem::size_of::<LightBurstUniform>() as u64, self.max_uniform_binding_size, 16, uni)?;
        pool.ensure(&self.device, "staging", total_bytes, self.max_binding_size, 4, stg)?;

        let src_buf = &pool.slots["lb_src"].1;
        let dst_buf = &pool.slots["lb_dst"].1;
        let taps_buf = &pool.slots["lb_taps"].1;
        let u_buf = &pool.slots["lb_u"].1;
        let staging = &pool.slots["staging"].1;

        self.queue.write_buffer(src_buf, 0, bytemuck::cast_slice(&input.data[..total]));
        self.queue.write_buffer(taps_buf, 0, bytemuck::cast_slice(&tap_pairs));
        self.queue.write_buffer(u_buf, 0, bytemuck::bytes_of(&u));

        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("light-burst-bg"),
            layout: &self.light_burst.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: src_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: taps_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: dst_buf.as_entire_binding() },
            ],
        });

        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rattlefx-lb-encoder") });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("light-burst"), timestamp_writes: None });
            pass.set_pipeline(&self.light_burst);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(input.width.div_ceil(16), input.height.div_ceil(16), 1);
        }
        encoder.copy_buffer_to_buffer(dst_buf, 0, staging, 0, total_bytes);
        self.queue.submit(Some(encoder.finish()));

        let data = self.readback_f32(staging, total)?;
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
        let total = input.width as usize * input.height as usize * 4;
        let total_bytes = (total * 4) as u64;
        if total == 0 || total_bytes > self.max_binding_size {
            return None;
        }
        let vx = p1[0] - p0[0];
        let vy = p1[1] - p0[1];
        let len2 = (vx * vx + vy * vy).max(1e-4);
        let u = RampUniform { w: input.width, h: input.height, shape, _pad0: 0, p0, v: [vx, vy], len2, len: len2.sqrt(), scatter, blend, c0, c1 };

        let mut pool = self.pool.lock().ok()?;
        let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let stg = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

        pool.ensure(&self.device, "ramp_src", total_bytes, self.max_binding_size, 4, rw)?;
        pool.ensure(&self.device, "ramp_dst", total_bytes, self.max_binding_size, 4, rw)?;
        pool.ensure(&self.device, "ramp_u", std::mem::size_of::<RampUniform>() as u64, self.max_uniform_binding_size, 16, uni)?;
        pool.ensure(&self.device, "staging", total_bytes, self.max_binding_size, 4, stg)?;

        let src_buf = &pool.slots["ramp_src"].1;
        let dst_buf = &pool.slots["ramp_dst"].1;
        let u_buf = &pool.slots["ramp_u"].1;
        let staging = &pool.slots["staging"].1;

        self.queue.write_buffer(src_buf, 0, bytemuck::cast_slice(&input.data[..total]));
        self.queue.write_buffer(u_buf, 0, bytemuck::bytes_of(&u));

        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ramp-bg"),
            layout: &self.gradient_ramp.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: src_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: dst_buf.as_entire_binding() },
            ],
        });

        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rattlefx-ramp-encoder") });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("ramp"), timestamp_writes: None });
            pass.set_pipeline(&self.gradient_ramp);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(input.width.div_ceil(16), input.height.div_ceil(16), 1);
        }
        encoder.copy_buffer_to_buffer(dst_buf, 0, staging, 0, total_bytes);
        self.queue.submit(Some(encoder.finish()));

        let data = self.readback_f32(staging, total)?;
        Some(ImageF32 { width: input.width, height: input.height, data })
    }

    pub(crate) fn composite_blend(&self, dst: &mut ImageF32, src: &ImageF32, mode: BlendMode, opacity: f32, frame_seed: u32) -> bool {
        let w = dst.width.min(src.width);
        let h = dst.height.min(src.height);
        let dst_total = dst.width as usize * dst.height as usize * 4;
        let src_total = src.width as usize * src.height as usize * 4;
        let dst_bytes = (dst_total * 4) as u64;
        let src_bytes = (src_total * 4) as u64;
        if w == 0 || h == 0 || dst_bytes > self.max_binding_size || src_bytes > self.max_binding_size {
            return false;
        }
        let seed_mix = if mode == BlendMode::DancingDissolve { frame_seed.wrapping_mul(0x9E37_79B9) } else { 0 };
        let u = BlendUniform { w, h, dst_w: dst.width, src_w: src.width, mode: blend_mode_code(mode), seed_mix, opacity, _pad0: 0 };

        let Ok(mut pool) = self.pool.lock() else { return false };
        let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let stg = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

        if pool.ensure(&self.device, "blend_src", src_bytes, self.max_binding_size, 4, rw).is_none()
            || pool.ensure(&self.device, "blend_dst", dst_bytes, self.max_binding_size, 4, rw).is_none()
            || pool.ensure(&self.device, "blend_u", std::mem::size_of::<BlendUniform>() as u64, self.max_uniform_binding_size, 16, uni).is_none()
            || pool.ensure(&self.device, "staging", dst_bytes, self.max_binding_size, 4, stg).is_none()
        {
            return false;
        }

        let src_buf = &pool.slots["blend_src"].1;
        let dst_buf = &pool.slots["blend_dst"].1;
        let u_buf = &pool.slots["blend_u"].1;
        let staging = &pool.slots["staging"].1;

        self.queue.write_buffer(src_buf, 0, bytemuck::cast_slice(&src.data[..src_total]));
        self.queue.write_buffer(dst_buf, 0, bytemuck::cast_slice(&dst.data[..dst_total]));
        self.queue.write_buffer(u_buf, 0, bytemuck::bytes_of(&u));

        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blend38-bg"),
            layout: &self.blend38.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: src_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: dst_buf.as_entire_binding() },
            ],
        });

        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rattlefx-blend38-encoder") });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("blend38"), timestamp_writes: None });
            pass.set_pipeline(&self.blend38);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(w.div_ceil(16), h.div_ceil(16), 1);
        }
        encoder.copy_buffer_to_buffer(dst_buf, 0, staging, 0, dst_bytes);
        self.queue.submit(Some(encoder.finish()));

        if let Some(data) = self.readback_f32(staging, dst_total) {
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

        let mut pool = self.pool.lock().ok()?;
        let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let stg = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;

        pool.ensure(&self.device, "warp_src", src_bytes, self.max_binding_size, 4, rw)?;
        pool.ensure(&self.device, "warp_dst", out_bytes, self.max_binding_size, 4, rw)?;
        pool.ensure(&self.device, "warp_u", std::mem::size_of::<WarpUniform>() as u64, self.max_uniform_binding_size, 16, uni)?;
        pool.ensure(&self.device, "staging", out_bytes, self.max_binding_size, 4, stg)?;

        let src_buf = &pool.slots["warp_src"].1;
        let dst_buf = &pool.slots["warp_dst"].1;
        let u_buf = &pool.slots["warp_u"].1;
        let staging = &pool.slots["staging"].1;

        self.queue.write_buffer(src_buf, 0, bytemuck::cast_slice(&src.data[..src_total]));
        self.queue.write_buffer(u_buf, 0, bytemuck::bytes_of(&u));

        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("warp-2d-bg"),
            layout: &self.warp_2d.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: src_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: dst_buf.as_entire_binding() },
            ],
        });

        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rattlefx-warp-encoder") });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("warp-2d"), timestamp_writes: None });
            pass.set_pipeline(&self.warp_2d);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(out_w.div_ceil(16), out_h.div_ceil(16), 1);
        }
        encoder.copy_buffer_to_buffer(dst_buf, 0, staging, 0, out_bytes);
        self.queue.submit(Some(encoder.finish()));

        let data = self.readback_f32(staging, out_total)?;
        Some(ImageF32 { width: out_w, height: out_h, data })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pooled_buffer_size_respects_non_power_of_two_max_binding_size() {
        let max_binding: u64 = 134_217_724; // Vulkan non-power-of-two limit (128 MiB - 4)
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
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor { backends: wgpu::Backends::PRIMARY, ..Default::default() });
        let Some(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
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
        }) else {
            return;
        };

        let max_binding: u32 = 65_532;
        let mut limits = wgpu::Limits::downlevel_defaults();
        limits.max_storage_buffer_binding_size = max_binding;
        limits.max_buffer_size = 131_072; // larger than max_binding so overrun hits create_bind_group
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
        let total_bytes: u64 = 49_152; // > max_binding / 2, <= max_binding
        let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;

        pool.ensure(&device, "u", std::mem::size_of::<RampUniform>() as u64, 16_384, 16, uni).expect("uniform alloc");
        pool.ensure(&device, "src", total_bytes, max_binding as u64, 4, rw).expect("src alloc");
        pool.ensure(&device, "dst", total_bytes, max_binding as u64, 4, rw).expect("dst alloc");

        let u_buf = &pool.slots["u"].1;
        let src_buf = &pool.slots["src"].1;
        let dst_buf = &pool.slots["dst"].1;
        assert!(src_buf.size() <= max_binding as u64);
        assert!(dst_buf.size() <= max_binding as u64);

        let _bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hr003-bind-group"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: src_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: dst_buf.as_entire_binding() },
            ],
        });
        assert!(pool.ensure(&device, "too_big", max_binding as u64 + 4, max_binding as u64, 4, rw).is_none());
    }
}
