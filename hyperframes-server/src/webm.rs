//! Exact frame times for the engine's WebM files.
//!
//! The engine rounds the duration of one frame to whole milliseconds and multiplies it, so times
//! drift by up to half a millisecond a frame, and they stop at 32.767 s, the limit of one cluster.

const SEGMENT: &[u8] = &[0x18, 0x53, 0x80, 0x67];
const CLUSTER: &[u8] = &[0x1f, 0x43, 0xb6, 0x75];
const TIMECODE: &[u8] = &[0xe7];
const SIMPLE_BLOCK: &[u8] = &[0xa3];
/// Track number and time offset, which come first in a block.
const BLOCK_HEAD: usize = 3;

/// Rewrites a file that holds one video track. `None` if the layout is not the expected one.
pub fn retime(file: &[u8], fps: f64) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(file.len() + 1024);
    let mut rest = file;
    while !rest.is_empty() {
        let (id, body, next) = element(rest)?;
        if id == SEGMENT {
            push(&mut out, id, &segment(body, fps)?);
        } else {
            push(&mut out, id, body);
        }
        rest = next;
    }
    Some(out)
}

fn segment(mut rest: &[u8], fps: f64) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(rest.len() + 1024);
    let mut frame = 0u32;
    while !rest.is_empty() {
        let (id, mut blocks, next) = element(rest)?;
        rest = next;
        if id != CLUSTER {
            push(&mut out, id, blocks);
            continue;
        }
        let mut start = 0;
        let mut cluster = Vec::new();
        while !blocks.is_empty() {
            let (id, block, next) = element(blocks)?;
            blocks = next;
            if id != SIMPLE_BLOCK {
                continue;
            }
            let time = (f64::from(frame) * 1000.0 / fps).round() as u64;
            frame += 1;
            let offset = match i16::try_from(time - start) {
                Ok(offset) if !cluster.is_empty() => offset,
                _ => {
                    if !cluster.is_empty() {
                        push(&mut out, CLUSTER, &cluster);
                        cluster.clear();
                    }
                    start = time;
                    push(&mut cluster, TIMECODE, &time.to_be_bytes());
                    0
                }
            };
            let mut timed = Vec::with_capacity(block.len());
            timed.push(*block.first()?);
            timed.extend_from_slice(&offset.to_be_bytes());
            timed.extend_from_slice(block.get(BLOCK_HEAD..)?);
            push(&mut cluster, SIMPLE_BLOCK, &timed);
        }
        push(&mut out, CLUSTER, &cluster);
    }
    Some(out)
}

/// Splits off the first EBML element: its id, its content, and what follows it.
fn element(bytes: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let (id, rest) = bytes.split_at_checked(bytes.first()?.leading_zeros() as usize + 1)?;
    let first = *rest.first()?;
    let (size, rest) = rest.split_at_checked(first.leading_zeros() as usize + 1)?;
    let marker = 0x80u8.checked_shr(first.leading_zeros())?;
    let size = size.iter().skip(1).fold(u64::from(first ^ marker), |n, b| (n << 8) | u64::from(*b));
    let (body, rest) = rest.split_at_checked(usize::try_from(size).ok()?)?;
    Some((id, body, rest))
}

fn push(out: &mut Vec<u8>, id: &[u8], body: &[u8]) {
    out.extend_from_slice(id);
    // A size of eight bytes: a marker bit and 56 bits of length.
    out.extend_from_slice(&((1u64 << 56) | body.len() as u64).to_be_bytes());
    out.extend_from_slice(body);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattlefx_engine::export::{WebmVideoCodec, encode_webm};
    use rattlefx_engine::model::ImageF32;

    fn times(file: &[u8]) -> Option<Vec<u64>> {
        let (_, _, rest) = element(file)?;
        let (_, mut rest, _) = element(rest)?;
        let mut times = Vec::new();
        while !rest.is_empty() {
            let (id, mut blocks, next) = element(rest)?;
            rest = next;
            let mut start = 0;
            while id == CLUSTER && !blocks.is_empty() {
                let (id, body, next) = element(blocks)?;
                blocks = next;
                if id == TIMECODE {
                    start = body.iter().fold(0, |n, b| (n << 8) | u64::from(*b));
                } else {
                    times.push(start + u64::from(u16::from_be_bytes([*body.get(1)?, *body.get(2)?])));
                }
            }
        }
        Some(times)
    }

    #[test]
    fn frames_keep_their_time() -> Result<(), Box<dyn std::error::Error>> {
        for (fps, count) in [(30.0, 300u32), (60.0, 60), (23.976, 48), (2.0, 200), (0.01, 3)] {
            let frames = vec![ImageF32::filled(16, 16, [0.5, 0.5, 0.5, 1.0]); count as usize];
            let file = encode_webm(&frames, None, fps, WebmVideoCodec::Vp9)?;
            let exact: Vec<u64> = (0..count).map(|i| (f64::from(i) * 1000.0 / fps).round() as u64).collect();
            assert_eq!(times(&retime(&file, fps).ok_or("layout")?), Some(exact), "{fps}");
        }
        Ok(())
    }
}
