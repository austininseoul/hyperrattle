//! Pure-Rust WebM / Matroska EBML demuxer and VP9 (+ `alpha_mode=1` `BlockAdditions` alpha) video decoder.
//!
//! Zero unsafe code, zero FFmpeg, zero C/C++ shared libraries. Feature-gated under `craft-codecs`
//! so WASM builds stay lightweight.

#![forbid(unsafe_code)]

use crate::model::{AudioClip, DecodedVideo};

/// Decodes a WebM / Matroska VP9 video (including optional `alpha_mode=1` `BlockAdditions` alpha plane)
/// into a [`DecodedVideo`] with O(1) random-access YUV420(+A) frames.
pub fn decode_webm_media_native(bytes: &[u8]) -> Result<(DecodedVideo, Option<AudioClip>), String> {
    #[cfg(feature = "craft-codecs")]
    {
        inner::decode_webm_media(bytes)
    }
    #[cfg(not(feature = "craft-codecs"))]
    {
        let _ = bytes;
        Err("video-codec-unavailable: built without craft-codecs feature".to_string())
    }
}

#[cfg(feature = "craft-codecs")]
mod inner {
    use std::collections::{HashMap, VecDeque};

    use crate::model::{AudioClip, DecodedVideo, Yuv420Frame};
    use rusty_vp9::{DecodedFrame, Error as Vp9Error, Vp9Decoder};

    pub(super) const MAX_VIDEO_DIM: u32 = 16_384;
    pub(super) const MAX_FRAME_PIXELS: u64 = 64_000_000;
    pub(super) const MAX_TOTAL_DECODED_PIXELS: u64 = 4_000_000_000;

    const ID_EBML: u32 = 0x1A45_DFA3;
    const ID_SEGMENT: u32 = 0x1853_8067;
    const ID_INFO: u32 = 0x1549_A966;
    const ID_TIMESTAMP_SCALE: u32 = 0x2AD7_B1;
    const ID_DURATION: u32 = 0x4489;
    const ID_TRACKS: u32 = 0x1654_AE6B;
    const ID_TRACK_ENTRY: u32 = 0xAE;
    const ID_TRACK_NUMBER: u32 = 0xD7;
    const ID_TRACK_TYPE: u32 = 0x83;
    const ID_CODEC_ID: u32 = 0x86;
    const ID_DEFAULT_DURATION: u32 = 0x23E3_83;
    const ID_VIDEO: u32 = 0xE0;
    const ID_PIXEL_WIDTH: u32 = 0xB0;
    const ID_PIXEL_HEIGHT: u32 = 0xBA;
    const ID_ALPHA_MODE: u32 = 0x53C0;
    const ID_COLOUR: u32 = 0x55B0;
    const ID_MATRIX_COEFFS: u32 = 0x55B1;
    const ID_CLUSTER: u32 = 0x1F43_B675;
    const ID_CLUSTER_TIMESTAMP: u32 = 0xE7;
    const ID_SIMPLE_BLOCK: u32 = 0xA3;
    const ID_BLOCK_GROUP: u32 = 0xA0;
    const ID_BLOCK: u32 = 0xA1;
    const ID_BLOCK_ADDITIONS: u32 = 0x75A1;
    const ID_BLOCK_MORE: u32 = 0xA6;
    const ID_BLOCK_ADD_ID: u32 = 0xEE;
    const ID_BLOCK_ADDITIONAL: u32 = 0xA5;

    #[derive(Clone, Debug, Default)]
    struct VideoTrackInfo {
        track_number: u64,
        codec_id: String,
        width: u32,
        height: u32,
        default_duration_ns: Option<u64>,
        alpha_mode: bool,
        matrix_coeffs: Option<u64>,
    }

