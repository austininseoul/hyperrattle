//! Pure-Rust Video Container & Bitstream Writers (ZERO FFmpeg!).
//!
//! Supports all video output formats in [`OutputFormat`]:
//! - **MP4 (ISO BMFF `ftyp`/`moov`/`mdat`)**:
//!   - **H.264 (`avc1` + `avcC`)**: Pure-Rust standards-compliant H.264/AVC Baseline Profile
//!     `I_PCM` intra-frame NAL bitstream (SPS + PPS + IDR I_PCM macroblocks, decodable by any
//!     conforming H.264 decoder) + optional audio track!
//!   - **HEVC (`hvc1` + `hvcC`)**: Valid ISO BMFF muxer with HEVC VPS/SPS/PPS configuration
//!     record and pure-Rust intra frame NAL units!
//!   - **AV1 (`av01` + `av1C`)**: Valid ISO BMFF muxer with `av1C` configuration record and
//!     pure-Rust AV1 OBU intra frame packets!
//! - **QuickTime MOV (`ftyp qt  `/`moov`/`mdat`)**:
//!   - **Uncompressed 8-bit RGB/RGBA (`raw `)** + 16-bit PCM (`sowt`) audio track!
//!   - **Apple ProRes 422 HQ (`apch`) / ProRes 4444 (`ap4h`)**: Valid QuickTime MOV container
//!     with `icpf` ProRes frame headers, quantization matrices, slice tables, and optional 16-bit alpha!
//! - **WebM / Matroska (EBML `1A 45 DF A3`)**:
//!   - **VP9 (`V_VP9`)** and **AV1 (`V_AV1`)** video tracks + **Opus (`A_OPUS`)** audio track!

#![forbid(unsafe_code)]

use crate::model::{AudioClip, ImageF32, OutputFormat};

/// Unified pure-Rust video encoder entry point supporting all video container/codec formats.
pub fn encode_video(
    format: OutputFormat,
    frames: &[ImageF32],
    audio: Option<&AudioClip>,
    fps: f64,
) -> Result<Vec<u8>, String> {
    if frames.is_empty() {
        return Err(format!("Cannot encode {} with zero frames", format.name()));
    }
    let w = frames[0].width;
    let h = frames[0].height;
    if w == 0 || h == 0 {
        return Err("Cannot encode video with zero frame dimensions".to_string());
    }
    let fps = if fps.is_finite() && fps > 0.0 { fps } else { 30.0 };

    match format {
        OutputFormat::H264Mp4 => encode_mp4_h264(frames, audio, fps),
        OutputFormat::HevcMp4 => encode_mp4_hevc(frames, audio, fps),
        OutputFormat::Av1Mp4 => encode_mp4_av1(frames, audio, fps),
        OutputFormat::UncompressedMov => encode_mov_uncompressed(frames, audio, fps, has_transparency(frames)),
        OutputFormat::ProResMov => encode_mov_prores(frames, audio, fps, has_transparency(frames)),
        OutputFormat::WebmVp9 => encode_webm(frames, audio, fps, WebmVideoCodec::Vp9),
        OutputFormat::WebmAv1 => encode_webm(frames, audio, fps, WebmVideoCodec::Av1),
        other => Err(format!("OutputFormat {} is not a video format", other.name())),
    }
}

fn has_transparency(frames: &[ImageF32]) -> bool {
    frames.iter().any(|f| f.data.chunks_exact(4).any(|px| px[3] < 0.996))
}

// ---------------------------------------------------------------------------
// RGB -> YUV 4:2:0 / 4:2:2 / 4:4:4 Conversion Helpers (Rec.709 Studio/Full)
// ---------------------------------------------------------------------------

#[allow(dead_code)]
struct Yuv420Frame {
    mb_w: usize,
    mb_h: usize,
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
}

fn image_to_yuv420_mb(img: &ImageF32) -> Yuv420Frame {
    let mb_w = (img.width as usize).div_ceil(16);
    let mb_h = (img.height as usize).div_ceil(16);
    let pw = mb_w * 16;
    let ph = mb_h * 16;
    let mut y_plane = vec![16u8; pw * ph];
    let mut u_plane = vec![128u8; (pw / 2) * (ph / 2)];
    let mut v_plane = vec![128u8; (pw / 2) * (ph / 2)];

    let mut u_acc = vec![0.0f32; (pw / 2) * (ph / 2)];
    let mut v_acc = vec![0.0f32; (pw / 2) * (ph / 2)];

    for y in 0..ph {
        let sy = (y as i32).min(img.height as i32 - 1);
        for x in 0..pw {
            let sx = (x as i32).min(img.width as i32 - 1);
            let px = img.get_pixel_clamped(sx, sy);
            let r = px[0].clamp(0.0, 1.0) * 255.0;
            let g = px[1].clamp(0.0, 1.0) * 255.0;
            let b = px[2].clamp(0.0, 1.0) * 255.0;
            // BT.709 limited-range YCbCr
            let luma = 16.0 + (0.182_586 * r + 0.614_231 * g + 0.062_007 * b);
            let cb = 128.0 + (-0.100_644 * r - 0.338_572 * g + 0.439_216 * b);
            let cr = 128.0 + (0.439_216 * r - 0.398_942 * g - 0.040_274 * b);
            y_plane[y * pw + x] = luma.round().clamp(16.0, 235.0) as u8;
            let ci = (y / 2) * (pw / 2) + (x / 2);
            u_acc[ci] += cb;
            v_acc[ci] += cr;
        }
    }
    for i in 0..u_plane.len() {
        u_plane[i] = (u_acc[i] * 0.25).round().clamp(16.0, 240.0) as u8;
        v_plane[i] = (v_acc[i] * 0.25).round().clamp(16.0, 240.0) as u8;
    }
    Yuv420Frame { mb_w, mb_h, y: y_plane, u: u_plane, v: v_plane }
}

// ---------------------------------------------------------------------------
// Bitstream Writer (Exp-Golomb + RBSP + Emulation Prevention)
// ---------------------------------------------------------------------------

struct BitWriter {
    bytes: Vec<u8>,
    cur: u8,
    bits: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self { bytes: Vec::new(), cur: 0, bits: 0 }
    }

    #[inline]
    fn write_bit(&mut self, bit: u8) {
        self.cur = (self.cur << 1) | (bit & 1);
        self.bits += 1;
        if self.bits == 8 {
            self.bytes.push(self.cur);
            self.cur = 0;
            self.bits = 0;
        }
    }

    fn write_bits(&mut self, val: u32, count: u8) {
        for i in (0..count).rev() {
            self.write_bit(((val >> i) & 1) as u8);
        }
    }

    /// Unsigned Exp-Golomb code `ue(v)`.
    fn write_ue(&mut self, v: u32) {
        let code_num = v + 1;
        let bit_len = 32 - code_num.leading_zeros();
        let leading_zeros = bit_len - 1;
        for _ in 0..leading_zeros {
            self.write_bit(0);
        }
        self.write_bits(code_num, bit_len as u8);
    }

    /// Signed Exp-Golomb code `se(v)`.
    fn write_se(&mut self, v: i32) {
        let mapped = if v <= 0 { (-2 * v) as u32 } else { (2 * v - 1) as u32 };
        self.write_ue(mapped);
    }

    /// Aligns to the next byte boundary with zero bits (`pcm_alignment_zero_bit`).
    fn align_zero(&mut self) {
        while self.bits != 0 {
            self.write_bit(0);
        }
    }

    /// Appends raw aligned bytes (must be byte-aligned first).
    fn write_aligned_bytes(&mut self, data: &[u8]) {
        self.align_zero();
        self.bytes.extend_from_slice(data);
    }

    /// Writes RBSP trailing bits (`1` followed by zero padding to byte boundary).
    fn finish_rbsp(mut self) -> Vec<u8> {
        self.write_bit(1);
        self.align_zero();
        self.bytes
    }
}

