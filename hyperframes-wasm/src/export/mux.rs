//! MP4 and WebM containers for a single, constant-frame-rate video track.

/// One coded frame in decode order (= presentation order, no B-frames).
pub struct Sample {
    pub data: Vec<u8>,
    pub key: bool,
}

/// Codec configuration carried in the sample entry.
pub enum CodecConfig {
    /// `avcC` record.
    Avc(Vec<u8>),
    /// `av1C` record.
    Av1(Vec<u8>),
}

/// Track geometry; the frame rate is exactly `rate_num / rate_den`.
#[derive(Clone, Copy)]
pub struct TrackInfo {
    pub width: u16,
    pub height: u16,
    pub rate_num: u32,
    pub rate_den: u32,
}

/// `AVCDecoderConfigurationRecord` for Baseline (no High-profile extension); `None` when the SPS
/// or PPS cannot be described.
pub fn avcc(sps: &[u8], pps: &[u8]) -> Option<Vec<u8>> {
    let profile = sps.get(1..4)?;
    let (sps_len, pps_len) = (u16::try_from(sps.len()).ok()?, u16::try_from(pps.len()).ok()?);
    if pps.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(11 + sps.len() + pps.len());
    out.push(1);
    out.extend_from_slice(profile);
    out.extend_from_slice(&[0xFF, 0xE1]); // 4-byte NAL lengths, one SPS
    out.extend_from_slice(&sps_len.to_be_bytes());
    out.extend_from_slice(sps);
    out.push(1);
    out.extend_from_slice(&pps_len.to_be_bytes());
    out.extend_from_slice(pps);
    Some(out)
}

// --- MP4 ------------------------------------------------------------------

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn mp4_box(out: &mut Vec<u8>, kind: &[u8; 4], body: impl FnOnce(&mut Vec<u8>)) {
    let at = out.len();
    put_u32(out, 0);
    out.extend_from_slice(kind);
    body(out);
    let size = (out.len() - at) as u32;
    out[at..at + 4].copy_from_slice(&size.to_be_bytes());
}

fn full_box(out: &mut Vec<u8>, kind: &[u8; 4], flags: u32, body: impl FnOnce(&mut Vec<u8>)) {
    mp4_box(out, kind, |o| {
        put_u32(o, flags);
        body(o);
    });
}

fn put_matrix(out: &mut Vec<u8>) {
    for v in [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000] {
        put_u32(out, v);
    }
}

/// Muxes a faststart MP4 (`moov` before `mdat`). The caller guarantees
/// `samples.len() * rate_den` fits in `u32`.
pub fn mp4(track: TrackInfo, config: &CodecConfig, samples: Vec<Sample>) -> Vec<u8> {
    let mut out = Vec::new();
    mp4_box(&mut out, b"ftyp", |o| {
        o.extend_from_slice(b"isom");
        put_u32(o, 0x200);
        o.extend_from_slice(b"isomiso2mp41");
        o.extend_from_slice(match config {
            CodecConfig::Avc(_) => b"avc1",
            CodecConfig::Av1(_) => b"av01",
        });
    });

    let payload: u64 = samples.iter().map(|s| s.data.len() as u64).sum();
    // 32-bit offsets and sizes hold unless the file nears 4 GiB; the slack covers moov.
    let large = payload + samples.len() as u64 * 32 + 65_536 > u64::from(u32::MAX);
    let mdat_header = if large { 16 } else { 8 };

    // moov's size does not depend on the offsets inside it, so measure, then write.
    let moov_at = out.len();
    write_moov(&mut out, track, config, &samples, 0, large);
    let data_at = (out.len() + mdat_header) as u64;
    out.truncate(moov_at);
    out.reserve_exact((data_at + payload) as usize - moov_at);
    write_moov(&mut out, track, config, &samples, data_at, large);

    if large {
        put_u32(&mut out, 1);
        out.extend_from_slice(b"mdat");
        out.extend_from_slice(&(payload + 16).to_be_bytes());
    } else {
        put_u32(&mut out, (payload + 8) as u32);
        out.extend_from_slice(b"mdat");
    }
    for sample in samples {
        out.extend_from_slice(&sample.data);
    }
    out
}

