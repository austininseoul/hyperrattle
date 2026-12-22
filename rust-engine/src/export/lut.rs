//! Pure-Rust `.cube` (1D & 3D LUT) and `.3dl` parser and trilinear 3D LUT evaluator.

#![forbid(unsafe_code)]

use crate::model::ImageF32;

/// Parsed 1D or 3D color lookup table.
#[derive(Clone, Debug, PartialEq)]
pub enum ColorLut {
    Lut1D {
        title: String,
        domain_min: [f32; 3],
        domain_max: [f32; 3],
        table: Vec<[f32; 3]>,
    },
    Lut3D {
        title: String,
        size: usize,
        domain_min: [f32; 3],
        domain_max: [f32; 3],
        /// Entries indexed as `r + size * (g + size * b)` (standard `.cube` red-fastest order).
        table: Vec<[f32; 3]>,
    },
}

impl ColorLut {
    /// Parses an Adobe/Iridas `.cube` 1D or 3D LUT from UTF-8 text.
    pub fn parse_cube(text: &str) -> Result<Self, String> {
        let mut title = String::new();
        let mut domain_min = [0.0f32; 3];
        let mut domain_max = [1.0f32; 3];
        let mut size_1d: Option<usize> = None;
        let mut size_3d: Option<usize> = None;
        let mut table: Vec<[f32; 3]> = Vec::new();

        for raw_line in text.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if let Some(rest) = line.strip_prefix("TITLE") {
                title = rest.trim().trim_matches('"').to_string();
                continue;
            }
            if let Some(rest) = line.strip_prefix("LUT_1D_SIZE") {
                size_1d = Some(rest.trim().parse::<usize>().map_err(|e| format!("Invalid LUT_1D_SIZE: {e}"))?);
                continue;
            }
            if let Some(rest) = line.strip_prefix("LUT_3D_SIZE") {
                size_3d = Some(rest.trim().parse::<usize>().map_err(|e| format!("Invalid LUT_3D_SIZE: {e}"))?);
                continue;
            }
            if let Some(rest) = line.strip_prefix("DOMAIN_MIN") {
                domain_min = parse_triple_f32(rest, "DOMAIN_MIN")?;
                continue;
            }
            if let Some(rest) = line.strip_prefix("DOMAIN_MAX") {
                domain_max = parse_triple_f32(rest, "DOMAIN_MAX")?;
                continue;
            }
            if line.starts_with("LUT_") {
                continue;
            }
            // Data row: 3 floats
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() == 3
                && let (Ok(r), Ok(g), Ok(b)) = (parts[0].parse::<f32>(), parts[1].parse::<f32>(), parts[2].parse::<f32>())
            {
                table.push([r, g, b]);
            }
        }