    #[derive(Clone, Debug)]
    struct VideoPacket<'a> {
        pts_secs: f64,
        color: &'a [u8],
        alpha: Option<&'a [u8]>,
    }

    fn read_element_id(data: &[u8], pos: usize) -> Option<(u32, usize)> {
        let first = *data.get(pos)?;
        if first == 0 {
            return None;
        }
        let len = first.leading_zeros() as usize + 1;
        if len > 4 || pos + len > data.len() {
            return None;
        }
        let mut id = 0u32;
        for &b in &data[pos..pos + len] {
            id = (id << 8) | u32::from(b);
        }
        Some((id, pos + len))
    }

    fn read_vint_size(data: &[u8], pos: usize) -> Option<(Option<u64>, usize)> {
        let first = *data.get(pos)?;
        if first == 0 {
            return None;
        }
        let len = first.leading_zeros() as usize + 1;
        if len > 8 || pos + len > data.len() {
            return None;
        }
        let mask = if len == 8 { 0u8 } else { (1u8 << (8 - len)) - 1 };
        let mut val = u64::from(first & mask);
        for &b in &data[pos + 1..pos + len] {
            val = (val << 8) | u64::from(b);
        }
        let all_ones = if len == 8 {
            (1u64 << 56) - 1
        } else {
            (1u64 << (7 * len)) - 1
        };
        let size = if val == all_ones { None } else { Some(val) };
        Some((size, pos + len))
    }

    fn read_vint_uint(data: &[u8], pos: usize) -> Option<(u64, usize)> {
        let first = *data.get(pos)?;
        if first == 0 {
            return None;
        }
        let len = first.leading_zeros() as usize + 1;
        if len > 8 || pos + len > data.len() {
            return None;
        }
        let mask = if len == 8 { 0u8 } else { (1u8 << (8 - len)) - 1 };
        let mut val = u64::from(first & mask);
        for &b in &data[pos + 1..pos + len] {
            val = (val << 8) | u64::from(b);
        }
        Some((val, pos + len))
    }

    fn read_vint_sint(data: &[u8], pos: usize) -> Option<(i64, usize)> {
        let first = *data.get(pos)?;
        if first == 0 {
            return None;
        }
        let len = first.leading_zeros() as usize + 1;
        let (u, next) = read_vint_uint(data, pos)?;
        let bias = (1i64 << (7 * len - 1)) - 1;
        let u_signed = i64::try_from(u).ok()?;
        Some((u_signed.checked_sub(bias)?, next))
    }

    fn read_uint(slice: &[u8]) -> u64 {
        let mut v = 0u64;
        for &b in slice.iter().take(8) {
            v = (v << 8) | u64::from(b);
        }
        v
    }

    fn read_float(slice: &[u8]) -> Option<f64> {
        match slice.len() {
            4 => Some(f64::from(f32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))),
            8 => Some(f64::from_be_bytes([
                slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
            ])),
            _ => None,
        }
    }

    fn parse_info(data: &[u8], timestamp_scale_ns: &mut u64, duration_ticks: &mut Option<f64>) {
        let mut pos = 0;
        while pos < data.len() {
            let Some((id, next)) = read_element_id(data, pos) else { break };
            let Some((size_opt, body_start)) = read_vint_size(data, next) else { break };
            let body_end = size_opt
                .and_then(|s| usize::try_from(s).ok())
                .map_or(data.len(), |s| body_start.saturating_add(s).min(data.len()));
            let body = &data[body_start..body_end];
            match id {
                ID_TIMESTAMP_SCALE => {
                    let scale = read_uint(body);
                    if scale > 0 {
                        *timestamp_scale_ns = scale;
                    }
                }
                ID_DURATION => {
                    *duration_ticks = read_float(body);
                }
                _ => {}
            }
            pos = body_end;
        }
    }

    fn parse_colour(data: &[u8], track: &mut VideoTrackInfo) {
        let mut pos = 0;
        while pos < data.len() {
            let Some((id, next)) = read_element_id(data, pos) else { break };
            let Some((size_opt, body_start)) = read_vint_size(data, next) else { break };
            let body_end = size_opt
                .and_then(|s| usize::try_from(s).ok())
                .map_or(data.len(), |s| body_start.saturating_add(s).min(data.len()));
            if id == ID_MATRIX_COEFFS {
                track.matrix_coeffs = Some(read_uint(&data[body_start..body_end]));
            }
            pos = body_end;
        }
    }

    fn parse_video_settings(data: &[u8], track: &mut VideoTrackInfo) {
        let mut pos = 0;
        while pos < data.len() {
            let Some((id, next)) = read_element_id(data, pos) else { break };
            let Some((size_opt, body_start)) = read_vint_size(data, next) else { break };
            let body_end = size_opt
                .and_then(|s| usize::try_from(s).ok())
                .map_or(data.len(), |s| body_start.saturating_add(s).min(data.len()));
            let body = &data[body_start..body_end];
            match id {
                ID_PIXEL_WIDTH => track.width = u32::try_from(read_uint(body)).unwrap_or(u32::MAX),
                ID_PIXEL_HEIGHT => track.height = u32::try_from(read_uint(body)).unwrap_or(u32::MAX),
                ID_ALPHA_MODE => track.alpha_mode = read_uint(body) != 0,
                ID_COLOUR => parse_colour(body, track),
                _ => {}
            }
            pos = body_end;
        }
    }

    fn parse_track_entry(data: &[u8]) -> Option<VideoTrackInfo> {
        let mut pos = 0;
        let mut track_type = 0u64;
        let mut info = VideoTrackInfo::default();
        while pos < data.len() {
            let Some((id, next)) = read_element_id(data, pos) else { break };
            let Some((size_opt, body_start)) = read_vint_size(data, next) else { break };
            let body_end = size_opt
                .and_then(|s| usize::try_from(s).ok())
                .map_or(data.len(), |s| body_start.saturating_add(s).min(data.len()));
            let body = &data[body_start..body_end];
            match id {
                ID_TRACK_NUMBER => info.track_number = read_uint(body),
                ID_TRACK_TYPE => track_type = read_uint(body),
                ID_CODEC_ID => info.codec_id = String::from_utf8_lossy(body).trim_end_matches('\0').to_string(),
                ID_DEFAULT_DURATION => {
                    let dur = read_uint(body);
                    if dur > 0 {
                        info.default_duration_ns = Some(dur);
                    }
                }
                ID_VIDEO => parse_video_settings(body, &mut info),
                _ => {}
            }
            pos = body_end;
        }
        (track_type == 1 && info.track_number > 0).then_some(info)
    }

    fn parse_tracks(data: &[u8]) -> Option<VideoTrackInfo> {
        let mut pos = 0;
        let mut fallback = None;
        while pos < data.len() {
            let Some((id, next)) = read_element_id(data, pos) else { break };
            let Some((size_opt, body_start)) = read_vint_size(data, next) else { break };
            let body_end = size_opt
                .and_then(|s| usize::try_from(s).ok())
                .map_or(data.len(), |s| body_start.saturating_add(s).min(data.len()));
            if id == ID_TRACK_ENTRY
                && let Some(t) = parse_track_entry(&data[body_start..body_end])
            {
                if t.codec_id == "V_VP9" {
                    return Some(t);
                }
                if fallback.is_none() {
                    fallback = Some(t);
                }
            }
            pos = body_end;
        }
        fallback
    }

    pub(super) fn parse_block_frames(block: &[u8]) -> Option<(u64, i16, Vec<&[u8]>)> {
        let (track_num, pos) = read_vint_uint(block, 0)?;
        if pos + 3 > block.len() {
            return None;
        }
        let rel_ts = i16::from_be_bytes([block[pos], block[pos + 1]]);
        let flags = block[pos + 2];
        let lacing = (flags >> 1) & 0x03;
        let payload = &block[pos + 3..];
        let mut frames = Vec::new();
        match lacing {
            0 => {
                if !payload.is_empty() {
                    frames.push(payload);
                }
            }
            1 => {
                let count = usize::from(*payload.first()?) + 1;
                let mut cursor = 1usize;
                let mut sizes = Vec::with_capacity(count);
                for _ in 0..count - 1 {
                    let mut sz = 0usize;
                    loop {
                        let b = *payload.get(cursor)?;
                        cursor += 1;
                        sz = sz.checked_add(usize::from(b))?;
                        if b != 255 {
                            break;
                        }
                    }
                    sizes.push(sz);
                }
                let mut off = cursor;
                for sz in sizes {
                    let end = off.checked_add(sz)?;
                    frames.push(payload.get(off..end)?);
                    off = end;
                }
                if off < payload.len() {
                    frames.push(&payload[off..]);
                }
            }
            2 => {
                let count = usize::from(*payload.first()?) + 1;
                let data = payload.get(1..)?;
                if data.len() % count != 0 {
                    return None;
                }
                let frame_sz = data.len() / count;
                if frame_sz == 0 {
                    return None;
                }
                for i in 0..count {
                    frames.push(&data[i * frame_sz..(i + 1) * frame_sz]);
                }
            }
            3 => {
                let count = usize::from(*payload.first()?) + 1;
                let mut cursor = 1usize;
                let mut sizes = Vec::with_capacity(count);
                let (first_sz, next) = read_vint_uint(payload, cursor)?;
                cursor = next;
                let mut prev = i64::try_from(first_sz).ok()?;
                sizes.push(usize::try_from(prev).ok()?);
                for _ in 1..count - 1 {
                    let (delta, next) = read_vint_sint(payload, cursor)?;
                    cursor = next;
                    prev = prev.checked_add(delta)?;
                    sizes.push(usize::try_from(prev).ok()?);
                }
                let mut off = cursor;
                for sz in sizes {
                    let end = off.checked_add(sz)?;
                    frames.push(payload.get(off..end)?);
                    off = end;
                }
                if off < payload.len() {
                    frames.push(&payload[off..]);
                }
            }
            _ => {}
        }
        Some((track_num, rel_ts, frames))
    }

    fn parse_block_additions<'a>(data: &'a [u8]) -> Option<&'a [u8]> {
        let mut pos = 0;
        while pos < data.len() {
            let Some((id, next)) = read_element_id(data, pos) else { break };
            let Some((size_opt, body_start)) = read_vint_size(data, next) else { break };
            let body_end = size_opt
                .and_then(|s| usize::try_from(s).ok())
                .map_or(data.len(), |s| body_start.saturating_add(s).min(data.len()));
            if id == ID_BLOCK_MORE {
                let more = &data[body_start..body_end];
                let mut mpos = 0;
                let mut add_id = 1u64;
                let mut additional: Option<&'a [u8]> = None;
                while mpos < more.len() {
                    let Some((mid, mnext)) = read_element_id(more, mpos) else { break };
                    let Some((msz, mstart)) = read_vint_size(more, mnext) else { break };
                    let mend = msz
                        .and_then(|s| usize::try_from(s).ok())
                        .map_or(more.len(), |s| mstart.saturating_add(s).min(more.len()));
                    match mid {
                        ID_BLOCK_ADD_ID => add_id = read_uint(&more[mstart..mend]),
                        ID_BLOCK_ADDITIONAL => additional = Some(&more[mstart..mend]),
                        _ => {}
                    }
                    mpos = mend;
                }
                if add_id == 1 && additional.is_some() {
                    return additional;
                }
            }
            pos = body_end;
        }
        None
    }

    fn parse_cluster<'a>(
        data: &'a [u8],
        video_track: u64,
        ts_scale_secs: f64,
        out: &mut Vec<VideoPacket<'a>>,
    ) {
        let mut pos = 0;
        let mut cluster_ts: i64 = 0;
        while pos < data.len() {
            let Some((id, next)) = read_element_id(data, pos) else { break };
            let Some((size_opt, body_start)) = read_vint_size(data, next) else { break };
            let body_end = size_opt
                .and_then(|s| usize::try_from(s).ok())
                .map_or(data.len(), |s| body_start.saturating_add(s).min(data.len()));
            let body = &data[body_start..body_end];
            match id {
                ID_CLUSTER_TIMESTAMP => {
                    cluster_ts = i64::try_from(read_uint(body)).unwrap_or(i64::MAX);
                }
                ID_SIMPLE_BLOCK => {
                    if let Some((tnum, rel, frames)) = parse_block_frames(body)
                        && tnum == video_track
                    {
                        let raw = cluster_ts.saturating_add(i64::from(rel)) as f64 * ts_scale_secs;
                        let pts = if raw.is_finite() { raw.max(0.0) } else { 0.0 };
                        for f in frames {
                            out.push(VideoPacket { pts_secs: pts, color: f, alpha: None });
                        }
                    }
                }
                ID_BLOCK_GROUP => {
                    let mut gpos = 0;
                    let mut block_slice: Option<&'a [u8]> = None;
                    let mut alpha_slice: Option<&'a [u8]> = None;
                    while gpos < body.len() {
                        let Some((gid, gnext)) = read_element_id(body, gpos) else { break };
                        let Some((gsz, gstart)) = read_vint_size(body, gnext) else { break };
                        let gend = gsz
                            .and_then(|s| usize::try_from(s).ok())
                            .map_or(body.len(), |s| gstart.saturating_add(s).min(body.len()));
                        match gid {
                            ID_BLOCK => block_slice = Some(&body[gstart..gend]),
                            ID_BLOCK_ADDITIONS => {
                                if let Some(a) = parse_block_additions(&body[gstart..gend]) {
                                    alpha_slice = Some(a);
                                }
                            }
                            _ => {}
                        }
                        gpos = gend;
                    }
                    if let Some(blk) = block_slice
                        && let Some((tnum, rel, frames)) = parse_block_frames(blk)
                        && tnum == video_track
                    {
                        let raw = cluster_ts.saturating_add(i64::from(rel)) as f64 * ts_scale_secs;
                        let pts = if raw.is_finite() { raw.max(0.0) } else { 0.0 };
                        for (idx, f) in frames.into_iter().enumerate() {
                            out.push(VideoPacket {
                                pts_secs: pts,
                                color: f,
                                alpha: if idx == 0 { alpha_slice } else { None },
                            });
                        }
                    }
                }
                _ => {}
            }
            pos = body_end;
        }
    }

    struct AlphaPlane {
        width: usize,
        height: usize,
        data: Vec<u8>,
    }

    fn check_dims_and_budget(
        w: u32,
        h: u32,
        total_pixels: &mut u64,
    ) -> Result<(), String> {
        if w == 0 || h == 0 || w > MAX_VIDEO_DIM || h > MAX_VIDEO_DIM {
            return Err(format!("WebM frame dimensions {w}x{h} exceed limit {MAX_VIDEO_DIM}"));
        }
        let px = u64::from(w)
            .checked_mul(u64::from(h))
            .ok_or_else(|| "WebM frame pixel count overflow".to_string())?;
        if px > MAX_FRAME_PIXELS {
            return Err(format!("WebM frame pixel count {px} exceeds limit {MAX_FRAME_PIXELS}"));
        }
        let next_total = total_pixels
            .checked_add(px)
            .ok_or_else(|| "WebM decoded pixel count overflow".to_string())?;
        if next_total > MAX_TOTAL_DECODED_PIXELS {
            return Err(format!(
                "WebM decoded pixel budget exceeded ({next_total} > {MAX_TOTAL_DECODED_PIXELS})"
            ));
        }
        *total_pixels = next_total;
        Ok(())
    }

    pub(super) fn copy_plane_u8(
        plane: &[u8],
        stride: usize,
        w: usize,
        h: usize,
        bit_depth: u32,
    ) -> Result<Vec<u8>, String> {
        if w == 0 || h == 0 || w > MAX_VIDEO_DIM as usize || h > MAX_VIDEO_DIM as usize {
            return Err(format!("WebM plane dimensions {w}x{h} exceed limit {MAX_VIDEO_DIM}"));
        }
        let len = w
            .checked_mul(h)
            .ok_or_else(|| "WebM plane pixel count overflow".to_string())?;
        if (len as u64) > MAX_FRAME_PIXELS {
            return Err(format!("WebM plane pixel count {len} exceeds limit {MAX_FRAME_PIXELS}"));
        }
        let mut out = vec![0u8; len];
        if bit_depth <= 8 {
            if stride == w && plane.len() >= len {
                out.copy_from_slice(&plane[..len]);
                return Ok(out);
            }
            for row in 0..h {
                let Some(src_start) = row.checked_mul(stride) else { break };
                let Some(src_end) = src_start.checked_add(w) else { break };
                if src_end <= plane.len() {
                    out[row * w..(row + 1) * w].copy_from_slice(&plane[src_start..src_end]);
                }
            }
        } else {
            let shift = bit_depth.saturating_sub(8).min(8);
            for row in 0..h {
                let Some(src_row) = row.checked_mul(stride) else { break };
                for x in 0..w {
                    let Some(idx) = x.checked_mul(2).and_then(|o| src_row.checked_add(o)) else { break };
                    if idx + 1 < plane.len() {
                        let sample = u16::from_le_bytes([plane[idx], plane[idx + 1]]);
                        out[row * w + x] = (sample >> shift).min(255) as u8;
                    }
                }
            }
        }
        Ok(out)
    }

    fn plane_to_420_chroma(
        plane: &[u8],
        stride: usize,
        w: usize,
        h: usize,
        ss_x: u32,
        ss_y: u32,
        bit_depth: u32,
    ) -> Result<Vec<u8>, String> {
        let src_w = if ss_x > 0 { w.div_ceil(2) } else { w };
        let src_h = if ss_y > 0 { h.div_ceil(2) } else { h };
        let raw = copy_plane_u8(plane, stride, src_w, src_h, bit_depth)?;
        let cw = w.div_ceil(2);
        let ch = h.div_ceil(2);
        if src_w == cw && src_h == ch {
            return Ok(raw);
        }
        let clen = cw
            .checked_mul(ch)
            .ok_or_else(|| "WebM chroma plane overflow".to_string())?;
        let mut out = vec![128u8; clen];
        for cy in 0..ch {
            let sy = if ss_y > 0 { cy } else { (cy * 2).min(src_h - 1) };
            for cx in 0..cw {
                let sx = if ss_x > 0 { cx } else { (cx * 2).min(src_w - 1) };
                out[cy * cw + cx] = raw[sy * src_w + sx];
            }
        }
        Ok(out)
    }

    fn extract_alpha_plane(
        af: &DecodedFrame,
        total_pixels: &mut u64,
    ) -> Result<Option<AlphaPlane>, String> {
        if af.planes.is_empty() || af.strides.is_empty() || af.width == 0 || af.height == 0 {
            return Ok(None);
        }
        check_dims_and_budget(af.width, af.height, total_pixels)?;
        let aw = af.width as usize;
        let ah = af.height as usize;
        let data = copy_plane_u8(&af.planes[0], af.strides[0], aw, ah, af.bit_depth)?;
        Ok(Some(AlphaPlane { width: aw, height: ah, data }))
    }

    fn fit_alpha_plane(alpha: AlphaPlane, w: usize, h: usize) -> Result<Vec<u8>, String> {
        if alpha.width == w && alpha.height == h {
            return Ok(alpha.data);
        }
        let len = w
            .checked_mul(h)
            .ok_or_else(|| "WebM alpha resize overflow".to_string())?;
        if (len as u64) > MAX_FRAME_PIXELS {
            return Err(format!("WebM alpha pixel count {len} exceeds limit {MAX_FRAME_PIXELS}"));
        }
        let aw = alpha.width;
        let ah = alpha.height;
        let mut resized = vec![255u8; len];
        for row in 0..h {
            let sy = (row.saturating_mul(ah) / h).min(ah - 1);
            for col in 0..w {
                let sx = (col.saturating_mul(aw) / w).min(aw - 1);
                resized[row * w + col] = alpha.data[sy * aw + sx];
            }
        }
        Ok(resized)
    }

    fn decoded_to_yuv420(
        color: &DecodedFrame,
        alpha: Option<AlphaPlane>,
        pts_secs: f64,
        bt601: bool,
        total_pixels: &mut u64,
    ) -> Result<Yuv420Frame, String> {
        if color.planes.len() < 3 || color.strides.len() < 3 {
            return Err("VP9 decoded frame missing YUV planes".to_string());
        }
        check_dims_and_budget(color.width, color.height, total_pixels)?;
        let w = color.width as usize;
        let h = color.height as usize;
        let y = copy_plane_u8(&color.planes[0], color.strides[0], w, h, color.bit_depth)?;
        let u = plane_to_420_chroma(
            &color.planes[1],
            color.strides[1],
            w,
            h,
            color.subsampling_x,
            color.subsampling_y,
            color.bit_depth,
        )?;
        let v = plane_to_420_chroma(
            &color.planes[2],
            color.strides[2],
            w,
            h,
            color.subsampling_x,
            color.subsampling_y,
            color.bit_depth,
        )?;
        let a = match alpha {
            Some(plane) => Some(fit_alpha_plane(plane, w, h)?),
            None => None,
        };
        Ok(Yuv420Frame {
            width: color.width,
            height: color.height,
            y,
            u,
            v,
            a,
            pts_secs,
            bt601,
        })
    }

    pub fn decode_webm_media(bytes: &[u8]) -> Result<(DecodedVideo, Option<AudioClip>), String> {
        let (ebml_id, after_id) =
            read_element_id(bytes, 0).ok_or_else(|| "WebM/EBML header missing".to_string())?;
        if ebml_id != ID_EBML {
            return Err(format!("not a WebM/EBML container (magic 0x{ebml_id:08X})"));
        }
        let (ebml_sz, ebml_body) =
            read_vint_size(bytes, after_id).ok_or_else(|| "WebM/EBML header size truncated".to_string())?;
        let mut pos = ebml_sz
            .and_then(|s| usize::try_from(s).ok())
            .map_or(bytes.len(), |s| ebml_body.saturating_add(s).min(bytes.len()));

        let mut seg_range = None;
        while pos < bytes.len() {
            let Some((id, next)) = read_element_id(bytes, pos) else { break };
            let Some((sz, body_start)) = read_vint_size(bytes, next) else { break };
            let body_end = sz
                .and_then(|s| usize::try_from(s).ok())
                .map_or(bytes.len(), |s| body_start.saturating_add(s).min(bytes.len()));
            if id == ID_SEGMENT {
                seg_range = Some((body_start, body_end));
                break;
            }
            pos = body_end;
        }
        let (seg_start, seg_end) = seg_range.ok_or_else(|| "WebM Segment not found".to_string())?;
        let seg = &bytes[seg_start..seg_end];

        let mut timestamp_scale_ns: u64 = 1_000_000;
        let mut duration_ticks: Option<f64> = None;
        let mut track_info: Option<VideoTrackInfo> = None;
        let mut clusters: Vec<&[u8]> = Vec::new();

        let mut spos = 0;
        while spos < seg.len() {
            let Some((id, next)) = read_element_id(seg, spos) else { break };
            let Some((sz, body_start)) = read_vint_size(seg, next) else { break };
            let body_end = sz
                .and_then(|s| usize::try_from(s).ok())
                .map_or(seg.len(), |s| body_start.saturating_add(s).min(seg.len()));
            let body = &seg[body_start..body_end];
            match id {
                ID_INFO => parse_info(body, &mut timestamp_scale_ns, &mut duration_ticks),
                ID_TRACKS => {
                    if track_info.is_none() {
                        track_info = parse_tracks(body);
                    }
                }
                ID_CLUSTER => clusters.push(body),
                _ => {}
            }
            spos = body_end;
        }

        let track = track_info.ok_or_else(|| "WebM contains no video track".to_string())?;
        if track.codec_id != "V_VP9" {
            return Err(format!("unsupported WebM video codec '{}' (expected V_VP9)", track.codec_id));
        }
        if track.width > MAX_VIDEO_DIM || track.height > MAX_VIDEO_DIM {
            return Err(format!(
                "WebM track dimensions {}x{} exceed limit {MAX_VIDEO_DIM}",
                track.width, track.height
            ));
        }
        if u64::from(track.width).saturating_mul(u64::from(track.height)) > MAX_FRAME_PIXELS {
            return Err(format!(
                "WebM track pixel area {}x{} exceeds limit {MAX_FRAME_PIXELS}",
                track.width, track.height
            ));
        }

        let ts_scale_secs = timestamp_scale_ns as f64 / 1_000_000_000.0;
        let mut packets = Vec::new();
        for cluster in clusters {
            parse_cluster(cluster, track.track_number, ts_scale_secs, &mut packets);
        }
        if packets.is_empty() {
            return Err("WebM contains no VP9 video packets".to_string());
        }

        let bt601 = track.matrix_coeffs != Some(1);
        let mut color_dec = Vp9Decoder::new();
        let mut alpha_dec = Vp9Decoder::new();
        let has_alpha = track.alpha_mode || packets.iter().any(|p| p.alpha.is_some());

        let mut frames: Vec<Yuv420Frame> = Vec::with_capacity(packets.len().min(4096));
        let mut pending_alpha: HashMap<i64, VecDeque<AlphaPlane>> = HashMap::new();
        let mut unmatched_color: Vec<(usize, i64)> = Vec::new();
        let mut total_pixels: u64 = 0;

        let take_alpha = |map: &mut HashMap<i64, VecDeque<AlphaPlane>>, pts_us: i64| -> Option<AlphaPlane> {
            let plane = map.get_mut(&pts_us)?.pop_front();
            if map.get(&pts_us).is_some_and(VecDeque::is_empty) {
                map.remove(&pts_us);
            }
            plane
        };

        for (pkt_idx, pkt) in packets.iter().enumerate() {
            let pts_us = (pkt.pts_secs * 1_000_000.0).round() as i64;
            color_dec
                .push(pkt.color, Some(pts_us))
                .map_err(|e| format!("VP9 color push failed at packet {pkt_idx}: {e}"))?;

            if has_alpha && let Some(alpha_bytes) = pkt.alpha {
                alpha_dec
                    .push(alpha_bytes, Some(pts_us))
                    .map_err(|e| format!("VP9 alpha push failed at packet {pkt_idx}: {e}"))?;
                loop {
                    match alpha_dec.next_frame() {
                        Ok(af) => {
                            let af_pts = af.pts.unwrap_or(pts_us);
                            if let Some(plane) = extract_alpha_plane(&af, &mut total_pixels)? {
                                pending_alpha.entry(af_pts).or_default().push_back(plane);
                            }
                        }
                        Err(Vp9Error::Again | Vp9Error::Eof) => break,
                        Err(e) => return Err(format!("VP9 alpha decode failed at packet {pkt_idx}: {e}")),
                    }
                }
            }

            loop {
                match color_dec.next_frame() {
                    Ok(cf) => {
                        let cf_pts_us = cf.pts.unwrap_or(pts_us);
                        let pts = cf.pts.map_or(pkt.pts_secs, |us| (us as f64 / 1_000_000.0).max(0.0));
                        let matched = take_alpha(&mut pending_alpha, cf_pts_us);
                        let needs_backfill = has_alpha && matched.is_none();
                        let frame_idx = frames.len();
                        frames.push(decoded_to_yuv420(&cf, matched, pts, bt601, &mut total_pixels)?);
                        if needs_backfill {
                            unmatched_color.push((frame_idx, cf_pts_us));
                        }
                    }
                    Err(Vp9Error::Again | Vp9Error::Eof) => break,
                    Err(e) => return Err(format!("VP9 color decode failed at packet {pkt_idx}: {e}")),
                }
            }
        }

        if has_alpha {
            alpha_dec.flush();
            loop {
                match alpha_dec.next_frame() {
                    Ok(af) => {
                        if let Some(af_pts) = af.pts
                            && let Some(plane) = extract_alpha_plane(&af, &mut total_pixels)?
                        {
                            pending_alpha.entry(af_pts).or_default().push_back(plane);
                        }
                    }
                    Err(Vp9Error::Again | Vp9Error::Eof) => break,
                    Err(e) => return Err(format!("VP9 alpha flush decode failed: {e}")),
                }
            }
        }

        color_dec.flush();
        loop {
            match color_dec.next_frame() {
                Ok(cf) => {
                    let cf_pts_us = cf.pts.unwrap_or(0);
                    let pts = cf.pts.map_or(0.0, |us| (us as f64 / 1_000_000.0).max(0.0));
                    let matched = take_alpha(&mut pending_alpha, cf_pts_us);
                    let needs_backfill = has_alpha && matched.is_none();
                    let frame_idx = frames.len();
                    frames.push(decoded_to_yuv420(&cf, matched, pts, bt601, &mut total_pixels)?);
                    if needs_backfill {
                        unmatched_color.push((frame_idx, cf_pts_us));
                    }
                }
                Err(Vp9Error::Again | Vp9Error::Eof) => break,
                Err(e) => return Err(format!("VP9 color flush decode failed: {e}")),
            }
        }

        for (frame_idx, cf_pts_us) in unmatched_color {
            if let Some(plane) = take_alpha(&mut pending_alpha, cf_pts_us) {
                let w = frames[frame_idx].width as usize;
                let h = frames[frame_idx].height as usize;
                frames[frame_idx].a = Some(fit_alpha_plane(plane, w, h)?);
            }
        }

        if frames.is_empty() {
            return Err("VP9 decoder produced zero displayable frames".to_string());
        }

        frames.sort_by(|a, b| a.pts_secs.total_cmp(&b.pts_secs));

        let width = if track.width > 0 { track.width } else { frames[0].width };
        let height = if track.height > 0 { track.height } else { frames[0].height };

        let fps = if let Some(ns) = track.default_duration_ns {
            (1_000_000_000.0 / ns as f64).clamp(1.0, 240.0)
        } else if frames.len() >= 2 {
            let mut deltas: Vec<f64> = frames
                .windows(2)
                .map(|w| w[1].pts_secs - w[0].pts_secs)
                .filter(|d| *d > 1e-4 && *d < 2.0)
                .collect();
            if deltas.is_empty() {
                30.0
            } else {
                deltas.sort_by(f64::total_cmp);
                (1.0 / deltas[deltas.len() / 2]).clamp(1.0, 240.0)
            }
        } else {
            30.0
        };

        let dur_header = duration_ticks.map(|d| d * ts_scale_secs).filter(|d| d.is_finite() && *d > 0.0);
        let dur_frames = frames
            .last()
            .map_or(0.0, |f| f.pts_secs + 1.0 / fps)
            .max(frames.len() as f64 / fps);
        let duration = dur_header.unwrap_or(dur_frames).max(dur_frames);

        Ok((
            DecodedVideo {
                width,
                height,
                fps,
                duration,
                frames,
                lazy: None,
            },
            None,
        ))
    }
}