fn write_moov(
    out: &mut Vec<u8>,
    track: TrackInfo,
    config: &CodecConfig,
    samples: &[Sample],
    data_at: u64,
    large: bool,
) {
    let timescale = track.rate_num;
    let duration = samples.len() as u32 * track.rate_den;
    mp4_box(out, b"moov", |o| {
        full_box(o, b"mvhd", 0, |o| {
            for v in [0, 0, timescale, duration, 0x10000] {
                put_u32(o, v);
            }
            o.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]); // volume, reserved
            put_matrix(o);
            o.extend_from_slice(&[0; 24]);
            put_u32(o, 2); // next track id
        });
        mp4_box(o, b"trak", |o| {
            full_box(o, b"tkhd", 3, |o| {
                for v in [0, 0, 1, 0, duration, 0, 0, 0, 0] {
                    put_u32(o, v);
                }
                put_matrix(o);
                put_u32(o, u32::from(track.width) << 16);
                put_u32(o, u32::from(track.height) << 16);
            });
            mp4_box(o, b"mdia", |o| {
                full_box(o, b"mdhd", 0, |o| {
                    for v in [0, 0, timescale, duration, 0x55C4_0000] {
                        put_u32(o, v); // language "und"
                    }
                });
                full_box(o, b"hdlr", 0, |o| {
                    put_u32(o, 0);
                    o.extend_from_slice(b"vide");
                    o.extend_from_slice(&[0; 12]);
                    o.extend_from_slice(b"VideoHandler\0");
                });
                mp4_box(o, b"minf", |o| {
                    full_box(o, b"vmhd", 1, |o| o.extend_from_slice(&[0; 8]));
                    mp4_box(o, b"dinf", |o| {
                        full_box(o, b"dref", 0, |o| {
                            put_u32(o, 1);
                            full_box(o, b"url ", 1, |_| {});
                        });
                    });
                    mp4_box(o, b"stbl", |o| write_stbl(o, track, config, samples, data_at, large));
                });
            });
        });
    });
}

fn write_stbl(
    out: &mut Vec<u8>,
    track: TrackInfo,
    config: &CodecConfig,
    samples: &[Sample],
    data_at: u64,
    large: bool,
) {
    let count = samples.len() as u32;
    full_box(out, b"stsd", 0, |o| {
        put_u32(o, 1);
        let (entry, record_kind, record) = match config {
            CodecConfig::Avc(record) => (b"avc1", b"avcC", record),
            CodecConfig::Av1(record) => (b"av01", b"av1C", record),
        };
        mp4_box(o, entry, |o| {
            o.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]); // reserved, data reference 1
            o.extend_from_slice(&[0; 16]);
            put_u16(o, track.width);
            put_u16(o, track.height);
            put_u32(o, 0x0048_0000); // 72 dpi
            put_u32(o, 0x0048_0000);
            put_u32(o, 0);
            put_u16(o, 1); // frames per sample
            o.extend_from_slice(&[0; 32]); // compressor name
            put_u16(o, 24);
            put_u16(o, 0xFFFF);
            mp4_box(o, record_kind, |o| o.extend_from_slice(record));
            mp4_box(o, b"colr", |o| {
                o.extend_from_slice(b"nclx");
                for v in [1, 1, 1] {
                    put_u16(o, v); // BT.709 primaries, transfer, matrix
                }
                o.push(0); // limited range
            });
        });
    });
    full_box(out, b"stts", 0, |o| {
        for v in [1, count, track.rate_den] {
            put_u32(o, v);
        }
    });
    full_box(out, b"stss", 0, |o| {
        put_u32(o, samples.iter().filter(|s| s.key).count() as u32);
        for (n, _) in (1..).zip(samples).filter(|(_, s)| s.key) {
            put_u32(o, n);
        }
    });

    // About one second per chunk.
    let per_chunk = (track.rate_num / track.rate_den).max(1);
    let full_chunks = count / per_chunk;
    let tail = count % per_chunk;
    full_box(out, b"stsc", 0, |o| {
        let mut runs = Vec::with_capacity(2);
        if full_chunks > 0 {
            runs.push([1, per_chunk, 1]);
        }
        if tail > 0 {
            runs.push([full_chunks + 1, tail, 1]);
        }
        put_u32(o, runs.len() as u32);
        for v in runs.into_iter().flatten() {
            put_u32(o, v);
        }
    });
    full_box(out, b"stsz", 0, |o| {
        put_u32(o, 0);
        put_u32(o, count);
        for sample in samples {
            put_u32(o, sample.data.len() as u32);
        }
    });
    full_box(out, if large { b"co64" } else { b"stco" }, 0, |o| {
        put_u32(o, full_chunks + u32::from(tail > 0));
        let mut at = data_at;
        for chunk in samples.chunks(per_chunk as usize) {
            if large {
                o.extend_from_slice(&at.to_be_bytes());
            } else {
                put_u32(o, at as u32);
            }
            at += chunk.iter().map(|s| s.data.len() as u64).sum::<u64>();
        }
    });
}