        if let Some(n) = size_3d {
            if n < 2 {
                return Err(format!("Invalid LUT_3D_SIZE {n}: must be >= 2"));
            }
            let expected = n * n * n;
            if table.len() != expected {
                return Err(format!(".cube 3D LUT expected {expected} entries for size {n}, found {}", table.len()));
            }
            Ok(Self::Lut3D { title, size: n, domain_min, domain_max, table })
        } else if let Some(n) = size_1d {
            if n < 2 {
                return Err(format!("Invalid LUT_1D_SIZE {n}: must be >= 2"));
            }
            if table.len() != n {
                return Err(format!(".cube 1D LUT expected {n} entries, found {}", table.len()));
            }
            Ok(Self::Lut1D { title, domain_min, domain_max, table })
        } else {
            Err(".cube file missing LUT_1D_SIZE or LUT_3D_SIZE".to_string())
        }
    }

    /// Parses an Autodesk Lustre / Flame `.3dl` 3D LUT from UTF-8 text.
    ///
    /// Supports standard integer output scaling (12-bit 4095, 10-bit 1023, 16-bit 65535, or float `0..1`).
    /// Converts `.3dl` blue-fastest ordering to canonical red-fastest `r + size * (g + size * b)` ordering.
    pub fn parse_3dl(text: &str) -> Result<Self, String> {
        let mut shaper_len: Option<usize> = None;
        let mut rows: Vec<[f32; 3]> = Vec::new();
        let mut max_val = 0.0f32;

        for raw_line in text.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() || line.starts_with("3DMESH") || line.starts_with("Mesh") {
                continue;
            }
            let nums: Result<Vec<f32>, _> = line.split_whitespace().map(|tok| tok.parse::<f32>()).collect();
            let Ok(nums) = nums else {
                continue;
            };
            if nums.len() == 3 {
                for &v in &nums {
                    if v > max_val {
                        max_val = v;
                    }
                }
                rows.push([nums[0], nums[1], nums[2]]);
            } else if nums.len() >= 2 && shaper_len.is_none() {
                // Shaper / input grid row (e.g. `0 64 128 ... 1023`)
                shaper_len = Some(nums.len());
            }
        }

        if rows.is_empty() {
            return Err(".3dl file contains no LUT entries".to_string());
        }
        let size = shaper_len.unwrap_or_else(|| (rows.len() as f64).cbrt().round() as usize);
        if size < 2 || size * size * size != rows.len() {
            return Err(format!(".3dl entry count {} is not a valid cube (inferred size {size})", rows.len()));
        }

        // Determine normalization divisor from peak value
        let scale = if max_val <= 1.0001 {
            1.0
        } else if max_val <= 1023.5 {
            1023.0
        } else if max_val <= 4095.5 {
            4095.0
        } else if max_val <= 65535.5 {
            65535.0
        } else {
            max_val
        };

        // .3dl iterates red outermost, green middle, blue innermost -> reorder to red-fastest.
        let mut table = vec![[0.0f32; 3]; rows.len()];
        let mut src_idx = 0usize;
        for r in 0..size {
            for g in 0..size {
                for b in 0..size {
                    let v = rows[src_idx];
                    src_idx += 1;
                    let dst_idx = r + size * (g + size * b);
                    table[dst_idx] = [v[0] / scale, v[1] / scale, v[2] / scale];
                }
            }
        }

        Ok(Self::Lut3D {
            title: String::new(),
            size,
            domain_min: [0.0; 3],
            domain_max: [1.0; 3],
            table,
        })
    }

    /// Evaluates the LUT at a single RGB triplet using linear (1D) or trilinear (3D) interpolation.
    pub fn evaluate(&self, rgb: [f32; 3]) -> [f32; 3] {
        match self {
            Self::Lut1D { domain_min, domain_max, table, .. } => {
                if table.len() < 2 {
                    return rgb;
                }
                let n = (table.len() - 1) as f32;
                let mut out = [0.0f32; 3];
                for c in 0..3 {
                    let span = (domain_max[c] - domain_min[c]).max(1e-7);
                    let u = ((rgb[c] - domain_min[c]) / span).clamp(0.0, 1.0) * n;
                    let i0 = (u.floor() as usize).min(table.len() - 2);
                    let f = u - i0 as f32;
                    out[c] = table[i0][c] + (table[i0 + 1][c] - table[i0][c]) * f;
                }
                out
            }
            Self::Lut3D { size, domain_min, domain_max, table, .. } => {
                let s = *size;
                if s < 2 || table.len() < s * s * s {
                    return rgb;
                }
                let max_i = (s - 1) as f32;
                let norm = |v: f32, lo: f32, hi: f32| -> f32 {
                    let span = (hi - lo).max(1e-7);
                    ((v - lo) / span).clamp(0.0, 1.0) * max_i
                };
                let fr = norm(rgb[0], domain_min[0], domain_max[0]);
                let fg = norm(rgb[1], domain_min[1], domain_max[1]);
                let fb = norm(rgb[2], domain_min[2], domain_max[2]);

                let r0 = (fr.floor() as usize).min(s - 2);
                let g0 = (fg.floor() as usize).min(s - 2);
                let b0 = (fb.floor() as usize).min(s - 2);
                let dr = fr - r0 as f32;
                let dg = fg - g0 as f32;
                let db = fb - b0 as f32;

                let at = |r: usize, g: usize, b: usize| table[r + s * (g + s * b)];
                let c000 = at(r0, g0, b0);
                let c100 = at(r0 + 1, g0, b0);
                let c010 = at(r0, g0 + 1, b0);
                let c110 = at(r0 + 1, g0 + 1, b0);
                let c001 = at(r0, g0, b0 + 1);
                let c101 = at(r0 + 1, g0, b0 + 1);
                let c011 = at(r0, g0 + 1, b0 + 1);
                let c111 = at(r0 + 1, g0 + 1, b0 + 1);

                let mut out = [0.0f32; 3];
                for ch in 0..3 {
                    let c00 = c000[ch] + (c100[ch] - c000[ch]) * dr;
                    let c10 = c010[ch] + (c110[ch] - c010[ch]) * dr;
                    let c01 = c001[ch] + (c101[ch] - c001[ch]) * dr;
                    let c11 = c011[ch] + (c111[ch] - c011[ch]) * dr;
                    let c0 = c00 + (c10 - c00) * dg;
                    let c1 = c01 + (c11 - c01) * dg;
                    out[ch] = c0 + (c1 - c0) * db;
                }
                out
            }
        }
    }

    /// Applies the LUT to an [`ImageF32`] with blend `intensity` (`0.0..=1.0`), preserving alpha.
    pub fn apply_to_image(&self, image: &ImageF32, intensity: f32) -> ImageF32 {
        let mix = intensity.clamp(0.0, 1.0);
        let mut out = image.clone();
        for px in out.data.chunks_exact_mut(4) {
            let mapped = self.evaluate([px[0], px[1], px[2]]);
            px[0] += (mapped[0] - px[0]) * mix;
            px[1] += (mapped[1] - px[1]) * mix;
            px[2] += (mapped[2] - px[2]) * mix;
        }
        out
    }
}