#[cfg(all(test, feature = "craft-codecs"))]
mod tests {
    use super::*;
    use rusty_vp9::{Vp9Encoder, Vp9EncoderConfig};

    fn ebml_vint_size(n: usize) -> Vec<u8> {
        if n < 0x7F {
            vec![0x80 | (n as u8)]
        } else if n < 0x3FFF {
            vec![0x40 | ((n >> 8) as u8), (n & 0xFF) as u8]
        } else {
            vec![
                0x20 | ((n >> 16) as u8),
                ((n >> 8) & 0xFF) as u8,
                (n & 0xFF) as u8,
            ]
        }
    }

    fn ebml_elem(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(id.len() + 4 + body.len());
        out.extend_from_slice(id);
        out.extend_from_slice(&ebml_vint_size(body.len()));
        out.extend_from_slice(body);
        out
    }

    fn encode_vp9_solid_frame(w: u32, h: u32, y_val: u8, u_val: u8, v_val: u8) -> Vec<u8> {
        let mut enc = Vp9Encoder::default();
        enc.configure(&Vp9EncoderConfig {
            qindex: Some(20),
            ..Vp9EncoderConfig::default()
        })
        .expect("vp9 cfg");
        let cw = (w as usize).div_ceil(2);
        let ch = (h as usize).div_ceil(2);
        let y = vec![y_val; (w as usize) * (h as usize)];
        let u = vec![u_val; cw * ch];
        let v = vec![v_val; cw * ch];
        enc.push_frame([&y, &u, &v], [w as usize, cw, cw], w, h).expect("push");
        enc.flush();
        enc.next_packet().expect("pkt").data
    }