// --- WebM -----------------------------------------------------------------

/// Longest span one cluster may cover: SimpleBlock timestamps are signed 16-bit milliseconds.
const MAX_CLUSTER_MS: u64 = 30_000;

fn ebml_id(out: &mut Vec<u8>, id: u32) {
    let skip = id.leading_zeros() as usize / 8;
    out.extend_from_slice(&id.to_be_bytes()[skip..]);
}

/// Bytes needed for `size` as an EBML varint (the all-ones pattern is reserved).
fn ebml_size_len(size: u64) -> usize {
    (1..8).find(|n| size + 1 < 1 << (7 * n)).unwrap_or(8)
}

fn ebml_size(out: &mut Vec<u8>, size: u64, len: usize) {
    let coded = size | 1 << (7 * len);
    out.extend_from_slice(&coded.to_be_bytes()[8 - len..]);
}

fn ebml(out: &mut Vec<u8>, id: u32, body: &[u8]) {
    ebml_id(out, id);
    ebml_size(out, body.len() as u64, ebml_size_len(body.len() as u64));
    out.extend_from_slice(body);
}

/// Always 8 value bytes, so element sizes never depend on the value.
fn ebml_uint(out: &mut Vec<u8>, id: u32, v: u64) {
    ebml(out, id, &v.to_be_bytes());
}

fn ebml_master(out: &mut Vec<u8>, id: u32, body: impl FnOnce(&mut Vec<u8>)) {
    let mut inner = Vec::new();
    body(&mut inner);
    ebml(out, id, &inner);
}

struct Cluster {
    first: usize,
    end: usize,
    time: u64,
    body_len: u64,
}

fn block_len(sample: &Sample) -> u64 {
    let body = sample.data.len() as u64 + 4;
    1 + ebml_size_len(body) as u64 + body
}