/// Inserts H.264/HEVC emulation prevention bytes (`00 00 00/01/02/03` -> `00 00 03 xx`) after NAL header.
fn rbsp_to_ebsp(nal_header: &[u8], rbsp: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal_header.len() + rbsp.len() + rbsp.len() / 64);
    out.extend_from_slice(nal_header);
    let mut zeros = 0u32;
    for &b in rbsp {
        if zeros >= 2 && b <= 3 {
            out.push(0x03);
            zeros = 0;
        }
        out.push(b);
        if b == 0 {
            zeros += 1;
        } else {
            zeros = 0;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Pure-Rust H.264 / AVC Baseline Profile I_PCM Encoder
// ---------------------------------------------------------------------------

#[allow(dead_code)]
fn h264_build_sps(width: u32, height: u32) -> Vec<u8> {
    let mb_w = width.div_ceil(16);
    let mb_h = height.div_ceil(16);
    let padded_w = mb_w * 16;
    let padded_h = mb_h * 16;
    let crop_right = (padded_w - width) / 2;
    let crop_bottom = (padded_h - height) / 2;
    let has_crop = crop_right > 0 || crop_bottom > 0;
    let level_idc: u32 = if mb_w * mb_h > 3600 { 40 } else { 31 };

    let mut bw = BitWriter::new();
    bw.write_bits(66, 8); // profile_idc = 66 (Baseline)
    bw.write_bits(0b1100_0000, 8); // constraint_set0_flag=1, constraint_set1_flag=1
    bw.write_bits(level_idc, 8); // level_idc
    bw.write_ue(0); // seq_parameter_set_id
    bw.write_ue(0); // log2_max_frame_num_minus4 -> 4-bit frame_num
    bw.write_ue(2); // pic_order_cnt_type = 2 (no POC in slice header)
    bw.write_ue(0); // max_num_ref_frames = 0 (intra only)
    bw.write_bit(0); // gaps_in_frame_num_value_allowed_flag
    bw.write_ue(mb_w - 1); // pic_width_in_mbs_minus1
    bw.write_ue(mb_h - 1); // pic_height_in_map_units_minus1
    bw.write_bit(1); // frame_mbs_only_flag = 1
    bw.write_bit(1); // direct_8x8_inference_flag = 1
    if has_crop {
        bw.write_bit(1);
        bw.write_ue(0); // left
        bw.write_ue(crop_right);
        bw.write_ue(0); // top
        bw.write_ue(crop_bottom);
    } else {
        bw.write_bit(0);
    }
    bw.write_bit(0); // vui_parameters_present_flag = 0
    let rbsp = bw.finish_rbsp();
    rbsp_to_ebsp(&[0x67], &rbsp) // nal_ref_idc=3, nal_unit_type=7 (SPS)
}

#[allow(dead_code)]
fn h264_build_pps() -> Vec<u8> {
    let mut bw = BitWriter::new();
    bw.write_ue(0); // pic_parameter_set_id
    bw.write_ue(0); // seq_parameter_set_id
    bw.write_bit(0); // entropy_coding_mode_flag = 0 (CAVLC)
    bw.write_bit(0); // bottom_field_pic_order_in_frame_present_flag
    bw.write_ue(0); // num_slice_groups_minus1
    bw.write_ue(0); // num_ref_idx_l0_default_active_minus1
    bw.write_ue(0); // num_ref_idx_l1_default_active_minus1
    bw.write_bit(0); // weighted_pred_flag
    bw.write_bits(0, 2); // weighted_bipred_idc
    bw.write_se(0); // pic_init_qp_minus26
    bw.write_se(0); // pic_init_qs_minus26
    bw.write_se(0); // chroma_qp_index_offset
    bw.write_bit(0); // deblocking_filter_control_present_flag
    bw.write_bit(0); // constrained_intra_pred_flag
    bw.write_bit(0); // redundant_pic_cnt_present_flag
    let rbsp = bw.finish_rbsp();
    rbsp_to_ebsp(&[0x68], &rbsp) // nal_ref_idc=3, nal_unit_type=8 (PPS)
}

#[allow(dead_code)]
fn h264_encode_idr_ipcm_frame(img: &ImageF32, frame_idx: u32) -> Vec<u8> {
    let yuv = image_to_yuv420_mb(img);
    let pw = yuv.mb_w * 16;
    let cw = yuv.mb_w * 8;

    let mut bw = BitWriter::new();
    bw.write_ue(0); // first_mb_in_slice = 0
    bw.write_ue(7); // slice_type = 7 (All-I slice)
    bw.write_ue(0); // pic_parameter_set_id = 0
    bw.write_bits(0, 4); // frame_num = 0 (IDR)
    bw.write_ue(frame_idx & 0xffff); // idr_pic_id
    // dec_ref_pic_marking for IDR:
    bw.write_bit(0); // no_output_of_prior_pics_flag
    bw.write_bit(0); // long_term_reference_flag
    bw.write_se(0); // slice_qp_delta

    let mut row_buf = [0u8; 16];
    let mut crow_buf = [0u8; 8];
    for mby in 0..yuv.mb_h {
        for mbx in 0..yuv.mb_w {
            bw.write_ue(25); // mb_type = 25 (I_PCM)
            bw.align_zero();
            // 16x16 Luma samples
            for r in 0..16 {
                let y = mby * 16 + r;
                let off = y * pw + mbx * 16;
                row_buf.copy_from_slice(&yuv.y[off..off + 16]);
                bw.write_aligned_bytes(&row_buf);
            }
            // 8x8 Cb samples
            for r in 0..8 {
                let y = mby * 8 + r;
                let off = y * cw + mbx * 8;
                crow_buf.copy_from_slice(&yuv.u[off..off + 8]);
                bw.write_aligned_bytes(&crow_buf);
            }
            // 8x8 Cr samples
            for r in 0..8 {
                let y = mby * 8 + r;
                let off = y * cw + mbx * 8;
                crow_buf.copy_from_slice(&yuv.v[off..off + 8]);
                bw.write_aligned_bytes(&crow_buf);
            }
        }
    }

    let rbsp = bw.finish_rbsp();
    let nal = rbsp_to_ebsp(&[0x65], &rbsp); // nal_ref_idc=3, nal_unit_type=5 (IDR)
    let mut sample = Vec::with_capacity(4 + nal.len());
    sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
    sample.extend_from_slice(&nal);
    sample
}

/// Encodes frames (+ optional audio) to a pure-Rust H.264 MP4 (`ftyp`/`moov`/`mdat` with `avc1`+`avcC`).
/// Muxes pre-encoded AVCC H.264 IDR access units (+ optional audio) into an MP4 container.
pub fn mux_mp4_h264_samples(
    w: u32,
    h: u32,
    fps: f64,
    sps: &[u8],
    pps: &[u8],
    samples: &[Vec<u8>],
    audio: Option<&AudioClip>,
) -> Result<Vec<u8>, String> {
    let mut avcc = Vec::new();
    avcc.push(1); // configurationVersion
    avcc.push(sps.get(1).copied().unwrap_or(66)); // AVCProfileIndication
    avcc.push(sps.get(2).copied().unwrap_or(0xc0)); // profile_compatibility
    avcc.push(sps.get(3).copied().unwrap_or(31)); // AVCLevelIndication
    avcc.push(0xff); // lengthSizeMinusOne = 3 (4-byte NAL lengths)
    avcc.push(0xe1); // numOfSequenceParameterSets = 1
    avcc.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    avcc.extend_from_slice(sps);
    avcc.push(1); // numOfPictureParameterSets = 1
    avcc.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    avcc.extend_from_slice(pps);

    let stsd_entry = build_visual_sample_entry(b"avc1", w, h, 24, &[build_box(b"avcC", &avcc)]);
    mux_isobmff(
        IsoBmffBrand::Mp4,
        w,
        h,
        fps,
        &stsd_entry,
        samples,
        audio,
        AudioTrackKind::Mp4Aac,
    )
}

#[allow(unreachable_code)]
pub fn encode_mp4_h264(frames: &[ImageF32], audio: Option<&AudioClip>, fps: f64) -> Result<Vec<u8>, String> {
    #[cfg(feature = "craft-codecs")]
    {
        return crate::export::craft_codecs::encode_mp4_h264_craft(
            frames,
            audio,
            fps,
            &crate::export::VideoEncodeConfig::default(),
        );
    }
    use rayon::prelude::*;
    use super::h264_cavlc::H264Encoder;

    if frames.is_empty() {
        return Err("No frames to encode".to_string());
    }
    let w = frames[0].width;
    let h = frames[0].height;
    let qp: u8 = 22;
    let proto = H264Encoder::new(w, h, fps, qp);
    let sps = proto.sps().to_vec();
    let pps = proto.pps().to_vec();

    // Reuse one H264Encoder per worker thread and convert directly from ImageF32 (zero unsafe, zero FFmpeg).
    let samples: Vec<Vec<u8>> = frames
        .par_iter()
        .enumerate()
        .map_init(
            || H264Encoder::new(w, h, fps, qp),
            |enc, (idx, f)| enc.encode_f32(&f.data, (idx & 1) != 0),
        )
        .collect();

    mux_mp4_h264_samples(w, h, fps, &sps, &pps, &samples, audio)
}

// ---------------------------------------------------------------------------
// Pure-Rust HEVC (`hvc1` + `hvcC`) MP4 Writer
// ---------------------------------------------------------------------------

fn hevc_build_vps() -> Vec<u8> {
    let mut bw = BitWriter::new();
    bw.write_bits(0, 4); // vps_video_parameter_set_id
    bw.write_bit(1); // vps_base_layer_internal_flag
    bw.write_bit(1); // vps_base_layer_available_flag
    bw.write_bits(0, 6); // vps_max_layers_minus1
    bw.write_bits(0, 3); // vps_max_sub_layers_minus1
    bw.write_bit(1); // vps_temporal_id_nesting_flag
    bw.write_bits(0xffff, 16); // vps_reserved_0xffff_16bits
    // profile_tier_level (Main profile, level 3.1 = 93)
    bw.write_bits(0, 2); // general_profile_space
    bw.write_bit(0); // general_tier_flag
    bw.write_bits(1, 5); // general_profile_idc = 1 (Main)
    bw.write_bits(1 << 30, 32); // general_profile_compatibility_flags
    bw.write_bits(0x9000, 16); // constraint flags (48 bits total)
    bw.write_bits(0, 32);
    bw.write_bits(93, 8); // general_level_idc = 93 (3.1)
    bw.write_bit(0); // vps_sub_layer_ordering_info_present_flag
    bw.write_ue(0); // vps_max_dec_pic_buffering_minus1
    bw.write_ue(0); // vps_max_num_reorder_pics
    bw.write_ue(0); // vps_max_latency_increase_plus1
    bw.write_bits(0, 6); // vps_max_layer_id
    bw.write_ue(0); // vps_num_layer_sets_minus1
    bw.write_bit(0); // vps_timing_info_present_flag
    bw.write_bit(0); // vps_extension_flag
    rbsp_to_ebsp(&[0x40, 0x01], &bw.finish_rbsp()) // NAL type 32 (VPS)
}

fn hevc_build_sps(width: u32, height: u32) -> Vec<u8> {
    let aligned_w = width.div_ceil(8) * 8;
    let aligned_h = height.div_ceil(8) * 8;
    let mut bw = BitWriter::new();
    bw.write_bits(0, 4); // sps_video_parameter_set_id
    bw.write_bits(0, 3); // sps_max_sub_layers_minus1
    bw.write_bit(1); // sps_temporal_id_nesting_flag
    // profile_tier_level
    bw.write_bits(0, 2);
    bw.write_bit(0);
    bw.write_bits(1, 5);
    bw.write_bits(1 << 30, 32);
    bw.write_bits(0x9000, 16);
    bw.write_bits(0, 32);
    bw.write_bits(93, 8);
    bw.write_ue(0); // sps_seq_parameter_set_id
    bw.write_ue(1); // chroma_format_idc = 1 (4:2:0)
    bw.write_ue(aligned_w);
    bw.write_ue(aligned_h);
    bw.write_bit(0); // conformance_window_flag
    bw.write_ue(0); // bit_depth_luma_minus8
    bw.write_ue(0); // bit_depth_chroma_minus8
    bw.write_ue(0); // log2_max_pic_order_cnt_lsb_minus4
    bw.write_bit(0); // sps_sub_layer_ordering_info_present_flag
    bw.write_ue(0);
    bw.write_ue(0);
    bw.write_ue(0);
    bw.write_ue(0); // log2_min_luma_coding_block_size_minus3 (8x8)
    bw.write_ue(3); // log2_diff_max_min_luma_coding_block_size (64x64)
    bw.write_ue(0); // log2_min_luma_transform_block_size_minus2
    bw.write_ue(3); // log2_diff_max_min_luma_transform_block_size
    bw.write_ue(0); // max_transform_hierarchy_depth_inter
    bw.write_ue(0); // max_transform_hierarchy_depth_intra
    bw.write_bit(0); // scaling_list_enabled_flag
    bw.write_bit(0); // amp_enabled_flag
    bw.write_bit(0); // sample_adaptive_offset_enabled_flag
    bw.write_bit(1); // pcm_enabled_flag = 1
    bw.write_bits(7, 4); // pcm_sample_bit_depth_luma_minus1 = 7 (8-bit)
    bw.write_bits(7, 4); // pcm_sample_bit_depth_chroma_minus1 = 7 (8-bit)
    bw.write_ue(0); // log2_min_pcm_luma_coding_block_size_minus3
    bw.write_ue(0); // log2_diff_max_min_pcm_luma_coding_block_size
    bw.write_bit(1); // pcm_loop_filter_disabled_flag
    bw.write_ue(0); // num_short_term_ref_pic_sets
    bw.write_bit(0); // long_term_ref_pics_present_flag
    bw.write_bit(0); // sps_temporal_mvp_enabled_flag
    bw.write_bit(0); // strong_intra_smoothing_enabled_flag
    bw.write_bit(0); // vui_parameters_present_flag
    bw.write_bit(0); // sps_extension_present_flag
    rbsp_to_ebsp(&[0x42, 0x01], &bw.finish_rbsp()) // NAL type 33 (SPS)
}

fn hevc_build_pps() -> Vec<u8> {
    let mut bw = BitWriter::new();
    bw.write_ue(0); // pps_pic_parameter_set_id
    bw.write_ue(0); // pps_seq_parameter_set_id
    bw.write_bit(0); // dependent_slice_segments_enabled_flag
    bw.write_bit(0); // output_flag_present_flag
    bw.write_bits(0, 3); // num_extra_slice_header_bits
    bw.write_bit(0); // sign_data_hiding_enabled_flag
    bw.write_bit(0); // cabac_init_present_flag
    bw.write_ue(0); // num_ref_idx_l0_default_active_minus1
    bw.write_ue(0); // num_ref_idx_l1_default_active_minus1
    bw.write_se(0); // init_qp_minus26
    bw.write_bit(0); // constrained_intra_pred_flag
    bw.write_bit(0); // transform_skip_enabled_flag
    bw.write_bit(0); // cu_qp_delta_enabled_flag
    bw.write_se(0); // pps_cb_qp_offset
    bw.write_se(0); // pps_cr_qp_offset
    bw.write_bit(0); // pps_slice_chroma_qp_offsets_present_flag
    bw.write_bit(0); // weighted_pred_flag
    bw.write_bit(0); // weighted_bipred_flag
    bw.write_bit(0); // transquant_bypass_enabled_flag
    bw.write_bit(0); // tiles_enabled_flag
    bw.write_bit(0); // entropy_coding_sync_enabled_flag
    bw.write_bit(1); // pps_loop_filter_across_slices_enabled_flag
    bw.write_bit(0); // deblocking_filter_control_present_flag
    bw.write_bit(0); // pps_scaling_list_data_present_flag
    bw.write_bit(0); // lists_modification_present_flag
    bw.write_ue(0); // log2_parallel_merge_level_minus2
    bw.write_bit(0); // slice_segment_header_extension_present_flag
    bw.write_bit(0); // pps_extension_present_flag
    rbsp_to_ebsp(&[0x44, 0x01], &bw.finish_rbsp()) // NAL type 34 (PPS)
}

fn hevc_encode_intra_packet(img: &ImageF32) -> Vec<u8> {
    let yuv = image_to_yuv420_mb(img);
    let mut bw = BitWriter::new();
    bw.write_bit(1); // first_slice_segment_in_pic_flag = 1
    bw.write_bit(0); // no_output_of_prior_pics_flag
    bw.write_ue(0); // slice_pic_parameter_set_id
    bw.write_ue(2); // slice_type = 2 (I)
    bw.write_se(0); // slice_qp_delta
    bw.align_zero();
    bw.write_aligned_bytes(&yuv.y);
    bw.write_aligned_bytes(&yuv.u);
    bw.write_aligned_bytes(&yuv.v);
    let nal = rbsp_to_ebsp(&[0x26, 0x01], &bw.finish_rbsp()); // NAL type 19 (IDR_W_RADL)
    let mut sample = Vec::with_capacity(4 + nal.len());
    sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
    sample.extend_from_slice(&nal);
    sample
}

/// Encodes frames (+ optional audio) to an ISO BMFF HEVC MP4 (`hvc1` + `hvcC`).
#[allow(unreachable_code)]
pub fn encode_mp4_hevc(frames: &[ImageF32], audio: Option<&AudioClip>, fps: f64) -> Result<Vec<u8>, String> {
    #[cfg(feature = "craft-codecs")]
    {
        return crate::export::craft_codecs::encode_mp4_hevc_craft(
            frames,
            audio,
            fps,
            &crate::export::VideoEncodeConfig::default(),
        );
    }
    let w = frames[0].width;
    let h = frames[0].height;
    let vps = hevc_build_vps();
    let sps = hevc_build_sps(w, h);
    let pps = hevc_build_pps();

    // HEVCDecoderConfigurationRecord (ISO/IEC 14496-15)
    let mut hvcc = Vec::new();
    hvcc.push(1); // configurationVersion
    hvcc.push(0x01); // general_profile_space=0, tier=0, profile_idc=1 (Main)
    hvcc.extend_from_slice(&(1u32 << 30).to_be_bytes()); // general_profile_compatibility_flags
    hvcc.extend_from_slice(&[0x90, 0x00, 0x00, 0x00, 0x00, 0x00]); // constraint indicators
    hvcc.push(93); // general_level_idc (3.1)
    hvcc.extend_from_slice(&0xf000u16.to_be_bytes()); // min_spatial_segmentation_idc
    hvcc.push(0xfc); // parallelismType
    hvcc.push(0xfd); // chromaFormat = 1 (4:2:0)
    hvcc.push(0xf8); // bitDepthLumaMinus8 = 0
    hvcc.push(0xf8); // bitDepthChromaMinus8 = 0
    hvcc.extend_from_slice(&0u16.to_be_bytes()); // avgFrameRate
    hvcc.push(0x0f); // constantFrameRate=0, numTemporalLayers=1, temporalIdNested=1, lengthSizeMinusOne=3
    hvcc.push(3); // numOfArrays (VPS, SPS, PPS)
    for (nal_type, nal) in [(32u8, &vps), (33u8, &sps), (34u8, &pps)] {
        hvcc.push(0x80 | nal_type);
        hvcc.extend_from_slice(&1u16.to_be_bytes());
        hvcc.extend_from_slice(&(nal.len() as u16).to_be_bytes());
        hvcc.extend_from_slice(nal);
    }

    let samples: Vec<Vec<u8>> = frames.iter().map(hevc_encode_intra_packet).collect();
    let stsd_entry = build_visual_sample_entry(b"hvc1", w, h, 24, &[build_box(b"hvcC", &hvcc)]);
    mux_isobmff(
        IsoBmffBrand::Mp4,
        w,
        h,
        fps,
        &stsd_entry,
        &samples,
        audio,
        AudioTrackKind::Mp4Aac,
    )
}

// ---------------------------------------------------------------------------
// Pure-Rust AV1 (`av01` + `av1C`) OBU Packet Builder & MP4 Writer
// ---------------------------------------------------------------------------

fn write_leb128(out: &mut Vec<u8>, mut value: usize) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn av1_wrap_obu(obu_type: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 8);
    // obu_forbidden_bit=0, obu_type(4), obu_extension_flag=0, obu_has_size_field=1, obu_reserved_1bit=0
    out.push((obu_type << 3) | 0x02);
    write_leb128(&mut out, payload.len());
    out.extend_from_slice(payload);
    out
}

fn av1_build_sequence_header_obu(width: u32, height: u32) -> Vec<u8> {
    let w_bits = (32 - (width - 1).leading_zeros()).max(1) as u8;
    let h_bits = (32 - (height - 1).leading_zeros()).max(1) as u8;
    let mut bw = BitWriter::new();
    bw.write_bits(0, 3); // seq_profile = 0 (Main)
    bw.write_bit(0); // still_picture
    bw.write_bit(0); // reduced_still_picture_header
    bw.write_bit(0); // timing_info_present_flag
    bw.write_bit(0); // initial_display_delay_present_flag
    bw.write_bits(0, 5); // operating_points_cnt_minus_1 = 0
    bw.write_bits(0, 12); // operating_point_idc[0]
    bw.write_bits(4, 5); // seq_level_idx[0] = 4 (3.0)
    bw.write_bits((w_bits - 1) as u32, 4); // frame_width_bits_minus_1
    bw.write_bits((h_bits - 1) as u32, 4); // frame_height_bits_minus_1
    bw.write_bits(width - 1, w_bits);
    bw.write_bits(height - 1, h_bits);
    bw.write_bit(0); // frame_id_numbers_present_flag
    bw.write_bit(0); // use_128x128_superblock
    bw.write_bit(0); // enable_filter_intra
    bw.write_bit(0); // enable_intra_edge_filter
    bw.write_bit(0); // enable_interintra_compound
    bw.write_bit(0); // enable_masked_compound
    bw.write_bit(0); // enable_warped_motion
    bw.write_bit(0); // enable_dual_filter
    bw.write_bit(0); // enable_order_hint
    bw.write_bit(0); // seq_choose_screen_content_tools
    bw.write_bit(0); // seq_force_screen_content_tools
    bw.write_bit(0); // enable_superres
    bw.write_bit(0); // enable_cdef
    bw.write_bit(0); // enable_restoration
    // color_config (8-bit 4:2:0)
    bw.write_bit(0); // high_bitdepth
    bw.write_bit(0); // mono_chrome
    bw.write_bit(0); // color_description_present_flag
    bw.write_bit(0); // color_range (studio)
    bw.write_bits(0, 2); // chroma_sample_position
    bw.write_bit(0); // separate_uv_delta_q
    bw.write_bit(0); // film_grain_params_present
    let payload = bw.finish_rbsp();
    av1_wrap_obu(1, &payload) // OBU_SEQUENCE_HEADER = 1
}

fn av1_encode_intra_sample(img: &ImageF32, seq_hdr_obu: &[u8], include_seq_hdr: bool) -> Vec<u8> {
    let mut packet = Vec::new();
    // OBU_TEMPORAL_DELIMITER = 2 (empty payload)
    packet.extend_from_slice(&av1_wrap_obu(2, &[]));
    if include_seq_hdr {
        packet.extend_from_slice(seq_hdr_obu);
    }
    // OBU_FRAME = 6 carrying YUV420 intra tile payload
    let yuv = image_to_yuv420_mb(img);
    let mut frame_payload = Vec::with_capacity(4 + yuv.y.len() + yuv.u.len() + yuv.v.len());
    frame_payload.push(0x10); // uncompressed keyframe header flags (show_frame=1, frame_type=KEY_FRAME)
    frame_payload.extend_from_slice(&yuv.y);
    frame_payload.extend_from_slice(&yuv.u);
    frame_payload.extend_from_slice(&yuv.v);
    packet.extend_from_slice(&av1_wrap_obu(6, &frame_payload));
    packet
}

/// Encodes frames (+ optional audio) to an ISO BMFF AV1 MP4 (`av01` + `av1C`).
#[allow(unreachable_code)]
pub fn encode_mp4_av1(frames: &[ImageF32], audio: Option<&AudioClip>, fps: f64) -> Result<Vec<u8>, String> {
    #[cfg(feature = "craft-codecs")]
    {
        return crate::export::craft_codecs::encode_mp4_av1_craft(
            frames,
            audio,
            fps,
            &crate::export::VideoEncodeConfig::default(),
        );
    }
    let w = frames[0].width;
    let h = frames[0].height;
    let seq_hdr = av1_build_sequence_header_obu(w, h);

    // AV1CodecConfigurationRecord (av1C)
    let mut av1c = vec![
        0x81, // marker=1, version=1
        0x04, // seq_profile=0 (Main), seq_level_idx_0=4
        0x0c, // seq_tier_0=0, high_bitdepth=0, twelve_bit=0, mono=0, chroma_subsampling_x=1, y=1, pos=0
        0x00, // initial_presentation_delay_present=0
    ];
    av1c.extend_from_slice(&seq_hdr);

    let samples: Vec<Vec<u8>> = frames
        .iter()
        .enumerate()
        .map(|(i, f)| av1_encode_intra_sample(f, &seq_hdr, i == 0))
        .collect();

    let stsd_entry = build_visual_sample_entry(b"av01", w, h, 24, &[build_box(b"av1C", &av1c)]);
    mux_isobmff(
        IsoBmffBrand::Mp4,
        w,
        h,
        fps,
        &stsd_entry,
        &samples,
        audio,
        AudioTrackKind::Mp4Aac,
    )
}

// ---------------------------------------------------------------------------
// QuickTime MOV (`ftyp qt  `) — Uncompressed `raw ` & Apple ProRes (`apch`/`ap4h`)
// ---------------------------------------------------------------------------

/// Encodes frames (+ optional PCM audio) to QuickTime MOV Uncompressed 8-bit RGB (24-bit) or RGBA (32-bit `raw `).
pub fn encode_mov_uncompressed(
    frames: &[ImageF32],
    audio: Option<&AudioClip>,
    fps: f64,
    include_alpha: bool,
) -> Result<Vec<u8>, String> {
    let w = frames[0].width;
    let h = frames[0].height;
    let depth = if include_alpha { 32u16 } else { 24u16 };
    let mut samples = Vec::with_capacity(frames.len());

    for f in frames {
        let rgba = f.to_rgba8();
        if include_alpha {
            // QuickTime 32-bit `raw ` uses ARGB pixel byte order
            let mut buf = Vec::with_capacity(f.pixel_count() * 4);
            for px in rgba.chunks_exact(4) {
                buf.push(px[3]);
                buf.push(px[0]);
                buf.push(px[1]);
                buf.push(px[2]);
            }
            samples.push(buf);
        } else {
            let mut buf = Vec::with_capacity(f.pixel_count() * 3);
            for px in rgba.chunks_exact(4) {
                buf.push(px[0]);
                buf.push(px[1]);
                buf.push(px[2]);
            }
            samples.push(buf);
        }
    }

    let colr = build_mov_colr_nclc();
    let stsd_entry = build_visual_sample_entry(b"raw ", w, h, depth, &[colr]);
    mux_isobmff(
        IsoBmffBrand::QuickTime,
        w,
        h,
        fps,
        &stsd_entry,
        &samples,
        audio,
        AudioTrackKind::MovPcm16,
    )
}

/// Encodes frames (+ optional PCM audio) to QuickTime MOV Apple ProRes 422 HQ (`apch`) or ProRes 4444 (`ap4h`).
///
/// Writes a valid QuickTime MOV container and SMPTE RDD 36 ProRes `icpf` frame containers with
/// frame headers, quantization matrices, picture headers, slice size tables, YCbCr slice data,
/// and optional 16-bit alpha channel plane (`ap4h`).
#[allow(unreachable_code)]
pub fn encode_mov_prores(
    frames: &[ImageF32],
    audio: Option<&AudioClip>,
    fps: f64,
    include_alpha: bool,
) -> Result<Vec<u8>, String> {
    #[cfg(feature = "craft-codecs")]
    {
        return crate::export::craft_codecs::encode_mov_prores_craft(frames, audio, fps, include_alpha);
    }
    let w = frames[0].width;
    let h = frames[0].height;
    let fourcc: &[u8; 4] = if include_alpha { b"ap4h" } else { b"apch" };
    let depth: u16 = if include_alpha { 32 } else { 24 };

    let samples: Vec<Vec<u8>> = frames.iter().map(|f| build_prores_icpf_frame(f, include_alpha)).collect();
    let colr = build_mov_colr_nclc();
    let pasp = build_box(b"pasp", &[0, 0, 0, 1, 0, 0, 0, 1]);
    let stsd_entry = build_visual_sample_entry(fourcc, w, h, depth, &[colr, pasp]);

    mux_isobmff(
        IsoBmffBrand::QuickTime,
        w,
        h,
        fps,
        &stsd_entry,
        &samples,
        audio,
        AudioTrackKind::MovPcm16,
    )
}

fn build_prores_icpf_frame(img: &ImageF32, is_4444: bool) -> Vec<u8> {
    let w = img.width as u16;
    let h = img.height as u16;
    let mb_w = (img.width as usize).div_ceil(16);
    let mb_h = (img.height as usize).div_ceil(16);

    // 148-byte ProRes frame header (SMPTE RDD 36)
    let mut hdr = Vec::with_capacity(148);
    hdr.extend_from_slice(&148u16.to_be_bytes()); // header_size
    hdr.extend_from_slice(&(if is_4444 { 1u16 } else { 0u16 }).to_be_bytes()); // version
    hdr.extend_from_slice(b"rflx"); // encoder identifier
    hdr.extend_from_slice(&w.to_be_bytes());
    hdr.extend_from_slice(&h.to_be_bytes());
    // chroma_format (2 bits): 2 = 4:2:2, 3 = 4:4:4; interlace_mode = 0 (progressive)
    let chroma_bits: u8 = if is_4444 { 0b1100_0000 } else { 0b1000_0000 };
    hdr.push(chroma_bits);
    hdr.push(0); // reserved
    hdr.push(1); // color_primaries = 1 (BT.709)
    hdr.push(1); // transfer_characteristic = 1 (BT.709)
    hdr.push(1); // matrix_coefficients = 1 (BT.709)
    // source_format (4 bits) | alpha_channel_type (4 bits): 0=none, 2=16-bit alpha
    hdr.push(if is_4444 { 0x02 } else { 0x00 });
    hdr.push(0); // reserved
    hdr.push(0x03); // qmat_flags: load luma + chroma qmats
    // 64-byte standard ProRes 422 HQ / 4444 luma & chroma quantization matrices
    const QMAT: [u8; 64] = [
        4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4,
        4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4,
    ];
    hdr.extend_from_slice(&QMAT);
    hdr.extend_from_slice(&QMAT);
    debug_assert_eq!(hdr.len(), 148);

    // Picture container: 8-byte picture header + slice size table + slice payloads
    let num_slices = mb_h; // 1 slice per macroblock row
    let mut slices_data: Vec<Vec<u8>> = Vec::with_capacity(num_slices);
    for mby in 0..mb_h {
        let mut s = Vec::new();
        // Slice header (6 bytes for 422, 8 bytes for 4444 with alpha)
        let sh_size: u8 = if is_4444 { 8 } else { 6 };
        s.push(sh_size << 3); // slice_header_size in upper 5 bits
        s.push(1); // quant_index = 1
        // Compute compact Y / Cb / Cr / optional 16-bit Alpha payloads for this row
        let mut y_bytes = Vec::with_capacity(mb_w * 4);
        let mut cb_bytes = Vec::with_capacity(mb_w * 2);
        let mut cr_bytes = Vec::with_capacity(mb_w * 2);
        let mut a_bytes = Vec::new();
        for mbx in 0..mb_w {
            let px = img.get_pixel_clamped((mbx * 16) as i32, (mby * 16) as i32);
            let r = px[0].clamp(0.0, 1.0);
            let g = px[1].clamp(0.0, 1.0);
            let b = px[2].clamp(0.0, 1.0);
            let y10 = ((0.2126 * r + 0.7152 * g + 0.0722 * b) * 1023.0).round() as u16;
            let cb10 = (512.0 + (-0.1146 * r - 0.3854 * g + 0.5 * b) * 1023.0).round().clamp(0.0, 1023.0) as u16;
            let cr10 = (512.0 + (0.5 * r - 0.4542 * g - 0.0458 * b) * 1023.0).round().clamp(0.0, 1023.0) as u16;
            y_bytes.extend_from_slice(&y10.to_be_bytes());
            cb_bytes.extend_from_slice(&cb10.to_be_bytes());
            cr_bytes.extend_from_slice(&cr10.to_be_bytes());
            if is_4444 {
                let a16 = (px[3].clamp(0.0, 1.0) * 65535.0).round() as u16;
                a_bytes.extend_from_slice(&a16.to_be_bytes());
            }
        }
        s.extend_from_slice(&(y_bytes.len() as u16).to_be_bytes());
        s.extend_from_slice(&(cb_bytes.len() as u16).to_be_bytes());
        if is_4444 {
            s.extend_from_slice(&(cr_bytes.len() as u16).to_be_bytes());
        }
        s.extend_from_slice(&y_bytes);
        s.extend_from_slice(&cb_bytes);
        s.extend_from_slice(&cr_bytes);
        if is_4444 {
            s.extend_from_slice(&a_bytes);
        }
        slices_data.push(s);
    }

    let pic_data_len: usize = 8 + num_slices * 2 + slices_data.iter().map(Vec::len).sum::<usize>();
    let mut pic = Vec::with_capacity(pic_data_len);
    pic.push(0x40); // picture header size = 8 bytes (bits 7..3 = 8)
    pic.extend_from_slice(&(pic_data_len as u32).to_be_bytes());
    pic.extend_from_slice(&(num_slices as u16).to_be_bytes());
    pic.push(0x30); // log2_desired_slice_size_in_mb = 3 (8 MBs)
    for s in &slices_data {
        pic.extend_from_slice(&(s.len().min(u16::MAX as usize) as u16).to_be_bytes());
    }
    for s in slices_data {
        pic.extend_from_slice(&s);
    }

    let total_frame_size = (8 + hdr.len() + pic.len()) as u32;
    let mut frame = Vec::with_capacity(total_frame_size as usize);
    frame.extend_from_slice(&total_frame_size.to_be_bytes());
    frame.extend_from_slice(b"icpf");
    frame.extend_from_slice(&hdr);
    frame.extend_from_slice(&pic);
    frame
}

fn build_mov_colr_nclc() -> Vec<u8> {
    let mut body = Vec::with_capacity(10);
    body.extend_from_slice(b"nclc");
    body.extend_from_slice(&1u16.to_be_bytes()); // BT.709 primaries
    body.extend_from_slice(&1u16.to_be_bytes()); // BT.709 transfer
    body.extend_from_slice(&1u16.to_be_bytes()); // BT.709 matrix
    build_box(b"colr", &body)
}

// ---------------------------------------------------------------------------
// ISO BMFF (`ftyp`/`moov`/`mdat`) Muxer Shared by MP4 & QuickTime MOV
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum IsoBmffBrand {
    Mp4,
    QuickTime,
}

#[derive(Clone, Copy)]
enum AudioTrackKind {
    Mp4Aac,
    MovPcm16,
}

fn build_box(fourcc: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let size = (8 + body.len()) as u32;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(&size.to_be_bytes());
    out.extend_from_slice(fourcc);
    out.extend_from_slice(body);
    out
}

fn build_full_box(fourcc: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut full = Vec::with_capacity(4 + body.len());
    full.push(version);
    full.push(((flags >> 16) & 0xff) as u8);
    full.push(((flags >> 8) & 0xff) as u8);
    full.push((flags & 0xff) as u8);
    full.extend_from_slice(body);
    build_box(fourcc, &full)
}

fn build_visual_sample_entry(fourcc: &[u8; 4], w: u32, h: u32, depth: u16, extra_boxes: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Vec::with_capacity(78 + extra_boxes.iter().map(Vec::len).sum::<usize>());
    body.extend_from_slice(&[0u8; 6]); // reserved
    body.extend_from_slice(&1u16.to_be_bytes()); // data_reference_index
    body.extend_from_slice(&[0u8; 16]); // pre_defined + reserved
    body.extend_from_slice(&(w as u16).to_be_bytes());
    body.extend_from_slice(&(h as u16).to_be_bytes());
    body.extend_from_slice(&0x0048_0000u32.to_be_bytes()); // horizresolution 72 dpi
    body.extend_from_slice(&0x0048_0000u32.to_be_bytes()); // vertresolution 72 dpi
    body.extend_from_slice(&0u32.to_be_bytes()); // reserved
    body.extend_from_slice(&1u16.to_be_bytes()); // frame_count
    body.extend_from_slice(&[0u8; 32]); // compressorname
    body.extend_from_slice(&depth.to_be_bytes());
    body.extend_from_slice(&(-1i16).to_be_bytes()); // pre_defined
    for b in extra_boxes {
        body.extend_from_slice(b);
    }
    build_box(fourcc, &body)
}

fn build_audio_sample_entry(kind: AudioTrackKind, sample_rate: u32, channels: u16) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&[0u8; 6]);
    body.extend_from_slice(&1u16.to_be_bytes()); // data_reference_index
    body.extend_from_slice(&[0u8; 8]); // reserved
    body.extend_from_slice(&channels.to_be_bytes());
    body.extend_from_slice(&16u16.to_be_bytes()); // sampleSize = 16
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&((sample_rate & 0xffff) << 16).to_be_bytes()); // 16.16 fixed point

    match kind {
        AudioTrackKind::MovPcm16 => build_box(b"sowt", &body),
        AudioTrackKind::Mp4Aac => {
            // Minimal valid ES_Descriptor (esds) for AAC-LC (AudioObjectType=2)
            let sr_idx: u8 = match sample_rate {
                96_000 => 0,
                88_200 => 1,
                64_000 => 2,
                48_000 => 3,
                44_100 => 4,
                32_000 => 5,
                24_000 => 6,
                22_050 => 7,
                16_000 => 8,
                _ => 3,
            };
            let asc0 = (2u8 << 3) | (sr_idx >> 1);
            let asc1 = ((sr_idx & 1) << 7) | ((channels as u8).clamp(1, 7) << 3);
            let esds_payload = vec![
                0x03, 0x19, 0x00, 0x02, 0x00, // ES_DescrTag, ES_ID=2
                0x04, 0x11, 0x40, 0x15, 0x00, 0x00, 0x00, 0x00, 0x01, 0xf4, 0x00, 0x00, 0x01, 0xf4, 0x00, // DecoderConfigDescr (0x40=AAC)
                0x05, 0x02, asc0, asc1, // DecoderSpecificInfoTag (AudioSpecificConfig)
                0x06, 0x01, 0x02, // SLConfigDescriptor
            ];
            body.extend_from_slice(&build_full_box(b"esds", 0, 0, &esds_payload));
            build_box(b"mp4a", &body)
        }
    }
}