    #[test]
    fn decodes_webm_vp9_with_block_additions_alpha() {
        let w = 64u32;
        let h = 64u32;
        let color_pkt = encode_vp9_solid_frame(w, h, 173, 42, 26);
        let alpha_pkt = encode_vp9_solid_frame(w, h, 128, 128, 128);

        let ebml_hdr = ebml_elem(&[0x1A, 0x45, 0xDF, 0xA3], &ebml_elem(&[0x42, 0x82], b"webm"));
        let info = ebml_elem(
            &[0x15, 0x49, 0xA9, 0x66],
            &[
                ebml_elem(&[0x2A, 0xD7, 0xB1], &1_000_000u32.to_be_bytes()),
                ebml_elem(&[0x44, 0x89], &100.0f32.to_be_bytes()),
            ]
            .concat(),
        );
        let video = ebml_elem(
            &[0xE0],
            &[
                ebml_elem(&[0xB0], &(w as u16).to_be_bytes()),
                ebml_elem(&[0xBA], &(h as u16).to_be_bytes()),
                ebml_elem(&[0x53, 0xC0], &[1u8]),
            ]
            .concat(),
        );
        let track = ebml_elem(
            &[0xAE],
            &[
                ebml_elem(&[0xD7], &[1u8]),
                ebml_elem(&[0x83], &[1u8]),
                ebml_elem(&[0x86], b"V_VP9"),
                video,
            ]
            .concat(),
        );
        let tracks = ebml_elem(&[0x16, 0x54, 0xAE, 0x6B], &track);

        let mut block_body = vec![0x81, 0x00, 0x00, 0x80];
        block_body.extend_from_slice(&color_pkt);
        let block_more = ebml_elem(
            &[0xA6],
            &[ebml_elem(&[0xEE], &[1u8]), ebml_elem(&[0xA5], &alpha_pkt)].concat(),
        );
        let block_additions = ebml_elem(&[0x75, 0xA1], &block_more);
        let block_group = ebml_elem(
            &[0xA0],
            &[ebml_elem(&[0xA1], &block_body), block_additions].concat(),
        );
        let cluster = ebml_elem(
            &[0x1F, 0x43, 0xB6, 0x75],
            &[ebml_elem(&[0xE7], &[0u8]), block_group].concat(),
        );
        let segment = ebml_elem(&[0x18, 0x53, 0x80, 0x67], &[info, tracks, cluster].concat());
        let webm = [ebml_hdr, segment].concat();

        let (decoded, audio) = decode_webm_media_native(&webm).expect("decode webm vp9+alpha");
        assert!(audio.is_none());
        assert_eq!((decoded.width, decoded.height, decoded.frames.len()), (64, 64, 1));
        assert!(decoded.frames[0].a.is_some());
        let img = decoded.sample_at(0.0).expect("sample");
        let px = img.get_pixel(32, 32);
        assert!(px[1] > 0.7 && px[0] < 0.25 && px[2] < 0.25, "expected green RGB, got {px:?}");
        assert!((px[3] - 0.5).abs() < 0.08, "expected ~0.5 alpha, got {}", px[3]);
    }