/// Muxes AV1 into WebM with the index (Cues) ahead of the media. `av1c` is the CodecPrivate.
pub fn webm(track: TrackInfo, av1c: &[u8], samples: Vec<Sample>) -> Vec<u8> {
    let scale = |frame: usize, unit: u64| {
        let (num, den) = (u64::from(track.rate_num), u64::from(track.rate_den));
        (frame as u64 * den * unit + num / 2) / num
    };
    let millis = |frame: usize| scale(frame, 1000);

    // Clusters start at keyframes so that every cue lands on a decodable block.
    let mut clusters: Vec<Cluster> = Vec::new();
    for (i, sample) in samples.iter().enumerate() {
        let time = millis(i);
        match clusters.last_mut() {
            Some(c) if !sample.key && time - c.time <= MAX_CLUSTER_MS => {
                c.end = i + 1;
                c.body_len += block_len(sample);
            }
            // The cluster Timestamp element is 10 bytes.
            _ => clusters.push(Cluster { first: i, end: i + 1, time, body_len: 10 + block_len(sample) }),
        }
    }

    let mut info = Vec::new();
    ebml_master(&mut info, 0x1549_A966, |o| {
        ebml_uint(o, 0x2A_D7B1, 1_000_000); // TimestampScale: 1 ms
        let duration = samples.len() as f64 * 1000.0 * f64::from(track.rate_den) / f64::from(track.rate_num);
        ebml(o, 0x4489, &duration.to_be_bytes());
        ebml(o, 0x4D80, b"HyperRattle");
        ebml(o, 0x5741, b"HyperRattle");
    });

    let mut tracks = Vec::new();
    ebml_master(&mut tracks, 0x1654_AE6B, |o| {
        ebml_master(o, 0xAE, |o| {
            ebml_uint(o, 0xD7, 1); // TrackNumber
            ebml_uint(o, 0x73C5, 1); // TrackUID
            ebml_uint(o, 0x83, 1); // video
            ebml_uint(o, 0x9C, 0); // FlagLacing
            ebml_uint(o, 0x23_E383, scale(1, 1_000_000_000)); // DefaultDuration, ns
            ebml(o, 0x86, b"V_AV1");
            ebml(o, 0x63A2, av1c);
            ebml_master(o, 0xE0, |o| {
                ebml_uint(o, 0xB0, u64::from(track.width));
                ebml_uint(o, 0xBA, u64::from(track.height));
                ebml_master(o, 0x55B0, |o| {
                    for id in [0x55B1, 0x55BA, 0x55BB, 0x55B9] {
                        ebml_uint(o, id, 1); // BT.709 matrix, transfer, primaries; limited range
                    }
                });
            });
        });
    });

    let cues = |clusters_at: u64| {
        let mut out = Vec::new();
        ebml_master(&mut out, 0x1C53_BB6B, |o| {
            let mut at = clusters_at;
            for c in &clusters {
                if samples[c.first].key {
                    ebml_master(o, 0xBB, |o| {
                        ebml_uint(o, 0xB3, c.time);
                        ebml_master(o, 0xB7, |o| {
                            ebml_uint(o, 0xF7, 1);
                            ebml_uint(o, 0xF1, at);
                        });
                    });
                }
                at += 4 + ebml_size_len(c.body_len) as u64 + c.body_len;
            }
        });
        out
    };
    let seek_head = |positions: [(u32, u64); 3]| {
        let mut out = Vec::new();
        ebml_master(&mut out, 0x114D_9B74, |o| {
            for (id, at) in positions {
                ebml_master(o, 0x4DBB, |o| {
                    ebml(o, 0x53AB, &id.to_be_bytes());
                    ebml_uint(o, 0x53AC, at);
                });
            }
        });
        out
    };

    // Positions are relative to the start of the Segment body.
    let info_at = seek_head([(0, 0); 3]).len() as u64;
    let tracks_at = info_at + info.len() as u64;
    let cues_at = tracks_at + tracks.len() as u64;
    let clusters_at = cues_at + cues(0).len() as u64;
    let clusters_len: u64 =
        clusters.iter().map(|c| 4 + ebml_size_len(c.body_len) as u64 + c.body_len).sum();
    let segment_len = clusters_at + clusters_len;

    let mut out = Vec::with_capacity(segment_len as usize + 128);
    ebml_master(&mut out, 0x1A45_DFA3, |o| {
        ebml(o, 0x4286, &[1]);
        ebml(o, 0x42F7, &[1]);
        ebml(o, 0x42F2, &[4]);
        ebml(o, 0x42F3, &[8]);
        ebml(o, 0x4282, b"webm");
        ebml(o, 0x4287, &[4]);
        ebml(o, 0x4285, &[2]);
    });
    ebml_id(&mut out, 0x1853_8067);
    ebml_size(&mut out, segment_len, 8);
    out.extend(seek_head([(0x1549_A966, info_at), (0x1654_AE6B, tracks_at), (0x1C53_BB6B, cues_at)]));
    out.extend(info);
    out.extend(tracks);
    out.extend(cues(clusters_at));

    let mut samples = samples.into_iter();
    for c in &clusters {
        ebml_id(&mut out, 0x1F43_B675);
        ebml_size(&mut out, c.body_len, ebml_size_len(c.body_len));
        ebml_uint(&mut out, 0xE7, c.time);
        for (i, sample) in (c.first..c.end).zip(samples.by_ref()) {
            let body = sample.data.len() as u64 + 4;
            out.push(0xA3);
            ebml_size(&mut out, body, ebml_size_len(body));
            out.push(0x81); // track 1
            out.extend_from_slice(&((millis(i) - c.time) as i16).to_be_bytes());
            out.push(if sample.key { 0x80 } else { 0 });
            out.extend_from_slice(&sample.data);
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Body of the box at `path`; `stsd` and sample-entry headers are skipped on descent.
    pub(crate) fn find<'a>(mut data: &'a [u8], path: &[&str]) -> &'a [u8] {
        for (depth, name) in path.iter().enumerate() {
            loop {
                let size = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
                if &data[4..8] == name.as_bytes() {
                    data = &data[8..size];
                    break;
                }
                data = &data[size..];
            }
            if depth + 1 < path.len() {
                data = match *name {
                    "stsd" => &data[8..],
                    "avc1" | "av01" => &data[78..],
                    _ => data,
                };
            }
        }
        data
    }

    fn u32s(data: &[u8]) -> Vec<u32> {
        data.chunks_exact(4).map(|c| u32::from_be_bytes(c.try_into().unwrap())).collect()
    }

    fn track() -> TrackInfo {
        TrackInfo { width: 64, height: 32, rate_num: 3000, rate_den: 1001 }
    }

    /// Sample `i` is `i + 1` copies of byte `i`; keyframe every `gop`.
    fn samples(n: u8, gop: u8) -> Vec<Sample> {
        (0..n).map(|i| Sample { data: vec![i; i as usize + 1], key: i % gop == 0 }).collect()
    }

    /// Follows stsc/stsz/stco exactly as a demuxer does.
    fn demux(file: &[u8]) -> Vec<Vec<u8>> {
        let stbl = find(file, &["moov", "trak", "mdia", "minf", "stbl"]);
        let runs = u32s(&find(stbl, &["stsc"])[8..]);
        let sizes = u32s(&find(stbl, &["stsz"])[12..]);
        let mut sizes = sizes.into_iter();
        let mut out = Vec::new();
        for (chunk, at) in (1u32..).zip(u32s(&find(stbl, &["stco"])[8..])) {
            let mut at = at as usize;
            let per = runs.chunks(3).rev().find(|r| r[0] <= chunk).unwrap()[1];
            for size in sizes.by_ref().take(per as usize) {
                out.push(file[at..at + size as usize].to_vec());
                at += size as usize;
            }
        }
        out
    }

    #[test]
    fn mp4_tables_address_every_sample() {
        for n in [1, 2, 7] {
            let file = mp4(track(), &CodecConfig::Av1(vec![0x81, 0, 0, 0]), samples(n, 3));
            let want: Vec<_> = samples(n, 3).into_iter().map(|s| s.data).collect();
            assert_eq!(demux(&file), want, "{n} samples");
            let stbl = find(&file, &["moov", "trak", "mdia", "minf", "stbl"]);
            assert_eq!(u32s(find(stbl, &["stts"])), [0, 1, u32::from(n), 1001]);
            let keys: Vec<u32> = (1..=u32::from(n)).step_by(3).collect();
            assert_eq!(u32s(&find(stbl, &["stss"])[8..]), keys);
            assert_eq!(&u32s(find(&file, &["moov", "trak", "mdia", "mdhd"]))[3..5], [3000, 1001 * u32::from(n)]);
            assert_eq!(find(stbl, &["stsd", "av01", "colr"]), b"nclx\0\x01\0\x01\0\x01\0");
        }
    }

    #[test]
    fn avcc_describes_parameter_sets() {
        assert_eq!(
            avcc(&[0x67, 66, 0xC0, 31, 9], &[0x68, 7]).unwrap(),
            [1, 66, 0xC0, 31, 0xFF, 0xE1, 0, 5, 0x67, 66, 0xC0, 31, 9, 1, 0, 2, 0x68, 7]
        );
        assert!(avcc(&[], &[]).is_none());
    }

    /// `(id, body offset, body)` of each child element.
    fn children(data: &[u8]) -> Vec<(u32, usize, &[u8])> {
        let (mut out, mut at) = (Vec::new(), 0);
        while at < data.len() {
            let id_len = data[at].leading_zeros() as usize + 1;
            let id = data[at..at + id_len].iter().fold(0, |v, b| v << 8 | u32::from(*b));
            let s = at + id_len;
            let size_len = data[s].leading_zeros() as usize + 1;
            let size = data[s..s + size_len].iter().fold(0u64, |v, b| v << 8 | u64::from(*b)) & !(1 << (7 * size_len));
            let body = s + size_len;
            out.push((id, at, &data[body..body + size as usize]));
            at = body + size as usize;
        }
        out
    }

    fn uint(data: &[u8]) -> u64 {
        data.iter().fold(0, |v, b| v << 8 | u64::from(*b))
    }

    #[test]
    fn webm_cues_point_at_keyframe_clusters() {
        // 130 samples of up to 130 bytes crosses the 1- to 2-byte size boundary; the long GOP at
        // ~3 fps crosses the 16-bit block timestamp limit.
        let file = webm(track(), &[0x81, 1, 2, 3], samples(130, 120));
        let top = children(&file);
        assert_eq!(top.len(), 2);
        let segment = top[1].2;
        let parts = children(segment);
        let cues = parts.iter().find(|p| p.0 == 0x1C53_BB6B).unwrap();
        let points = children(cues.2);
        assert_eq!(points.len(), 2);
        for (point, frame) in points.iter().zip([0u8, 120]) {
            let fields = children(point.2);
            assert_eq!(uint(fields[0].2), (f64::from(frame) * 1001.0 / 3.0).round() as u64);
            let position = uint(children(fields[1].2)[1].2) as usize;
            let cluster = parts.iter().find(|p| p.1 == position).unwrap();
            assert_eq!(cluster.0, 0x1F43_B675);
            let block = children(cluster.2)[1].2;
            assert_eq!((block[3], block[4]), (0x80, frame));
        }
        for seek in children(parts[0].2) {
            let f = children(seek.2);
            assert!(parts.iter().any(|p| p.1 as u64 == uint(f[1].2) && u64::from(p.0) == uint(f[0].2)));
        }
        let mut frame = 0;
        for cluster in parts.iter().filter(|p| p.0 == 0x1F43_B675) {
            let blocks = children(cluster.2);
            let base = uint(blocks[0].2) as f64;
            for block in &blocks[1..] {
                let rel = i16::from_be_bytes([block.2[1], block.2[2]]);
                assert!(rel >= 0);
                assert_eq!(base + f64::from(rel), (f64::from(frame) * 1001.0 / 3.0).round());
                assert_eq!(block.2[4..], vec![frame as u8; frame as usize + 1]);
                frame += 1;
            }
        }
        assert_eq!(frame, 130);
    }
}