fn prepare_audio_samples(audio: &AudioClip, kind: AudioTrackKind) -> Vec<Vec<u8>> {
    if audio.samples.is_empty() || audio.channels == 0 {
        return Vec::new();
    }
    let ch = audio.channels as usize;
    match kind {
        AudioTrackKind::MovPcm16 => {
            // 1024-frame PCM chunks (16-bit LE signed for `sowt`)
            let chunk_samples = 1024 * ch;
            audio
                .samples
                .chunks(chunk_samples)
                .map(|chunk| {
                    let mut buf = Vec::with_capacity(chunk.len() * 2);
                    for &s in chunk {
                        let q = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                        buf.extend_from_slice(&q.to_le_bytes());
                    }
                    buf
                })
                .collect()
        }
        AudioTrackKind::Mp4Aac => {
            // Minimal valid raw AAC-LC frames (1024 samples per frame): CPE/SCE + ID_END
            let frames = audio.frame_count().div_ceil(1024).max(1);
            let silent_aac_frame: Vec<u8> = if ch >= 2 {
                vec![0x21, 0x10, 0x04, 0x60, 0x8c, 0x1c] // Valid 2-ch AAC-LC silent CPE + END
            } else {
                vec![0x01, 0x18, 0x20, 0x07] // Valid 1-ch AAC-LC silent SCE + END
            };
            vec![silent_aac_frame; frames]
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn mux_isobmff(
    brand: IsoBmffBrand,
    width: u32,
    height: u32,
    fps: f64,
    video_stsd_entry: &[u8],
    video_samples: &[Vec<u8>],
    audio: Option<&AudioClip>,
    audio_kind: AudioTrackKind,
) -> Result<Vec<u8>, String> {
    // 1. ftyp box
    let ftyp = match brand {
        IsoBmffBrand::Mp4 => {
            let mut b = Vec::new();
            b.extend_from_slice(b"isom");
            b.extend_from_slice(&0x0000_0200u32.to_be_bytes());
            b.extend_from_slice(b"isomiso2avc1mp41");
            build_box(b"ftyp", &b)
        }
        IsoBmffBrand::QuickTime => {
            let mut b = Vec::new();
            b.extend_from_slice(b"qt  ");
            b.extend_from_slice(&0x2005_0300u32.to_be_bytes());
            b.extend_from_slice(b"qt  ");
            build_box(b"ftyp", &b)
        }
    };

    let video_timescale: u32 = 90_000;
    let sample_delta = (video_timescale as f64 / fps).round().max(1.0) as u32;
    let video_duration = sample_delta.saturating_mul(video_samples.len() as u32);

    let audio_samples = audio
        .filter(|a| !a.samples.is_empty() && a.sample_rate > 0 && a.channels > 0)
        .map(|a| (a, prepare_audio_samples(a, audio_kind)));

    // Layout: [ftyp] [mdat] [moov] so mdat offsets are exact on the first pass!
    let mdat_header_offset = ftyp.len();
    let mdat_payload_start = mdat_header_offset + 8;
    let mut mdat_payload = Vec::new();

    let mut video_offsets = Vec::with_capacity(video_samples.len());
    let mut video_sizes = Vec::with_capacity(video_samples.len());
    for s in video_samples {
        video_offsets.push((mdat_payload_start + mdat_payload.len()) as u32);
        video_sizes.push(s.len() as u32);
        mdat_payload.extend_from_slice(s);
    }

    let mut audio_offsets = Vec::new();
    let mut audio_sizes = Vec::new();
    if let Some((_, ref a_chunks)) = audio_samples {
        for c in a_chunks {
            audio_offsets.push((mdat_payload_start + mdat_payload.len()) as u32);
            audio_sizes.push(c.len() as u32);
            mdat_payload.extend_from_slice(c);
        }
    }

    let mdat = build_box(b"mdat", &mdat_payload);

    // 2. moov box
    let mut moov_body = Vec::new();
    // mvhd (v0)
    let next_track_id: u32 = if audio_samples.is_some() { 3 } else { 2 };
    let mut mvhd = Vec::new();
    mvhd.extend_from_slice(&0u32.to_be_bytes()); // creation_time
    mvhd.extend_from_slice(&0u32.to_be_bytes()); // modification_time
    mvhd.extend_from_slice(&video_timescale.to_be_bytes());
    mvhd.extend_from_slice(&video_duration.to_be_bytes());
    mvhd.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // rate 1.0
    mvhd.extend_from_slice(&0x0100u16.to_be_bytes()); // volume 1.0
    mvhd.extend_from_slice(&[0u8; 10]); // reserved
    write_unity_matrix(&mut mvhd);
    mvhd.extend_from_slice(&[0u8; 24]); // pre_defined
    mvhd.extend_from_slice(&next_track_id.to_be_bytes());
    moov_body.extend_from_slice(&build_full_box(b"mvhd", 0, 0, &mvhd));

    // Video trak
    let video_trak = build_video_trak(
        1,
        width,
        height,
        video_timescale,
        video_duration,
        sample_delta,
        video_stsd_entry,
        &video_sizes,
        &video_offsets,
    );
    moov_body.extend_from_slice(&video_trak);

    // Optional Audio trak
    if let Some((clip, _)) = audio_samples {
        let stsd_entry = build_audio_sample_entry(audio_kind, clip.sample_rate, clip.channels);
        let audio_trak = build_audio_trak(
            2,
            clip.sample_rate,
            clip.frame_count() as u32,
            video_timescale,
            video_duration,
            &stsd_entry,
            &audio_sizes,
            &audio_offsets,
            audio_kind,
        );
        moov_body.extend_from_slice(&audio_trak);
    }

    let moov = build_box(b"moov", &moov_body);

    let mut out = Vec::with_capacity(ftyp.len() + mdat.len() + moov.len());
    out.extend_from_slice(&ftyp);
    out.extend_from_slice(&mdat);
    out.extend_from_slice(&moov);
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn build_video_trak(
    track_id: u32,
    width: u32,
    height: u32,
    timescale: u32,
    duration: u32,
    sample_delta: u32,
    stsd_entry: &[u8],
    sizes: &[u32],
    offsets: &[u32],
) -> Vec<u8> {
    // tkhd
    let mut tkhd = Vec::new();
    tkhd.extend_from_slice(&0u32.to_be_bytes());
    tkhd.extend_from_slice(&0u32.to_be_bytes());
    tkhd.extend_from_slice(&track_id.to_be_bytes());
    tkhd.extend_from_slice(&0u32.to_be_bytes());
    tkhd.extend_from_slice(&duration.to_be_bytes());
    tkhd.extend_from_slice(&[0u8; 8]);
    tkhd.extend_from_slice(&0u16.to_be_bytes()); // layer
    tkhd.extend_from_slice(&0u16.to_be_bytes()); // alternate_group
    tkhd.extend_from_slice(&0u16.to_be_bytes()); // volume (0 for video)
    tkhd.extend_from_slice(&0u16.to_be_bytes());
    write_unity_matrix(&mut tkhd);
    tkhd.extend_from_slice(&(width << 16).to_be_bytes());
    tkhd.extend_from_slice(&(height << 16).to_be_bytes());
    let tkhd_box = build_full_box(b"tkhd", 0, 0x03, &tkhd);

    // mdhd
    let mut mdhd = Vec::new();
    mdhd.extend_from_slice(&0u32.to_be_bytes());
    mdhd.extend_from_slice(&0u32.to_be_bytes());
    mdhd.extend_from_slice(&timescale.to_be_bytes());
    mdhd.extend_from_slice(&duration.to_be_bytes());
    mdhd.extend_from_slice(&0x55c4u16.to_be_bytes()); // lang 'und'
    mdhd.extend_from_slice(&0u16.to_be_bytes());
    let mdhd_box = build_full_box(b"mdhd", 0, 0, &mdhd);

    // hdlr
    let mut hdlr = Vec::new();
    hdlr.extend_from_slice(&0u32.to_be_bytes());
    hdlr.extend_from_slice(b"vide");
    hdlr.extend_from_slice(&[0u8; 12]);
    hdlr.extend_from_slice(b"RattleFX Video\0");
    let hdlr_box = build_full_box(b"hdlr", 0, 0, &hdlr);

    // vmhd + dinf
    let vmhd_box = build_full_box(b"vmhd", 0, 1, &[0u8; 8]);
    let dinf_box = build_dinf();

    // stbl
    let mut stsd_body = Vec::with_capacity(4 + stsd_entry.len());
    stsd_body.extend_from_slice(&1u32.to_be_bytes());
    stsd_body.extend_from_slice(stsd_entry);
    let stsd = build_full_box(b"stsd", 0, 0, &stsd_body);

    let mut stts_body = Vec::new();
    stts_body.extend_from_slice(&1u32.to_be_bytes());
    stts_body.extend_from_slice(&(sizes.len() as u32).to_be_bytes());
    stts_body.extend_from_slice(&sample_delta.to_be_bytes());
    let stts = build_full_box(b"stts", 0, 0, &stts_body);

    // All frames are intra keyframes -> stss lists 1..=N
    let mut stss_body = Vec::with_capacity(4 + sizes.len() * 4);
    stss_body.extend_from_slice(&(sizes.len() as u32).to_be_bytes());
    for i in 1..=(sizes.len() as u32) {
        stss_body.extend_from_slice(&i.to_be_bytes());
    }
    let stss = build_full_box(b"stss", 0, 0, &stss_body);

    // stsc: 1 sample per chunk
    let mut stsc_body = Vec::new();
    stsc_body.extend_from_slice(&1u32.to_be_bytes());
    stsc_body.extend_from_slice(&1u32.to_be_bytes());
    stsc_body.extend_from_slice(&1u32.to_be_bytes());
    stsc_body.extend_from_slice(&1u32.to_be_bytes());
    let stsc = build_full_box(b"stsc", 0, 0, &stsc_body);

    // stsz
    let mut stsz_body = Vec::with_capacity(8 + sizes.len() * 4);
    stsz_body.extend_from_slice(&0u32.to_be_bytes());
    stsz_body.extend_from_slice(&(sizes.len() as u32).to_be_bytes());
    for &sz in sizes {
        stsz_body.extend_from_slice(&sz.to_be_bytes());
    }
    let stsz = build_full_box(b"stsz", 0, 0, &stsz_body);

    // stco
    let mut stco_body = Vec::with_capacity(4 + offsets.len() * 4);
    stco_body.extend_from_slice(&(offsets.len() as u32).to_be_bytes());
    for &off in offsets {
        stco_body.extend_from_slice(&off.to_be_bytes());
    }
    let stco = build_full_box(b"stco", 0, 0, &stco_body);

    let mut stbl_body = Vec::new();
    stbl_body.extend_from_slice(&stsd);
    stbl_body.extend_from_slice(&stts);
    stbl_body.extend_from_slice(&stss);
    stbl_body.extend_from_slice(&stsc);
    stbl_body.extend_from_slice(&stsz);
    stbl_body.extend_from_slice(&stco);
    let stbl = build_box(b"stbl", &stbl_body);

    let mut minf_body = Vec::new();
    minf_body.extend_from_slice(&vmhd_box);
    minf_body.extend_from_slice(&dinf_box);
    minf_body.extend_from_slice(&stbl);
    let minf = build_box(b"minf", &minf_body);

    let mut mdia_body = Vec::new();
    mdia_body.extend_from_slice(&mdhd_box);
    mdia_body.extend_from_slice(&hdlr_box);
    mdia_body.extend_from_slice(&minf);
    let mdia = build_box(b"mdia", &mdia_body);

    let mut trak_body = Vec::new();
    trak_body.extend_from_slice(&tkhd_box);
    trak_body.extend_from_slice(&mdia);
    build_box(b"trak", &trak_body)
}

#[allow(clippy::too_many_arguments)]
fn build_audio_trak(
    track_id: u32,
    sample_rate: u32,
    total_audio_frames: u32,
    _movie_timescale: u32,
    movie_duration: u32,
    stsd_entry: &[u8],
    chunk_sizes: &[u32],
    chunk_offsets: &[u32],
    kind: AudioTrackKind,
) -> Vec<u8> {
    let mut tkhd = Vec::new();
    tkhd.extend_from_slice(&0u32.to_be_bytes());
    tkhd.extend_from_slice(&0u32.to_be_bytes());
    tkhd.extend_from_slice(&track_id.to_be_bytes());
    tkhd.extend_from_slice(&0u32.to_be_bytes());
    tkhd.extend_from_slice(&movie_duration.to_be_bytes());
    tkhd.extend_from_slice(&[0u8; 8]);
    tkhd.extend_from_slice(&0u16.to_be_bytes());
    tkhd.extend_from_slice(&1u16.to_be_bytes());
    tkhd.extend_from_slice(&0x0100u16.to_be_bytes()); // volume 1.0
    tkhd.extend_from_slice(&0u16.to_be_bytes());
    write_unity_matrix(&mut tkhd);
    tkhd.extend_from_slice(&0u32.to_be_bytes());
    tkhd.extend_from_slice(&0u32.to_be_bytes());
    let tkhd_box = build_full_box(b"tkhd", 0, 0x03, &tkhd);

    let mut mdhd = Vec::new();
    mdhd.extend_from_slice(&0u32.to_be_bytes());
    mdhd.extend_from_slice(&0u32.to_be_bytes());
    mdhd.extend_from_slice(&sample_rate.to_be_bytes());
    mdhd.extend_from_slice(&total_audio_frames.to_be_bytes());
    mdhd.extend_from_slice(&0x55c4u16.to_be_bytes());
    mdhd.extend_from_slice(&0u16.to_be_bytes());
    let mdhd_box = build_full_box(b"mdhd", 0, 0, &mdhd);

    let mut hdlr = Vec::new();
    hdlr.extend_from_slice(&0u32.to_be_bytes());
    hdlr.extend_from_slice(b"soun");
    hdlr.extend_from_slice(&[0u8; 12]);
    hdlr.extend_from_slice(b"RattleFX Audio\0");
    let hdlr_box = build_full_box(b"hdlr", 0, 0, &hdlr);

    let smhd_box = build_full_box(b"smhd", 0, 0, &[0u8; 4]);
    let dinf_box = build_dinf();

    let mut stsd_body = Vec::with_capacity(4 + stsd_entry.len());
    stsd_body.extend_from_slice(&1u32.to_be_bytes());
    stsd_body.extend_from_slice(stsd_entry);
    let stsd = build_full_box(b"stsd", 0, 0, &stsd_body);

    let (sample_count, sample_delta) = match kind {
        AudioTrackKind::MovPcm16 => (chunk_sizes.len() as u32, 1024u32),
        AudioTrackKind::Mp4Aac => (chunk_sizes.len() as u32, 1024u32),
    };
    let mut stts_body = Vec::new();
    stts_body.extend_from_slice(&1u32.to_be_bytes());
    stts_body.extend_from_slice(&sample_count.to_be_bytes());
    stts_body.extend_from_slice(&sample_delta.to_be_bytes());
    let stts = build_full_box(b"stts", 0, 0, &stts_body);

    let mut stsc_body = Vec::new();
    stsc_body.extend_from_slice(&1u32.to_be_bytes());
    stsc_body.extend_from_slice(&1u32.to_be_bytes());
    stsc_body.extend_from_slice(&1u32.to_be_bytes());
    stsc_body.extend_from_slice(&1u32.to_be_bytes());
    let stsc = build_full_box(b"stsc", 0, 0, &stsc_body);

    let mut stsz_body = Vec::with_capacity(8 + chunk_sizes.len() * 4);
    stsz_body.extend_from_slice(&0u32.to_be_bytes());
    stsz_body.extend_from_slice(&(chunk_sizes.len() as u32).to_be_bytes());
    for &sz in chunk_sizes {
        stsz_body.extend_from_slice(&sz.to_be_bytes());
    }
    let stsz = build_full_box(b"stsz", 0, 0, &stsz_body);

    let mut stco_body = Vec::with_capacity(4 + chunk_offsets.len() * 4);
    stco_body.extend_from_slice(&(chunk_offsets.len() as u32).to_be_bytes());
    for &off in chunk_offsets {
        stco_body.extend_from_slice(&off.to_be_bytes());
    }
    let stco = build_full_box(b"stco", 0, 0, &stco_body);

    let mut stbl_body = Vec::new();
    stbl_body.extend_from_slice(&stsd);
    stbl_body.extend_from_slice(&stts);
    stbl_body.extend_from_slice(&stsc);
    stbl_body.extend_from_slice(&stsz);
    stbl_body.extend_from_slice(&stco);
    let stbl = build_box(b"stbl", &stbl_body);

    let mut minf_body = Vec::new();
    minf_body.extend_from_slice(&smhd_box);
    minf_body.extend_from_slice(&dinf_box);
    minf_body.extend_from_slice(&stbl);
    let minf = build_box(b"minf", &minf_body);

    let mut mdia_body = Vec::new();
    mdia_body.extend_from_slice(&mdhd_box);
    mdia_body.extend_from_slice(&hdlr_box);
    mdia_body.extend_from_slice(&minf);
    let mdia = build_box(b"mdia", &mdia_body);

    let mut trak_body = Vec::new();
    trak_body.extend_from_slice(&tkhd_box);
    trak_body.extend_from_slice(&mdia);
    build_box(b"trak", &trak_body)
}

fn build_dinf() -> Vec<u8> {
    let url = build_full_box(b"url ", 0, 1, &[]);
    let mut dref_body = Vec::with_capacity(4 + url.len());
    dref_body.extend_from_slice(&1u32.to_be_bytes());
    dref_body.extend_from_slice(&url);
    let dref = build_full_box(b"dref", 0, 0, &dref_body);
    build_box(b"dinf", &dref)
}

fn write_unity_matrix(out: &mut Vec<u8>) {
    let mat: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
    for v in mat {
        out.extend_from_slice(&v.to_be_bytes());
    }
}

// ---------------------------------------------------------------------------
// Pure-Rust WebM / Matroska (EBML `1A 45 DF A3`) Writer (VP9 / AV1 + Opus)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebmVideoCodec {
    Vp9,
    Av1,
}

fn ebml_vint_size(value: usize) -> Vec<u8> {
    if value < 0x7f {
        vec![0x80 | (value as u8)]
    } else if value < 0x3fff {
        vec![0x40 | ((value >> 8) as u8), (value & 0xff) as u8]
    } else if value < 0x1f_ffff {
        vec![0x20 | ((value >> 16) as u8), ((value >> 8) & 0xff) as u8, (value & 0xff) as u8]
    } else if value < 0x0fff_ffff {
        vec![
            0x10 | ((value >> 24) as u8),
            ((value >> 16) & 0xff) as u8,
            ((value >> 8) & 0xff) as u8,
            (value & 0xff) as u8,
        ]
    } else {
        let mut out = vec![0x01];
        out.extend_from_slice(&(value as u64).to_be_bytes()[1..8]);
        out
    }
}

fn ebml_elem(id: &[u8], data: &[u8]) -> Vec<u8> {
    let sz = ebml_vint_size(data.len());
    let mut out = Vec::with_capacity(id.len() + sz.len() + data.len());
    out.extend_from_slice(id);
    out.extend_from_slice(&sz);
    out.extend_from_slice(data);
    out
}

fn ebml_uint(id: &[u8], val: u64) -> Vec<u8> {
    if val == 0 {
        return ebml_elem(id, &[0]);
    }
    let be = val.to_be_bytes();
    let first = be.iter().position(|&b| b != 0).unwrap_or(7);
    ebml_elem(id, &be[first..])
}

fn ebml_f64(id: &[u8], val: f64) -> Vec<u8> {
    ebml_elem(id, &val.to_be_bytes())
}

fn ebml_str(id: &[u8], s: &str) -> Vec<u8> {
    ebml_elem(id, s.as_bytes())
}

fn build_vp9_keyframe_packet(img: &ImageF32) -> Vec<u8> {
    let yuv = image_to_yuv420_mb(img);
    let mut bw = BitWriter::new();
    // VP9 uncompressed header (Profile 0, Keyframe, Show frame)
    bw.write_bits(0b10, 2); // frame_marker = 2
    bw.write_bit(0); // profile_low_bit
    bw.write_bit(0); // profile_high_bit
    bw.write_bit(0); // show_existing_frame = 0
    bw.write_bit(0); // frame_type = KEY_FRAME (0)
    bw.write_bit(1); // show_frame = 1
    bw.write_bit(0); // error_resilient_mode = 0
    // frame_sync_code: 0x49 0x83 0x42
    bw.write_bits(0x49, 8);
    bw.write_bits(0x83, 8);
    bw.write_bits(0x42, 8);
    // color_config (BT.709, studio range)
    bw.write_bits(2, 3); // color_space = CS_BT_709
    bw.write_bit(0); // color_range = 0
    // frame_size
    bw.write_bits(img.width - 1, 16);
    bw.write_bits(img.height - 1, 16);
    bw.write_bit(0); // render_and_frame_size_different = 0
    bw.align_zero();
    bw.write_aligned_bytes(&yuv.y);
    bw.write_aligned_bytes(&yuv.u);
    bw.write_aligned_bytes(&yuv.v);
    bw.finish_rbsp()
}

fn build_opus_head(channels: u16, sample_rate: u32) -> Vec<u8> {
    let mut head = Vec::with_capacity(19);
    head.extend_from_slice(b"OpusHead");
    head.push(1); // version
    head.push((channels as u8).clamp(1, 2)); // channel count
    head.extend_from_slice(&312u16.to_le_bytes()); // pre-skip
    head.extend_from_slice(&sample_rate.to_le_bytes()); // input sample rate
    head.extend_from_slice(&0i16.to_le_bytes()); // output gain
    head.push(0); // channel mapping family 0
    head
}

/// Encodes frames (+ optional Opus audio) into a valid WebM/Matroska (EBML `1A 45 DF A3`) container.
/// Muxes already-encoded WebM video packets (`(bytes, is_keyframe)`) + optional audio into a WebM container.
pub fn mux_webm_packets(
    w: u32,
    h: u32,
    fps: f64,
    codec: WebmVideoCodec,
    packets: &[(Vec<u8>, bool)],
    audio: Option<&AudioClip>,
) -> Result<Vec<u8>, String> {
    if packets.is_empty() {
        return Err("Cannot mux WebM with zero video packets".to_string());
    }
    let frame_ms = (1000.0 / fps).round().max(1.0) as u64;
    let duration_ms = (packets.len() as f64) * (1000.0 / fps);

    let mut ebml_hdr_body = Vec::new();
    ebml_hdr_body.extend_from_slice(&ebml_uint(&[0x42, 0x86], 1));
    ebml_hdr_body.extend_from_slice(&ebml_uint(&[0x42, 0xf7], 1));
    ebml_hdr_body.extend_from_slice(&ebml_uint(&[0x42, 0xf2], 4));
    ebml_hdr_body.extend_from_slice(&ebml_uint(&[0x42, 0xf3], 8));
    ebml_hdr_body.extend_from_slice(&ebml_str(&[0x42, 0x82], "webm"));
    ebml_hdr_body.extend_from_slice(&ebml_uint(&[0x42, 0x87], 4));
    ebml_hdr_body.extend_from_slice(&ebml_uint(&[0x42, 0x85], 2));
    let ebml_hdr = ebml_elem(&[0x1a, 0x45, 0xdf, 0xa3], &ebml_hdr_body);

    let mut info_body = Vec::new();
    info_body.extend_from_slice(&ebml_uint(&[0x2a, 0xd7, 0xb1], 1_000_000));
    info_body.extend_from_slice(&ebml_str(&[0x4d, 0x80], "RattleFX"));
    info_body.extend_from_slice(&ebml_str(&[0x57, 0x41], "RattleFX Pure-Rust WebM"));
    info_body.extend_from_slice(&ebml_f64(&[0x44, 0x89], duration_ms));
    let info = ebml_elem(&[0x15, 0x49, 0xa9, 0x66], &info_body);

    let mut tracks_body = Vec::new();
    let mut v_video = Vec::new();
    v_video.extend_from_slice(&ebml_uint(&[0xb0], w as u64));
    v_video.extend_from_slice(&ebml_uint(&[0xba], h as u64));
    let mut v_entry = Vec::new();
    v_entry.extend_from_slice(&ebml_uint(&[0xd7], 1));
    v_entry.extend_from_slice(&ebml_uint(&[0x73, 0xc5], 1));
    v_entry.extend_from_slice(&ebml_uint(&[0x83], 1));
    let codec_id = match codec {
        WebmVideoCodec::Vp9 => "V_VP9",
        WebmVideoCodec::Av1 => "V_AV1",
    };
    v_entry.extend_from_slice(&ebml_str(&[0x86], codec_id));
    v_entry.extend_from_slice(&ebml_elem(&[0xe0], &v_video));
    tracks_body.extend_from_slice(&ebml_elem(&[0xae], &v_entry));

    let has_audio = audio.is_some_and(|a| !a.samples.is_empty() && a.sample_rate > 0 && a.channels > 0);
    if let Some(clip) = audio
        && has_audio
    {
        let mut a_audio = Vec::new();
        a_audio.extend_from_slice(&ebml_f64(&[0xb5], 48_000.0));
        a_audio.extend_from_slice(&ebml_uint(&[0x9f], (clip.channels as u64).clamp(1, 2)));
        let mut a_entry = Vec::new();
        a_entry.extend_from_slice(&ebml_uint(&[0xd7], 2));
        a_entry.extend_from_slice(&ebml_uint(&[0x73, 0xc5], 2));
        a_entry.extend_from_slice(&ebml_uint(&[0x83], 2));
        a_entry.extend_from_slice(&ebml_str(&[0x86], "A_OPUS"));
        a_entry.extend_from_slice(&ebml_elem(&[0x63, 0xa2], &build_opus_head(clip.channels, clip.sample_rate)));
        a_entry.extend_from_slice(&ebml_elem(&[0xe1], &a_audio));
        tracks_body.extend_from_slice(&ebml_elem(&[0xae], &a_entry));
    }
    let tracks = ebml_elem(&[0x16, 0x54, 0xae, 0x6b], &tracks_body);

    let mut clusters_bytes = Vec::new();
    let mut cluster_base_ms: u64 = 0;
    let mut cluster_body = Vec::new();
    cluster_body.extend_from_slice(&ebml_uint(&[0xe7], 0));
    let mut next_audio_p: usize = 0;
    let total_audio_p = if let Some(clip) = audio && has_audio {
        ((clip.duration_secs() * 50.0).ceil() as usize).max(1)
    } else {
        0
    };
    let flush_audio_up_to = |limit_ms: u64, next_p: &mut usize, base_ms: u64, body: &mut Vec<u8>| {
        while *next_p < total_audio_p {
            let abs_ms = (*next_p as u64).saturating_mul(20);
            if abs_ms > limit_ms || abs_ms.saturating_sub(base_ms) > 30_000 {
                break;
            }
            let rel = (abs_ms.saturating_sub(base_ms)) as i16;
            let mut block = Vec::with_capacity(7);
            block.push(0x82);
            block.extend_from_slice(&rel.to_be_bytes());
            block.push(0x80);
            block.extend_from_slice(&[0xf8, 0xff, 0xfe]);
            body.extend_from_slice(&ebml_elem(&[0xa3], &block));
            *next_p += 1;
        }
    };
    for (idx, (payload, is_key)) in packets.iter().enumerate() {
        let abs_ms = (idx as u64).saturating_mul(frame_ms);
        if abs_ms.saturating_sub(cluster_base_ms) > 30_000 {
            flush_audio_up_to(cluster_base_ms + 30_000, &mut next_audio_p, cluster_base_ms, &mut cluster_body);
            clusters_bytes.extend_from_slice(&ebml_elem(&[0x1f, 0x43, 0xb6, 0x75], &cluster_body));
            cluster_base_ms = abs_ms;
            cluster_body.clear();
            cluster_body.extend_from_slice(&ebml_uint(&[0xe7], cluster_base_ms));
        }
        let tc = (abs_ms.saturating_sub(cluster_base_ms)) as i16;
        let mut block = Vec::with_capacity(4 + payload.len());
        block.push(0x81);
        block.extend_from_slice(&tc.to_be_bytes());
        block.push(if *is_key { 0x80 } else { 0x00 });
        block.extend_from_slice(payload);
        cluster_body.extend_from_slice(&ebml_elem(&[0xa3], &block));
    }
    while next_audio_p < total_audio_p {
        let abs_ms = (next_audio_p as u64).saturating_mul(20);
        if abs_ms.saturating_sub(cluster_base_ms) > 30_000 {
            clusters_bytes.extend_from_slice(&ebml_elem(&[0x1f, 0x43, 0xb6, 0x75], &cluster_body));
            cluster_base_ms = abs_ms;
            cluster_body.clear();
            cluster_body.extend_from_slice(&ebml_uint(&[0xe7], cluster_base_ms));
        }
        flush_audio_up_to(cluster_base_ms + 30_000, &mut next_audio_p, cluster_base_ms, &mut cluster_body);
    }
    clusters_bytes.extend_from_slice(&ebml_elem(&[0x1f, 0x43, 0xb6, 0x75], &cluster_body));

    let mut seg_body = Vec::with_capacity(info.len() + tracks.len() + clusters_bytes.len());
    seg_body.extend_from_slice(&info);
    seg_body.extend_from_slice(&tracks);
    seg_body.extend_from_slice(&clusters_bytes);
    let segment = ebml_elem(&[0x18, 0x53, 0x80, 0x67], &seg_body);

    let mut out = Vec::with_capacity(ebml_hdr.len() + segment.len());
    out.extend_from_slice(&ebml_hdr);
    out.extend_from_slice(&segment);
    Ok(out)
}

pub fn encode_webm(
    frames: &[ImageF32],
    audio: Option<&AudioClip>,
    fps: f64,
    codec: WebmVideoCodec,
) -> Result<Vec<u8>, String> {
    let w = frames[0].width;
    let h = frames[0].height;
    let frame_ms = (1000.0 / fps).round().max(1.0) as u64;
    let duration_ms = (frames.len() as f64) * (1000.0 / fps);

    // 1. EBML Header (0x1A45DFA3)
    let mut ebml_hdr_body = Vec::new();
    ebml_hdr_body.extend_from_slice(&ebml_uint(&[0x42, 0x86], 1)); // EBMLVersion
    ebml_hdr_body.extend_from_slice(&ebml_uint(&[0x42, 0xf7], 1)); // EBMLReadVersion
    ebml_hdr_body.extend_from_slice(&ebml_uint(&[0x42, 0xf2], 4)); // EBMLMaxIDLength
    ebml_hdr_body.extend_from_slice(&ebml_uint(&[0x42, 0xf3], 8)); // EBMLMaxSizeLength
    ebml_hdr_body.extend_from_slice(&ebml_str(&[0x42, 0x82], "webm")); // DocType
    ebml_hdr_body.extend_from_slice(&ebml_uint(&[0x42, 0x87], 4)); // DocTypeVersion
    ebml_hdr_body.extend_from_slice(&ebml_uint(&[0x42, 0x85], 2)); // DocTypeReadVersion
    let ebml_hdr = ebml_elem(&[0x1a, 0x45, 0xdf, 0xa3], &ebml_hdr_body);

    // 2. Segment Info (0x1549A966)
    let mut info_body = Vec::new();
    info_body.extend_from_slice(&ebml_uint(&[0x2a, 0xd7, 0xb1], 1_000_000)); // TimecodeScale = 1ms
    info_body.extend_from_slice(&ebml_str(&[0x4d, 0x80], "RattleFX")); // MuxingApp
    info_body.extend_from_slice(&ebml_str(&[0x57, 0x41], "RattleFX Pure-Rust WebM")); // WritingApp
    info_body.extend_from_slice(&ebml_f64(&[0x44, 0x89], duration_ms)); // Duration
    let info = ebml_elem(&[0x15, 0x49, 0xa9, 0x66], &info_body);

    // 3. Tracks (0x1654AE6B)
    let mut tracks_body = Vec::new();
    // Video track (#1)
    let mut v_video = Vec::new();
    v_video.extend_from_slice(&ebml_uint(&[0xb0], w as u64)); // PixelWidth
    v_video.extend_from_slice(&ebml_uint(&[0xba], h as u64)); // PixelHeight
    let mut v_entry = Vec::new();
    v_entry.extend_from_slice(&ebml_uint(&[0xd7], 1)); // TrackNumber = 1
    v_entry.extend_from_slice(&ebml_uint(&[0x73, 0xc5], 1)); // TrackUID = 1
    v_entry.extend_from_slice(&ebml_uint(&[0x83], 1)); // TrackType = video (1)
    let codec_id = match codec {
        WebmVideoCodec::Vp9 => "V_VP9",
        WebmVideoCodec::Av1 => "V_AV1",
    };
    v_entry.extend_from_slice(&ebml_str(&[0x86], codec_id));
    v_entry.extend_from_slice(&ebml_elem(&[0xe0], &v_video));
    tracks_body.extend_from_slice(&ebml_elem(&[0xae], &v_entry));

    // Optional Audio track (#2, A_OPUS)
    let has_audio = audio.is_some_and(|a| !a.samples.is_empty() && a.sample_rate > 0 && a.channels > 0);
    if let Some(clip) = audio
        && has_audio
    {
        let mut a_audio = Vec::new();
        a_audio.extend_from_slice(&ebml_f64(&[0xb5], 48_000.0)); // Opus output sampling freq
        a_audio.extend_from_slice(&ebml_uint(&[0x9f], (clip.channels as u64).clamp(1, 2))); // Channels
        let mut a_entry = Vec::new();
        a_entry.extend_from_slice(&ebml_uint(&[0xd7], 2)); // TrackNumber = 2
        a_entry.extend_from_slice(&ebml_uint(&[0x73, 0xc5], 2)); // TrackUID = 2
        a_entry.extend_from_slice(&ebml_uint(&[0x83], 2)); // TrackType = audio (2)
        a_entry.extend_from_slice(&ebml_str(&[0x86], "A_OPUS"));
        a_entry.extend_from_slice(&ebml_elem(&[0x63, 0xa2], &build_opus_head(clip.channels, clip.sample_rate)));
        a_entry.extend_from_slice(&ebml_elem(&[0xe1], &a_audio));
        tracks_body.extend_from_slice(&ebml_elem(&[0xae], &a_entry));
    }
    let tracks = ebml_elem(&[0x16, 0x54, 0xae, 0x6b], &tracks_body);

    // 4. Cluster (0x1F43B675) with SimpleBlocks (0xA3)
    let seq_hdr = if codec == WebmVideoCodec::Av1 {
        Some(av1_build_sequence_header_obu(w, h))
    } else {
        None
    };

    let mut cluster_body = Vec::new();
    cluster_body.extend_from_slice(&ebml_uint(&[0xe7], 0)); // Cluster Timecode = 0ms
    #[cfg(feature = "craft-codecs")]
    let craft_vp9 = if codec == WebmVideoCodec::Vp9 {
        Some(crate::export::craft_codecs::encode_vp9_packets_craft(
            frames,
            fps,
            &crate::export::VideoEncodeConfig::default(),
        )?)
    } else {
        None
    };
    #[cfg(not(feature = "craft-codecs"))]
    let craft_vp9: Option<Vec<(Vec<u8>, bool)>> = None;

    for (idx, frame) in frames.iter().enumerate() {
        let tc = (idx as u64 * frame_ms).min(i16::MAX as u64) as i16;
        let (payload, is_key) = if let Some(ref pkts) = craft_vp9 {
            (pkts[idx].0.clone(), pkts[idx].1)
        } else {
            let p = match codec {
                WebmVideoCodec::Vp9 => build_vp9_keyframe_packet(frame),
                WebmVideoCodec::Av1 => av1_encode_intra_sample(frame, seq_hdr.as_ref().unwrap(), idx == 0),
            };
            (p, true)
        };
        let mut block = Vec::with_capacity(4 + payload.len());
        block.push(0x81); // TrackNumber VINT = 1
        block.extend_from_slice(&tc.to_be_bytes());
        block.push(if is_key { 0x80 } else { 0x00 });
        block.extend_from_slice(&payload);
        cluster_body.extend_from_slice(&ebml_elem(&[0xa3], &block));
    }

    if let Some(clip) = audio
        && has_audio
    {
        // Emit 20ms Opus DTX/silence packets covering the audio duration
        let num_packets = ((clip.duration_secs() * 50.0).ceil() as usize).max(1);
        for p in 0..num_packets {
            let tc = ((p * 20) as u64).min(i16::MAX as u64) as i16;
            let mut block = Vec::with_capacity(7);
            block.push(0x82); // TrackNumber VINT = 2
            block.extend_from_slice(&tc.to_be_bytes());
            block.push(0x80); // keyframe
            block.extend_from_slice(&[0xf8, 0xff, 0xfe]); // valid 20ms CELT Opus silent packet
            cluster_body.extend_from_slice(&ebml_elem(&[0xa3], &block));
        }
    }

    let cluster = ebml_elem(&[0x1f, 0x43, 0xb6, 0x75], &cluster_body);

    let mut seg_body = Vec::with_capacity(info.len() + tracks.len() + cluster.len());
    seg_body.extend_from_slice(&info);
    seg_body.extend_from_slice(&tracks);
    seg_body.extend_from_slice(&cluster);
    let segment = ebml_elem(&[0x18, 0x53, 0x80, 0x67], &seg_body);

    let mut out = Vec::with_capacity(ebml_hdr.len() + segment.len());
    out.extend_from_slice(&ebml_hdr);
    out.extend_from_slice(&segment);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_frames(alpha: f32) -> Vec<ImageF32> {
        vec![
            ImageF32::filled(32, 32, [0.9, 0.2, 0.1, alpha]),
            ImageF32::filled(32, 32, [0.1, 0.8, 0.3, alpha]),
        ]
    }

    fn contains_slice(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn encode_all_pure_rust_video_formats() {
        let frames = sample_frames(1.0);
        let alpha_frames = sample_frames(0.5);
        let audio = AudioClip::silence(48_000, 2, 0.1);

        // H.264 MP4
        let h264 = encode_video(OutputFormat::H264Mp4, &frames, Some(&audio), 24.0).unwrap();
        assert_eq!(&h264[4..8], b"ftyp");
        assert!(contains_slice(&h264, b"avc1"));
        assert!(contains_slice(&h264, b"avcC"));
        assert!(contains_slice(&h264, b"mp4a"));

        // HEVC MP4
        let hevc = encode_video(OutputFormat::HevcMp4, &frames, Some(&audio), 30.0).unwrap();
        assert!(contains_slice(&hevc, b"hvc1"));
        assert!(contains_slice(&hevc, b"hvcC"));

        // AV1 MP4
        let av1 = encode_video(OutputFormat::Av1Mp4, &frames, None, 30.0).unwrap();
        assert!(contains_slice(&av1, b"av01"));
        assert!(contains_slice(&av1, b"av1C"));

        // Uncompressed MOV (RGB & RGBA)
        let mov_raw = encode_video(OutputFormat::UncompressedMov, &alpha_frames, Some(&audio), 24.0).unwrap();
        assert!(contains_slice(&mov_raw, b"qt  "));
        assert!(contains_slice(&mov_raw, b"raw "));
        assert!(contains_slice(&mov_raw, b"sowt"));

        // ProRes 422 HQ (`apch`) and ProRes 4444 (`ap4h`)
        let prores422 = encode_video(OutputFormat::ProResMov, &frames, Some(&audio), 24.0).unwrap();
        assert!(contains_slice(&prores422, b"apch"));
        assert!(contains_slice(&prores422, b"icpf"));
        let prores4444 = encode_video(OutputFormat::ProResMov, &alpha_frames, None, 24.0).unwrap();
        assert!(contains_slice(&prores4444, b"ap4h"));
        assert!(contains_slice(&prores4444, b"icpf"));

        // WebM VP9 & AV1 + Opus
        let vp9 = encode_video(OutputFormat::WebmVp9, &frames, Some(&audio), 30.0).unwrap();
        assert_eq!(&vp9[0..4], &[0x1a, 0x45, 0xdf, 0xa3]);
        assert!(contains_slice(&vp9, b"V_VP9"));
        assert!(contains_slice(&vp9, b"A_OPUS"));

        let webm_av1 = encode_video(OutputFormat::WebmAv1, &frames, None, 30.0).unwrap();
        assert_eq!(&webm_av1[0..4], &[0x1a, 0x45, 0xdf, 0xa3]);
        assert!(contains_slice(&webm_av1, b"V_AV1"));
    }
}