fn parse_triple_f32(rest: &str, label: &str) -> Result<[f32; 3], String> {
    let parts: Vec<&str> = rest.split_whitespace().collect();
    if parts.len() != 3 {
        return Err(format!("Expected 3 floats for {label}"));
    }
    Ok([
        parts[0].parse::<f32>().map_err(|e| format!("Invalid {label}[0]: {e}"))?,
        parts[1].parse::<f32>().map_err(|e| format!("Invalid {label}[1]: {e}"))?,
        parts[2].parse::<f32>().map_err(|e| format!("Invalid {label}[2]: {e}"))?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cube_3d_trilinear_and_1d_evaluation() {
        // 2x2x2 channel-swapping 3D LUT (R <-> B)
        let cube = r#"
TITLE "Swap RB"
LUT_3D_SIZE 2
DOMAIN_MIN 0.0 0.0 0.0
DOMAIN_MAX 1.0 1.0 1.0
0.0 0.0 0.0
0.0 0.0 1.0
0.0 1.0 0.0
0.0 1.0 1.0
1.0 0.0 0.0
1.0 0.0 1.0
1.0 1.0 0.0
1.0 1.0 1.0
"#;
        let lut = ColorLut::parse_cube(cube).unwrap();
        let res = lut.evaluate([0.25, 0.5, 0.75]);
        assert!((res[0] - 0.75).abs() < 1e-5);
        assert!((res[1] - 0.5).abs() < 1e-5);
        assert!((res[2] - 0.25).abs() < 1e-5);

        let cube_1d = "LUT_1D_SIZE 3\n0.0 0.0 0.0\n0.25 0.5 0.75\n1.0 1.0 1.0\n";
        let lut1 = ColorLut::parse_cube(cube_1d).unwrap();
        let r1 = lut1.evaluate([0.5, 0.5, 0.5]);
        assert!((r1[0] - 0.25).abs() < 1e-5);
        assert!((r1[2] - 0.75).abs() < 1e-5);
    }

    #[test]
    fn parse_3dl_12bit_identity_and_tint() {
        let mut text = String::from("0 1023\n");
        for r in 0..2 {
            for g in 0..2 {
                for b in 0..2 {
                    text.push_str(&format!("{} {} {}\n", r * 4095, g * 4095, b * 4095));
                }
            }
        }
        let lut = ColorLut::parse_3dl(&text).unwrap();
        let out = lut.evaluate([0.2, 0.6, 0.9]);
        assert!((out[0] - 0.2).abs() < 1e-3);
        assert!((out[1] - 0.6).abs() < 1e-3);
        assert!((out[2] - 0.9).abs() < 1e-3);
    }
}