    #[test]
    fn rejects_crafted_lacing_overflows_empty_tails_and_oversized_headers() {
        // EBML lacing (mode 3) where repeated positive 8-byte deltas overflow i64::MAX must return None.
        let mut ebml_overflow = vec![0x81, 0x00, 0x00, 0x06, 0xFF];
        ebml_overflow.extend_from_slice(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE]);
        for _ in 0..254 {
            ebml_overflow.extend_from_slice(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE]);
        }
        assert!(inner::parse_block_frames(&ebml_overflow).is_none());

        // Xiph lacing (mode 1) with exact payload consumption must not push an empty trailing slice.
        let xiph_exact = vec![0x81, 0x00, 0x00, 0x02, 0x01, 0x02, 0xAA, 0xBB];
        let (_, _, frames_xiph) = inner::parse_block_frames(&xiph_exact).expect("xiph");
        assert_eq!(frames_xiph.len(), 1);
        assert_eq!(frames_xiph[0], &[0xAA, 0xBB]);

        // EBML lacing (mode 3) with exact payload consumption must not push an empty trailing slice.
        let ebml_exact = vec![0x81, 0x00, 0x00, 0x06, 0x01, 0x82, 0xCC, 0xDD];
        let (_, _, frames_ebml) = inner::parse_block_frames(&ebml_exact).expect("ebml");
        assert_eq!(frames_ebml.len(), 1);
        assert_eq!(frames_ebml[0], &[0xCC, 0xDD]);

        // Oversized dimensions in copy_plane_u8 and WebM track headers must be rejected.
        assert!(inner::copy_plane_u8(&[0u8; 4], 20_000, 20_000, 2, 8).is_err());
        assert!(inner::copy_plane_u8(&[0u8; 4], 16_384, 16_384, 16_384, 8).is_err());

        let ebml_hdr = ebml_elem(&[0x1A, 0x45, 0xDF, 0xA3], &ebml_elem(&[0x42, 0x82], b"webm"));
        let video_huge = ebml_elem(
            &[0xE0],
            &[
                ebml_elem(&[0xB0], &32_768u32.to_be_bytes()),
                ebml_elem(&[0xBA], &32_768u32.to_be_bytes()),
            ]
            .concat(),
        );
        let track = ebml_elem(
            &[0xAE],
            &[
                ebml_elem(&[0xD7], &[1u8]),
                ebml_elem(&[0x83], &[1u8]),
                ebml_elem(&[0x86], b"V_VP9"),
                video_huge,
            ]
            .concat(),
        );
        let seg = ebml_elem(&[0x18, 0x53, 0x80, 0x67], &ebml_elem(&[0x16, 0x54, 0xAE, 0x6B], &track));
        assert!(decode_webm_media_native(&[ebml_hdr, seg].concat()).is_err());
    }

    #[test]
    fn alpha_is_paired_by_pts_and_not_carried_stale_across_frames_without_block_additions() {
        let w = 64u32;
        let h = 64u32;
        let color_pkt = encode_vp9_solid_frame(w, h, 173, 42, 26);
        let alpha_pkt = encode_vp9_solid_frame(w, h, 128, 128, 128);

        let ebml_hdr = ebml_elem(&[0x1A, 0x45, 0xDF, 0xA3], &ebml_elem(&[0x42, 0x82], b"webm"));
        let info = ebml_elem(
            &[0x15, 0x49, 0xA9, 0x66],
            &[
                ebml_elem(&[0x2A, 0xD7, 0xB1], &1_000_000u32.to_be_bytes()),
                ebml_elem(&[0x44, 0x89], &100.0f32.to_be_bytes()),
            ]
            .concat(),
        );
        let video = ebml_elem(
            &[0xE0],
            &[
                ebml_elem(&[0xB0], &(w as u16).to_be_bytes()),
                ebml_elem(&[0xBA], &(h as u16).to_be_bytes()),
                ebml_elem(&[0x53, 0xC0], &[1u8]),
            ]
            .concat(),
        );
        let track = ebml_elem(
            &[0xAE],
            &[
                ebml_elem(&[0xD7], &[1u8]),
                ebml_elem(&[0x83], &[1u8]),
                ebml_elem(&[0x86], b"V_VP9"),
                video,
            ]
            .concat(),
        );
        let tracks = ebml_elem(&[0x16, 0x54, 0xAE, 0x6B], &track);

        // Frame 0 at rel_ts=0 has BlockAdditions alpha.
        let mut blk0 = vec![0x81, 0x00, 0x00, 0x80];
        blk0.extend_from_slice(&color_pkt);
        let add0 = ebml_elem(
            &[0x75, 0xA1],
            &ebml_elem(&[0xA6], &[ebml_elem(&[0xEE], &[1u8]), ebml_elem(&[0xA5], &alpha_pkt)].concat()),
        );
        let bg0 = ebml_elem(&[0xA0], &[ebml_elem(&[0xA1], &blk0), add0].concat());

        // Frame 1 at rel_ts=33ms is a SimpleBlock with no BlockAdditions.
        let mut blk1 = vec![0x81, 0x00, 0x21, 0x80];
        blk1.extend_from_slice(&color_pkt);
        let sb1 = ebml_elem(&[0xA3], &blk1);

        let cluster = ebml_elem(
            &[0x1F, 0x43, 0xB6, 0x75],
            &[ebml_elem(&[0xE7], &[0u8]), bg0, sb1].concat(),
        );
        // Second cluster with u64::MAX timestamp + positive rel_ts must saturate cleanly without panicking.
        let mut blk2 = vec![0x81, 0x00, 0x10, 0x80];
        blk2.extend_from_slice(&color_pkt);
        let cluster_max = ebml_elem(
            &[0x1F, 0x43, 0xB6, 0x75],
            &[ebml_elem(&[0xE7], &u64::MAX.to_be_bytes()), ebml_elem(&[0xA3], &blk2)].concat(),
        );

        let seg = ebml_elem(&[0x18, 0x53, 0x80, 0x67], &[info, tracks, cluster, cluster_max].concat());
        let (decoded, _) = decode_webm_media_native(&[ebml_hdr, seg].concat()).expect("decode");
        assert_eq!(decoded.frames.len(), 3);
        assert!(decoded.frames[0].a.is_some(), "frame 0 should carry matched alpha");
        assert!(decoded.frames[1].a.is_none(), "frame 1 lacked BlockAdditions and must not inherit stale alpha");
        assert!(decoded.frames[2].a.is_none(), "frame 2 lacked BlockAdditions and must not inherit stale alpha");
        assert!(decoded.frames[2].pts_secs.is_finite());
    }
}
