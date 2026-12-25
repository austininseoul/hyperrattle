// H.264 Constrained Baseline intra encoder: one IDR slice per frame, Intra16x16 + CAVLC.
//
// Every picture is an IDR, so nothing ever references a deblocked sample: `recon` holds the
// unfiltered reconstruction that intra prediction needs, and the loop filter runs only in the
// decoder. Table and clause numbers refer to ITU-T H.264.

/// Clause 7.4.5 / A.3.1: a macroblock may not exceed 128 + RawMbBits (3072 for 8-bit 4:2:0).
const MAX_MB_BITS: usize = 3200;

/// Raster position of each zigzag index in a 4x4 block (table 8-2, frame scan).
const ZIGZAG: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

/// (x, y) in 4x4 units of each luma block in coding order (figure 6-10).
const LUMA_BLOCKS: [(usize, usize); 16] = [
    (0, 0), (1, 0), (0, 1), (1, 1), (2, 0), (3, 0), (2, 1), (3, 1),
    (0, 2), (1, 2), (0, 3), (1, 3), (2, 2), (3, 2), (2, 3), (3, 3),
];

/// Forward quantiser multipliers and inverse scales per qp % 6, for the coefficient classes
/// "both indices even", "both odd" and "mixed".
const QUANT: [[i32; 3]; 6] = [
    [13107, 5243, 8066],
    [11916, 4660, 7490],
    [10082, 4194, 6554],
    [9362, 3647, 5825],
    [8192, 3355, 5243],
    [7282, 2893, 4559],
];
const DEQUANT: [[i32; 3]; 6] =
    [[10, 16, 13], [11, 18, 14], [13, 20, 16], [14, 23, 18], [16, 25, 20], [18, 29, 23]];

/// Table 8-15: chroma QP for qPI 30..=51 (identity below 30).
const CHROMA_QP: [u8; 22] =
    [29, 30, 31, 32, 32, 33, 34, 34, 35, 35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39];

/// Table 9-5 as (length, bits), indexed [nC class][total_coeff * 4 + trailing_ones].
/// nC >= 8 is a fixed 6-bit code and is computed.
const COEFF_TOKEN_LEN: [[u8; 68]; 3] = [
    [
        1, 0, 0, 0, 6, 2, 0, 0, 8, 6, 3, 0, 9, 8, 7, 5, 10, 9, 8, 6, 11, 10, 9, 7, 13, 11, 10, 8,
        13, 13, 11, 9, 13, 13, 13, 10, 14, 14, 13, 11, 14, 14, 14, 13, 15, 15, 14, 14, 15, 15, 15,
        14, 16, 15, 15, 15, 16, 16, 16, 15, 16, 16, 16, 16, 16, 16, 16, 16,
    ],
    [
        2, 0, 0, 0, 6, 2, 0, 0, 6, 5, 3, 0, 7, 6, 6, 4, 8, 6, 6, 4, 8, 7, 7, 5, 9, 8, 8, 6, 11, 9,
        9, 6, 11, 11, 11, 7, 12, 11, 11, 9, 12, 12, 12, 11, 12, 12, 12, 11, 13, 13, 13, 12, 13, 13,
        13, 13, 13, 14, 13, 13, 14, 14, 14, 13, 14, 14, 14, 14,
    ],
    [
        4, 0, 0, 0, 6, 4, 0, 0, 6, 5, 4, 0, 6, 5, 5, 4, 7, 5, 5, 4, 7, 5, 5, 4, 7, 6, 6, 4, 7, 6, 6,
        4, 8, 7, 7, 5, 8, 8, 7, 6, 9, 8, 8, 7, 9, 9, 8, 8, 9, 9, 9, 8, 10, 9, 9, 9, 10, 10, 10, 10,
        10, 10, 10, 10, 10, 10, 10, 10,
    ],
];
const COEFF_TOKEN_BITS: [[u8; 68]; 3] = [
    [
        1, 0, 0, 0, 5, 1, 0, 0, 7, 4, 1, 0, 7, 6, 5, 3, 7, 6, 5, 3, 7, 6, 5, 4, 15, 6, 5, 4, 11, 14,
        5, 4, 8, 10, 13, 4, 15, 14, 9, 4, 11, 10, 13, 12, 15, 14, 9, 12, 11, 10, 13, 8, 15, 1, 9,
        12, 11, 14, 13, 8, 7, 10, 9, 12, 4, 6, 5, 8,
    ],
    [
        3, 0, 0, 0, 11, 2, 0, 0, 7, 7, 3, 0, 7, 10, 9, 5, 7, 6, 5, 4, 4, 6, 5, 6, 7, 6, 5, 8, 15, 6,
        5, 4, 11, 14, 13, 4, 15, 10, 9, 4, 11, 14, 13, 12, 8, 10, 9, 8, 15, 14, 13, 12, 11, 10, 9,
        12, 7, 11, 6, 8, 9, 8, 10, 1, 7, 6, 5, 4,
    ],
    [
        15, 0, 0, 0, 15, 14, 0, 0, 11, 15, 13, 0, 8, 12, 14, 12, 15, 10, 11, 11, 11, 8, 9, 10, 9,
        14, 13, 9, 8, 10, 9, 8, 15, 14, 13, 13, 11, 14, 10, 12, 15, 10, 13, 12, 11, 14, 9, 12, 8,
        10, 13, 8, 13, 7, 9, 12, 9, 12, 11, 10, 5, 8, 7, 6, 1, 4, 3, 2,
    ],
];
const CHROMA_DC_TOKEN_LEN: [u8; 20] = [2, 0, 0, 0, 6, 1, 0, 0, 6, 6, 3, 0, 6, 7, 7, 6, 6, 8, 8, 7];
const CHROMA_DC_TOKEN_BITS: [u8; 20] =
    [1, 0, 0, 0, 7, 1, 0, 0, 4, 6, 1, 0, 3, 3, 2, 5, 2, 3, 2, 0];

/// Tables 9-7 and 9-8, indexed [total_coeff - 1][total_zeros].
const TOTAL_ZEROS_LEN: [&[u8]; 15] = [
    &[1, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 9],
    &[3, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 6, 6, 6, 6],
    &[4, 3, 3, 3, 4, 4, 3, 3, 4, 5, 5, 6, 5, 6],
    &[5, 3, 4, 4, 3, 3, 3, 4, 3, 4, 5, 5, 5],
    &[4, 4, 4, 3, 3, 3, 3, 3, 4, 5, 4, 5],
    &[6, 5, 3, 3, 3, 3, 3, 3, 4, 3, 6],
    &[6, 5, 3, 3, 3, 2, 3, 4, 3, 6],
    &[6, 4, 5, 3, 2, 2, 3, 3, 6],
    &[6, 6, 4, 2, 2, 3, 2, 5],
    &[5, 5, 3, 2, 2, 2, 4],
    &[4, 4, 3, 3, 1, 3],
    &[4, 4, 2, 1, 3],
    &[3, 3, 1, 2],
    &[2, 2, 1],
    &[1, 1],
];
const TOTAL_ZEROS_BITS: [&[u8]; 15] = [
    &[1, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 1],
    &[7, 6, 5, 4, 3, 5, 4, 3, 2, 3, 2, 3, 2, 1, 0],
    &[5, 7, 6, 5, 4, 3, 4, 3, 2, 3, 2, 1, 1, 0],
    &[3, 7, 5, 4, 6, 5, 4, 3, 3, 2, 2, 1, 0],
    &[5, 4, 3, 7, 6, 5, 4, 3, 2, 1, 1, 0],
    &[1, 1, 7, 6, 5, 4, 3, 2, 1, 1, 0],
    &[1, 1, 5, 4, 3, 3, 2, 1, 1, 0],
    &[1, 1, 1, 3, 3, 2, 2, 1, 0],
    &[1, 0, 1, 3, 2, 1, 1, 1],
    &[1, 0, 1, 3, 2, 1, 1],
    &[0, 1, 1, 2, 1, 3],
    &[0, 1, 1, 1, 1],
    &[0, 1, 1, 1],
    &[0, 1, 1],
    &[0, 1],
];
/// Table 9-9 (a).
const CHROMA_DC_ZEROS_LEN: [&[u8]; 3] = [&[1, 2, 3, 3], &[1, 2, 2], &[1, 1]];
const CHROMA_DC_ZEROS_BITS: [&[u8]; 3] = [&[1, 1, 1, 0], &[1, 1, 0], &[1, 0]];

/// Table 9-10, indexed [min(zeros_left, 7) - 1][run_before].
const RUN_LEN: [&[u8]; 7] = [
    &[1, 1],
    &[1, 2, 2],
    &[2, 2, 2, 2],
    &[2, 2, 2, 3, 3],
    &[2, 2, 3, 3, 3, 3],
    &[2, 3, 3, 3, 3, 3, 3],
    &[3, 3, 3, 3, 3, 3, 3, 4, 5, 6, 7, 8, 9, 10, 11],
];
const RUN_BITS: [&[u8]; 7] = [
    &[1, 0],
    &[1, 1, 0],
    &[3, 2, 1, 0],
    &[3, 2, 1, 1, 0],
    &[3, 2, 3, 2, 1, 0],
    &[3, 0, 1, 3, 2, 5, 4],
    &[7, 6, 5, 4, 3, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1],
];

/// Table A-1: (level_idc, MaxMBPS, MaxFS).
const LEVELS: [(u8, f64, usize); 19] = [
    (10, 1485.0, 99),
    (11, 3000.0, 396),
    (12, 6000.0, 396),
    (13, 11880.0, 396),
    (20, 11880.0, 396),
    (21, 19800.0, 792),
    (22, 20250.0, 1620),
    (30, 40500.0, 1620),
    (31, 108000.0, 3600),
    (32, 216000.0, 5120),
    (40, 245760.0, 8192),
    (42, 522240.0, 8704),
    (50, 589824.0, 22080),
    (51, 983040.0, 36864),
    (52, 2073600.0, 36864),
    (60, 4177920.0, 139264),
    (61, 8355840.0, 139264),
    (62, 16711680.0, 139264),
    (62, f64::INFINITY, usize::MAX),
];

#[derive(Default)]
struct BitWriter {
    buf: Vec<u8>,
    /// The low `pending` bits (always < 32) are not yet in `buf`; higher bits are stale.
    acc: u64,
    pending: u32,
}

impl BitWriter {
    #[inline]
    fn put(&mut self, value: u32, len: u32) {
        debug_assert!(len <= 32 && (len == 32 || value >> len == 0));
        self.acc = (self.acc << len) | u64::from(value);
        self.pending += len;
        if self.pending >= 32 {
            self.pending -= 32;
            self.buf.extend_from_slice(&((self.acc >> self.pending) as u32).to_be_bytes());
        }
    }

    fn flag(&mut self, value: bool) {
        self.put(u32::from(value), 1);
    }

    fn ue(&mut self, value: u32) {
        let code = value + 1;
        let len = 32 - code.leading_zeros();
        self.put(0, len - 1);
        self.put(code, len);
    }

    fn se(&mut self, value: i32) {
        self.ue(if value > 0 { value as u32 * 2 - 1 } else { value.unsigned_abs() * 2 });
    }

    fn bit_len(&self) -> usize {
        self.buf.len() * 8 + self.pending as usize
    }

    fn mark(&self) -> (usize, u64, u32) {
        (self.buf.len(), self.acc, self.pending)
    }

    fn rewind(&mut self, (len, acc, pending): (usize, u64, u32)) {
        self.buf.truncate(len);
        self.acc = acc;
        self.pending = pending;
    }

    /// Zero-pads to a byte boundary and moves every pending bit into `buf`.
    fn align(&mut self) {
        self.put(0, (8 - self.pending % 8) % 8);
        while self.pending > 0 {
            self.pending -= 8;
            self.buf.push((self.acc >> self.pending) as u8);
        }
    }

    fn trailing(&mut self) {
        self.put(1, 1);
        self.align();
    }
}

/// Appends a NAL unit, inserting emulation prevention bytes (clause 7.4.1).
fn append_nal(out: &mut Vec<u8>, header: u8, rbsp: &[u8]) {
    out.push(header);
    let mut zeros = 0;
    for &byte in rbsp {
        if zeros == 2 && byte <= 3 {
            out.push(3);
            zeros = 0;
        }
        out.push(byte);
        zeros = if byte == 0 { zeros + 1 } else { 0 };
    }
}

/// Quantiser state for one plane type. Coefficient classes follow `QUANT`.
struct Quantizer {
    mf: [i32; 16],
    scale: [i32; 16],
    qbits: u32,
    /// Intra rounding offset, 1/3 of a step.
    round: i32,
    qp: u32,
}

impl Quantizer {
    fn new(qp: u8) -> Self {
        let qp = u32::from(qp);
        let rem = (qp % 6) as usize;
        let class = |i: usize| match (i % 4 % 2, i / 4 % 2) {
            (0, 0) => 0,
            (1, 1) => 1,
            _ => 2,
        };
        let qbits = 15 + qp / 6;
        Self {
            mf: std::array::from_fn(|i| QUANT[rem][class(i)]),
            scale: std::array::from_fn(|i| DEQUANT[rem][class(i)] << (qp / 6)),
            qbits,
            round: (1 << qbits) / 3,
            qp,
        }
    }

    #[inline]
    fn dc(&self, value: i32) -> i32 {
        let level = (value.abs() * self.mf[0] + 2 * self.round) >> (self.qbits + 1);
        if value < 0 { -level } else { level }
    }

    /// Quantises the 15 AC coefficients into `levels` (zigzag) and leaves the dequantised values
    /// in `coeffs`. Returns whether any level is nonzero.
    #[inline]
    fn ac(&self, coeffs: &mut [i32; 16], levels: &mut [i16; 15]) -> bool {
        let mut any = 0;
        for (level, &pos) in levels.iter_mut().zip(&ZIGZAG[1..]) {
            let value = coeffs[pos];
            let magnitude = (value.abs() * self.mf[pos] + self.round) >> self.qbits;
            let signed = if value < 0 { -magnitude } else { magnitude };
            any |= magnitude;
            *level = signed as i16;
            coeffs[pos] = signed * self.scale[pos];
        }
        any != 0
    }
}

#[inline]
fn forward4x4(c: &mut [i32; 16]) {
    for i in 0..4 {
        let r = i * 4;
        let (s03, d03) = (c[r] + c[r + 3], c[r] - c[r + 3]);
        let (s12, d12) = (c[r + 1] + c[r + 2], c[r + 1] - c[r + 2]);
        c[r] = s03 + s12;
        c[r + 1] = 2 * d03 + d12;
        c[r + 2] = s03 - s12;
        c[r + 3] = d03 - 2 * d12;
    }
    for i in 0..4 {
        let (s03, d03) = (c[i] + c[i + 12], c[i] - c[i + 12]);
        let (s12, d12) = (c[i + 4] + c[i + 8], c[i + 4] - c[i + 8]);
        c[i] = s03 + s12;
        c[i + 4] = 2 * d03 + d12;
        c[i + 8] = s03 - s12;
        c[i + 12] = d03 - 2 * d12;
    }
}

/// Clause 8.5.12.2, including the final rounding shift.
#[inline]
fn inverse4x4(c: &mut [i32; 16]) {
    for i in 0..4 {
        let r = i * 4;
        let (e, f) = (c[r] + c[r + 2], c[r] - c[r + 2]);
        let (g, h) = ((c[r + 1] >> 1) - c[r + 3], c[r + 1] + (c[r + 3] >> 1));
        c[r] = e + h;
        c[r + 1] = f + g;
        c[r + 2] = f - g;
        c[r + 3] = e - h;
    }
    for i in 0..4 {
        let (e, f) = (c[i] + c[i + 8], c[i] - c[i + 8]);
        let (g, h) = ((c[i + 4] >> 1) - c[i + 12], c[i + 4] + (c[i + 12] >> 1));
        c[i] = (e + h + 32) >> 6;
        c[i + 4] = (f + g + 32) >> 6;
        c[i + 8] = (f - g + 32) >> 6;
        c[i + 12] = (e - h + 32) >> 6;
    }
}

/// 4x4 Hadamard, its own inverse up to scale.
fn hadamard4x4(c: &mut [i32; 16]) {
    let mut pass = |start: usize, step: usize| {
        let [a, b, d, e] = std::array::from_fn(|i| c[start + i * step]);
        let (s0, s1, d0, d1) = (a + e, b + d, a - e, b - d);
        c[start] = s0 + s1;
        c[start + step] = d0 + d1;
        c[start + 2 * step] = s0 - s1;
        c[start + 3 * step] = d0 - d1;
    };
    for i in 0..4 {
        pass(i * 4, 1);
    }
    for i in 0..4 {
        pass(i, 4);
    }
}

fn hadamard2x2([a, b, c, d]: [i32; 4]) -> [i32; 4] {
    [a + b + c + d, a - b + c - d, a + b - c - d, a - b - c + d]
}

/// nC of clause 9.2.1 from the neighbouring blocks' coefficient counts.
#[inline]
fn context(counts: &[u8], stride: usize, x: usize, y: usize) -> u8 {
    let at = y * stride + x;
    match (x > 0, y > 0) {
        (true, true) => (counts[at - 1] + counts[at - stride]).div_ceil(2),
        (true, false) => counts[at - 1],
        (false, true) => counts[at - stride],
        (false, false) => 0,
    }
}

/// residual_block_cavlc (clause 7.3.5.3.2). `levels` is in scan order; `nc` is `None` for chroma
/// DC. Returns total_coeff.
fn write_residual(bits: &mut BitWriter, levels: &[i16], nc: Option<u8>) -> u8 {
    // Nonzero levels and the zero run preceding each, highest frequency first.
    let mut values = [0i32; 16];
    let mut runs = [0u8; 16];
    let mut total = 0;
    let mut zeros = 0u8;
    for &level in levels.iter().rev() {
        if level != 0 {
            values[total] = i32::from(level);
            total += 1;
        } else if total > 0 {
            runs[total - 1] += 1;
            zeros += 1;
        }
    }
    let ones = values[..total].iter().take(3).take_while(|v| v.abs() == 1).count();
    let token = total * 4 + ones;
    let (code, len) = match nc {
        None => (CHROMA_DC_TOKEN_BITS[token], CHROMA_DC_TOKEN_LEN[token]),
        Some(8..) if total == 0 => (3, 6),
        Some(8..) => (((total - 1) * 4 + ones) as u8, 6),
        Some(n) => {
            let class = usize::from(n >= 2) + usize::from(n >= 4);
            (COEFF_TOKEN_BITS[class][token], COEFF_TOKEN_LEN[class][token])
        }
    };
    bits.put(u32::from(code), u32::from(len));
    if total == 0 {
        return 0;
    }

    for &value in &values[..ones] {
        bits.flag(value < 0);
    }
    let mut suffix_len = u32::from(total > 10 && ones < 3);
    for (i, &value) in values[..total].iter().enumerate().skip(ones) {
        let mut code = if value > 0 { value * 2 - 2 } else { -value * 2 - 1 } as u32;
        if i == ones && ones < 3 {
            code -= 2; // The first level after fewer than three trailing ones cannot be +-1.
        }
        let escape = if suffix_len == 0 { 30 } else { 15 << suffix_len };
        if code >= escape {
            // Baseline stops at level_prefix 15. QP >= 10 keeps |level| <= 2040, which fits.
            bits.put(1, 16);
            bits.put(code - escape, 12);
        } else if suffix_len > 0 {
            bits.put(1, (code >> suffix_len) + 1);
            bits.put(code & ((1 << suffix_len) - 1), suffix_len);
        } else if code < 14 {
            bits.put(1, code + 1);
        } else {
            bits.put(1, 15);
            bits.put(code - 14, 4);
        }
        suffix_len = suffix_len.max(1);
        if value.abs() > 3 << (suffix_len - 1) && suffix_len < 6 {
            suffix_len += 1;
        }
    }

    if total < levels.len() {
        let (lens, codes) = if nc.is_none() {
            (CHROMA_DC_ZEROS_LEN[total - 1], CHROMA_DC_ZEROS_BITS[total - 1])
        } else {
            (TOTAL_ZEROS_LEN[total - 1], TOTAL_ZEROS_BITS[total - 1])
        };
        bits.put(u32::from(codes[usize::from(zeros)]), u32::from(lens[usize::from(zeros)]));
    }
    let mut left = usize::from(zeros);
    for &run in &runs[..total - 1] {
        if left == 0 {
            break;
        }
        let (row, run) = (left.min(7) - 1, usize::from(run));
        bits.put(u32::from(RUN_BITS[row][run]), u32::from(RUN_LEN[row][run]));
        left -= run;
    }
    total as u8
}

/// A macroblock-aligned sample plane.
struct Plane {
    data: Vec<u8>,
    stride: usize,
}

impl Plane {
    fn new(width: usize, height: usize) -> Self {
        Self { data: vec![0; width * height], stride: width }
    }

    #[inline]
    fn copy_block<const N: usize>(&self, x: usize, y: usize) -> [[u8; N]; N] {
        let mut block = [[0; N]; N];
        for (row, line) in block.iter_mut().enumerate() {
            let at = (y + row) * self.stride + x;
            line.copy_from_slice(&self.data[at..at + N]);
        }
        block
    }

    #[inline]
    fn store_block<const N: usize>(&mut self, x: usize, y: usize, block: &[[u8; N]; N]) {
        for (row, line) in block.iter().enumerate() {
            let at = (y + row) * self.stride + x;
            self.data[at..at + N].copy_from_slice(line);
        }
    }

    /// Reconstructed row above and column left of a block, when inside the picture.
    #[inline]
    fn neighbours<const N: usize>(&self, x: usize, y: usize) -> (Option<[u8; N]>, Option<[u8; N]>) {
        let top = (y > 0).then(|| {
            let at = (y - 1) * self.stride + x;
            std::array::from_fn(|i| self.data[at + i])
        });
        let left =
            (x > 0).then(|| std::array::from_fn(|i| self.data[(y + i) * self.stride + x - 1]));
        (top, left)
    }

    /// Repeats the last column and row of the `width` x `height` picture into the padding.
    fn pad(&mut self, width: usize, height: usize) {
        for line in self.data.chunks_exact_mut(self.stride).take(height) {
            let edge = line[width - 1];
            line[width..].fill(edge);
        }
        let last = (height - 1) * self.stride;
        for at in (height * self.stride..self.data.len()).step_by(self.stride) {
            self.data.copy_within(last..last + self.stride, at);
        }
    }
}

#[inline]
fn sad<const N: usize>(a: &[[u8; N]; N], b: &[[u8; N]; N]) -> u32 {
    let mut total = 0;
    for (a, b) in a.iter().zip(b) {
        for (&a, &b) in a.iter().zip(b) {
            total += u32::from(a.abs_diff(b));
        }
    }
    total
}

fn sum(samples: &[u8]) -> u32 {
    samples.iter().map(|&s| u32::from(s)).sum()
}

/// Mean of whichever edges exist (equal, power-of-two lengths), or mid-grey.
fn dc_value(a: Option<&[u8]>, b: Option<&[u8]>) -> u8 {
    match (a, b) {
        (Some(a), Some(b)) => {
            let n = (a.len() + b.len()) as u32;
            ((sum(a) + sum(b) + n / 2) / n) as u8
        }
        (Some(edge), None) | (None, Some(edge)) => {
            let n = edge.len() as u32;
            ((sum(edge) + n / 2) / n) as u8
        }
        (None, None) => 128,
    }
}

/// Clause 8.3.4.1-3: the DC of each 4x4 chroma block uses its own edges, and the off-diagonal
/// blocks prefer the edge they touch.
fn chroma_dc_prediction(top: Option<&[u8; 8]>, left: Option<&[u8; 8]>) -> [[u8; 8]; 8] {
    let mut pred = [[0; 8]; 8];
    for by in 0..2 {
        for bx in 0..2 {
            let t = top.map(|t| &t[bx * 4..bx * 4 + 4]);
            let l = left.map(|l| &l[by * 4..by * 4 + 4]);
            let value = match (bx, by) {
                (1, 0) if t.is_some() => dc_value(t, None),
                (0, 1) if l.is_some() => dc_value(l, None),
                _ => dc_value(t, l),
            };
            for line in &mut pred[by * 4..by * 4 + 4] {
                line[bx * 4..bx * 4 + 4].fill(value);
            }
        }
    }
    pred
}

fn vertical<const N: usize>(top: [u8; N]) -> [[u8; N]; N] {
    [top; N]
}

fn horizontal<const N: usize>(left: [u8; N]) -> [[u8; N]; N] {
    left.map(|sample| [sample; N])
}

#[inline]
fn residual4x4<const N: usize>(
    src: &[[u8; N]; N],
    pred: &[[u8; N]; N],
    bx: usize,
    by: usize,
) -> [i32; 16] {
    let mut out = [0; 16];
    for y in 0..4 {
        let s = &src[by * 4 + y][bx * 4..bx * 4 + 4];
        let p = &pred[by * 4 + y][bx * 4..bx * 4 + 4];
        for x in 0..4 {
            out[y * 4 + x] = i32::from(s[x]) - i32::from(p[x]);
        }
    }
    out
}

/// Inverse transforms dequantised coefficients and adds them to the prediction in place.
#[inline]
fn reconstruct4x4<const N: usize>(
    block: &mut [[u8; N]; N],
    bx: usize,
    by: usize,
    coeffs: &mut [i32; 16],
    has_ac: bool,
) {
    if has_ac {
        inverse4x4(coeffs);
    } else {
        *coeffs = [(coeffs[0] + 32) >> 6; 16];
    }
    for y in 0..4 {
        let line = &mut block[by * 4 + y][bx * 4..bx * 4 + 4];
        for x in 0..4 {
            line[x] = (i32::from(line[x]) + coeffs[y * 4 + x]).clamp(0, 255) as u8;
        }
    }
}

/// Reads one RGBA pixel composited over black; pixels missing from the input are black.
#[inline]
fn pixel(row: &[u8], x: usize) -> [i32; 3] {
    match row.get(x * 4..x * 4 + 4) {
        Some(&[r, g, b, 255]) => [i32::from(r), i32::from(g), i32::from(b)],
        Some(&[r, g, b, a]) => {
            [r, g, b].map(|c| (i32::from(c) * i32::from(a) + 127) / 255)
        }
        _ => [0; 3],
    }
}

/// BT.709 limited-range luma in 16.16 fixed point.
#[inline]
fn luma([r, g, b]: [i32; 3]) -> u8 {
    ((11966 * r + 40254 * g + 4064 * b + (16 << 16) + (1 << 15)) >> 16) as u8
}

/// num_units_in_tick and time_scale; a frame lasts two ticks.
fn timing(fps: f64) -> (u32, u32) {
    let ntsc = fps * 1.001;
    if (fps - fps.round()).abs() < 1e-6 {
        (1, fps.round() as u32 * 2)
    } else if (ntsc - ntsc.round()).abs() < 1e-3 {
        (1001, ntsc.round() as u32 * 2000)
    } else {
        (1000, (fps * 2000.0).round() as u32)
    }
}

fn build_sps(mb_width: usize, mb_height: usize, width: usize, height: usize, fps: f64) -> Vec<u8> {
    let frame_mbs = mb_width * mb_height;
    let side = mb_width.max(mb_height);
    let level = LEVELS
        .iter()
        .find(|(_, max_mbps, max_fs)| {
            frame_mbs as f64 * fps <= *max_mbps
                && frame_mbs <= *max_fs
                && side.saturating_mul(side) <= max_fs.saturating_mul(8)
        })
        .map_or(62, |level| level.0);

    let mut b = BitWriter::default();
    b.put(66, 8); // profile_idc: Baseline
    b.put(0b1100_0000, 8); // constraint_set0 and constraint_set1: Constrained Baseline
    b.put(u32::from(level), 8);
    b.ue(0); // seq_parameter_set_id
    b.ue(0); // log2_max_frame_num_minus4
    b.ue(2); // pic_order_cnt_type: output order is decoding order
    b.ue(1); // max_num_ref_frames
    b.flag(false); // gaps_in_frame_num_value_allowed_flag
    b.ue(mb_width as u32 - 1);
    b.ue(mb_height as u32 - 1);
    b.flag(true); // frame_mbs_only_flag
    b.flag(true); // direct_8x8_inference_flag
    let crop_right = (mb_width * 16 - width) / 2;
    let crop_bottom = (mb_height * 16 - height) / 2;
    b.flag(crop_right + crop_bottom > 0);
    if crop_right + crop_bottom > 0 {
        b.ue(0);
        b.ue(crop_right as u32);
        b.ue(0);
        b.ue(crop_bottom as u32);
    }
    b.flag(true); // vui_parameters_present_flag
    b.flag(true); // aspect_ratio_info_present_flag
    b.put(1, 8); // square samples
    b.flag(false); // overscan_info_present_flag
    b.flag(true); // video_signal_type_present_flag
    b.put(5, 3); // video_format: unspecified
    b.flag(false); // video_full_range_flag
    b.flag(true); // colour_description_present_flag
    b.put(1, 8); // colour_primaries: BT.709
    b.put(1, 8); // transfer_characteristics: BT.709
    b.put(1, 8); // matrix_coefficients: BT.709
    b.flag(true); // chroma_loc_info_present_flag
    b.ue(1); // a 2x2 box average sits at the centre of its four luma samples
    b.ue(1);
    let (units, scale) = timing(fps);
    b.flag(true); // timing_info_present_flag
    b.put(units, 32);
    b.put(scale, 32);
    b.flag(true); // fixed_frame_rate_flag
    b.flag(false); // nal_hrd_parameters_present_flag
    b.flag(false); // vcl_hrd_parameters_present_flag
    b.flag(false); // pic_struct_present_flag
    b.flag(true); // bitstream_restriction_flag
    b.flag(true); // motion_vectors_over_pic_boundaries_flag
    b.ue(0); // max_bytes_per_pic_denom: unlimited
    b.ue(0); // max_bits_per_mb_denom: unlimited
    b.ue(16); // log2_max_mv_length_horizontal
    b.ue(16); // log2_max_mv_length_vertical
    b.ue(0); // max_num_reorder_frames
    b.ue(1); // max_dec_frame_buffering
    b.trailing();
    let mut nal = Vec::new();
    append_nal(&mut nal, 0x67, &b.buf);
    nal
}

fn build_pps(qp: u8) -> Vec<u8> {
    let mut b = BitWriter::default();
    b.ue(0); // pic_parameter_set_id
    b.ue(0); // seq_parameter_set_id
    b.flag(false); // entropy_coding_mode_flag: CAVLC
    b.flag(false); // bottom_field_pic_order_in_frame_present_flag
    b.ue(0); // num_slice_groups_minus1
    b.ue(0); // num_ref_idx_l0_default_active_minus1
    b.ue(0); // num_ref_idx_l1_default_active_minus1
    b.flag(false); // weighted_pred_flag
    b.put(0, 2); // weighted_bipred_idc
    b.se(i32::from(qp) - 26); // pic_init_qp_minus26
    b.se(0); // pic_init_qs_minus26
    b.se(0); // chroma_qp_index_offset
    b.flag(true); // deblocking_filter_control_present_flag
    b.flag(false); // constrained_intra_pred_flag
    b.flag(false); // redundant_pic_cnt_present_flag
    b.trailing();
    let mut nal = Vec::new();
    append_nal(&mut nal, 0x68, &b.buf);
    nal
}

/// H.264 Constrained Baseline, CAVLC, all-intra encoder (8-bit 4:2:0, BT.709 limited range).
pub struct H264Encoder {
    input_width: usize,
    width: usize,
    height: usize,
    mb_width: usize,
    mb_height: usize,
    luma_quant: Quantizer,
    chroma_quant: Quantizer,
    sps: Vec<u8>,
    pps: Vec<u8>,
    odd_idr: bool,
    /// Y, Cb, Cr.
    source: [Plane; 3],
    recon: [Plane; 3],
    /// total_coeff of every 4x4 block, for CAVLC contexts.
    counts: [Plane; 3],
    bits: BitWriter,
}

impl H264Encoder {
    /// `width`/`height` are display size (SPS cropping handles non-multiples of 16; odd sizes are
    /// rounded down to even). `qp` in 10..=40.
    pub fn new(width: u32, height: u32, fps: f64, qp: u8) -> Self {
        let qp = qp.clamp(10, 40);
        let chroma_qp = if qp < 30 { qp } else { CHROMA_QP[usize::from(qp) - 30] };
        let fps = if fps.is_finite() && fps > 0.0 { fps.clamp(0.001, 1000.0) } else { 30.0 };
        let input_width = width as usize;
        let width = (input_width & !1).max(2);
        let height = (height as usize & !1).max(2);
        let (mb_width, mb_height) = (width.div_ceil(16), height.div_ceil(16));
        let planes = |luma: usize| {
            [luma, luma / 2, luma / 2].map(|size| Plane::new(mb_width * size, mb_height * size))
        };
        Self {
            input_width,
            width,
            height,
            mb_width,
            mb_height,
            luma_quant: Quantizer::new(qp),
            chroma_quant: Quantizer::new(chroma_qp),
            sps: build_sps(mb_width, mb_height, width, height, fps),
            pps: build_pps(qp),
            odd_idr: false,
            source: planes(16),
            recon: planes(16),
            counts: planes(4),
            bits: BitWriter::default(),
        }
    }

    /// SPS NAL without start code.
    pub fn sps(&self) -> &[u8] {
        &self.sps
    }

    /// PPS NAL without start code.
    pub fn pps(&self) -> &[u8] {
        &self.pps
    }

    /// Encodes one straight-alpha sRGB RGBA8 frame (width*height*4) as an IDR access unit in
    /// AVCC form (4-byte length prefixes).
    pub fn encode(&mut self, rgba: &[u8]) -> Vec<u8> {
        self.convert(rgba);
        self.encode_planes()
    }

    /// Encodes one straight-alpha `ImageF32` pixel buffer (`[r,g,b,a]` floats in 0..=1) directly
    /// without allocating an intermediate RGBA8 slice, with explicit `odd_idr` parity for
    /// ITU-T H.264 alternating `idr_pic_id` during parallel multi-frame encoding.
    pub fn encode_f32(&mut self, rgba_f32: &[f32], odd_idr: bool) -> Vec<u8> {
        self.odd_idr = odd_idr;
        self.convert_f32(rgba_f32);
        self.encode_planes()
    }

    /// Encodes already-converted BT.709 4:2:0 planes directly into a CAVLC IDR access unit.
    pub fn encode_yuv420(&mut self, planes: &crate::export::craft_codecs::Yuv420Planes, odd_idr: bool) -> Vec<u8> {
        self.odd_idr = odd_idr;
        let [luma_plane, cb_plane, cr_plane] = &mut self.source;
        let pw = (planes.width as usize).min(self.width);
        let ph = (planes.height as usize).min(self.height);
        let src_w = planes.width as usize;
        for y in 0..ph {
            let s0 = y * src_w;
            let d0 = y * luma_plane.stride;
            luma_plane.data[d0..d0 + pw].copy_from_slice(&planes.y[s0..s0 + pw]);
        }
        let cw = pw / 2;
        let ch = ph / 2;
        let src_cw = src_w.div_ceil(2);
        for cy in 0..ch {
            let s0 = cy * src_cw;
            let d0 = cy * cb_plane.stride;
            cb_plane.data[d0..d0 + cw].copy_from_slice(&planes.u[s0..s0 + cw]);
            cr_plane.data[d0..d0 + cw].copy_from_slice(&planes.v[s0..s0 + cw]);
        }
        luma_plane.pad(self.width, self.height);
        cb_plane.pad(self.width / 2, self.height / 2);
        cr_plane.pad(self.width / 2, self.height / 2);
        self.encode_planes()
    }

    fn encode_planes(&mut self) -> Vec<u8> {
        self.bits.rewind((0, 0, 0));
        self.bits.ue(0); // first_mb_in_slice
        self.bits.ue(7); // slice_type: I, whole picture
        self.bits.ue(0); // pic_parameter_set_id
        self.bits.put(0, 4); // frame_num
        self.bits.ue(u32::from(self.odd_idr)); // idr_pic_id: must differ between adjacent IDRs
        self.bits.flag(false); // no_output_of_prior_pics_flag
        self.bits.flag(false); // long_term_reference_flag
        self.bits.se(0); // slice_qp_delta
        // The loop filter costs hard text edges 10 dB at qp 22; use it only to hide blocking.
        if self.luma_quant.qp < 30 {
            self.bits.ue(1); // disable_deblocking_filter_idc: off
        } else {
            self.bits.ue(0); // on, with default offsets
            self.bits.se(0);
            self.bits.se(0);
        }
        self.odd_idr = !self.odd_idr;
        for mb_y in 0..self.mb_height {
            for mb_x in 0..self.mb_width {
                self.encode_macroblock(mb_x, mb_y);
            }
        }
        self.bits.trailing();

        let rbsp = &self.bits.buf;
        let mut out = Vec::with_capacity(rbsp.len() + rbsp.len() / 128 + 16);
        out.extend_from_slice(&[0; 4]);
        append_nal(&mut out, 0x65, rbsp);
        let len = (out.len() - 4) as u32;
        out[..4].copy_from_slice(&len.to_be_bytes());
        out
    }

    fn convert(&mut self, rgba: &[u8]) {
        let pitch = self.input_width * 4;
        let row = |y: usize| rgba.get(y * pitch..(y + 1) * pitch).unwrap_or(&[]);
        let [luma_plane, cb_plane, cr_plane] = &mut self.source;
        let chroma_stride = cb_plane.stride;
        for (cy, lines) in luma_plane
            .data
            .chunks_exact_mut(luma_plane.stride * 2)
            .take(self.height / 2)
            .enumerate()
        {
            let (upper, lower) = lines.split_at_mut(luma_plane.stride);
            let (row0, row1) = (row(cy * 2), row(cy * 2 + 1));
            let at = cy * chroma_stride;
            let cb_line = &mut cb_plane.data[at..at + chroma_stride];
            let cr_line = &mut cr_plane.data[at..at + chroma_stride];
            for (cx, (((up, low), cb), cr)) in upper[..self.width]
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(lower[..self.width].as_chunks_mut::<2>().0.iter_mut())
                .zip(cb_line)
                .zip(cr_line)
                .enumerate()
            {
                let quad = [
                    pixel(row0, cx * 2),
                    pixel(row0, cx * 2 + 1),
                    pixel(row1, cx * 2),
                    pixel(row1, cx * 2 + 1),
                ];
                up[0] = luma(quad[0]);
                up[1] = luma(quad[1]);
                low[0] = luma(quad[2]);
                low[1] = luma(quad[3]);
                let [r, g, b]: [i32; 3] =
                    std::array::from_fn(|c| quad[0][c] + quad[1][c] + quad[2][c] + quad[3][c]);
                const OFFSET: i32 = (128 << 18) + (1 << 17);
                *cb = ((28784 * b - 6596 * r - 22188 * g + OFFSET) >> 18) as u8;
                *cr = ((28784 * r - 26145 * g - 2639 * b + OFFSET) >> 18) as u8;
            }
        }
        luma_plane.pad(self.width, self.height);
        cb_plane.pad(self.width / 2, self.height / 2);
        cr_plane.pad(self.width / 2, self.height / 2);
    }

    fn convert_f32(&mut self, rgba: &[f32]) {
        #[inline]
        fn pixel_f32(row: &[f32], x: usize) -> [i32; 3] {
            let i = x * 4;
            if i + 4 > row.len() {
                return [0; 3];
            }
            let a = row[i + 3].clamp(0.0, 1.0);
            if a <= 0.0 {
                return [0; 3];
            }
            let scale = a * 255.0;
            [
                (row[i].clamp(0.0, 1.0) * scale + 0.5) as i32,
                (row[i + 1].clamp(0.0, 1.0) * scale + 0.5) as i32,
                (row[i + 2].clamp(0.0, 1.0) * scale + 0.5) as i32,
            ]
        }

        let pitch = self.input_width * 4;
        let row = |y: usize| rgba.get(y * pitch..(y + 1) * pitch).unwrap_or(&[]);
        let [luma_plane, cb_plane, cr_plane] = &mut self.source;
        let chroma_stride = cb_plane.stride;
        for (cy, lines) in luma_plane
            .data
            .chunks_exact_mut(luma_plane.stride * 2)
            .take(self.height / 2)
            .enumerate()
        {
            let (upper, lower) = lines.split_at_mut(luma_plane.stride);
            let (row0, row1) = (row(cy * 2), row(cy * 2 + 1));
            let at = cy * chroma_stride;
            let cb_line = &mut cb_plane.data[at..at + chroma_stride];
            let cr_line = &mut cr_plane.data[at..at + chroma_stride];
            for (cx, (((up, low), cb), cr)) in upper[..self.width]
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(lower[..self.width].as_chunks_mut::<2>().0.iter_mut())
                .zip(cb_line)
                .zip(cr_line)
                .enumerate()
            {
                let quad = [
                    pixel_f32(row0, cx * 2),
                    pixel_f32(row0, cx * 2 + 1),
                    pixel_f32(row1, cx * 2),
                    pixel_f32(row1, cx * 2 + 1),
                ];
                up[0] = luma(quad[0]);
                up[1] = luma(quad[1]);
                low[0] = luma(quad[2]);
                low[1] = luma(quad[3]);
                let r = quad[0][0] + quad[1][0] + quad[2][0] + quad[3][0];
                let g = quad[0][1] + quad[1][1] + quad[2][1] + quad[3][1];
                let b = quad[0][2] + quad[1][2] + quad[2][2] + quad[3][2];
                const OFFSET: i32 = (128 << 18) + (1 << 17);
                *cb = ((28784 * b - 6596 * r - 22188 * g + OFFSET) >> 18) as u8;
                *cr = ((28784 * r - 26145 * g - 2639 * b + OFFSET) >> 18) as u8;
            }
        }
        luma_plane.pad(self.width, self.height);
        cb_plane.pad(self.width / 2, self.height / 2);
        cr_plane.pad(self.width / 2, self.height / 2);
    }

    fn encode_macroblock(&mut self, mb_x: usize, mb_y: usize) {
        // Luma: predict, transform, quantise, reconstruct.
        let (px, py) = (mb_x * 16, mb_y * 16);
        let src: [[u8; 16]; 16] = self.source[0].copy_block(px, py);
        let (top, left) = self.recon[0].neighbours::<16>(px, py);
        let dc = dc_value(top.as_ref().map(|t| &t[..]), left.as_ref().map(|l| &l[..]));
        let mut block = [[dc; 16]; 16];
        let mut luma_mode = 2;
        let mut best = sad(&src, &block);
        for (mode, candidate) in [(0, top.map(vertical)), (1, left.map(horizontal))] {
            if let Some(candidate) = candidate {
                let cost = sad(&src, &candidate);
                if cost < best {
                    (best, luma_mode, block) = (cost, mode, candidate);
                }
            }
        }

        let quant = &self.luma_quant;
        let mut coeffs = [[0i32; 16]; 16];
        let mut luma_ac = [[0i16; 15]; 16];
        let mut block_has_ac = [false; 16];
        let mut dc = [0i32; 16];
        for (i, &(bx, by)) in LUMA_BLOCKS.iter().enumerate() {
            let c = &mut coeffs[i];
            *c = residual4x4(&src, &block, bx, by);
            forward4x4(c);
            dc[by * 4 + bx] = c[0];
            block_has_ac[i] = quant.ac(c, &mut luma_ac[i]);
        }
        let has_luma_ac = block_has_ac.contains(&true);
        hadamard4x4(&mut dc);
        for value in &mut dc {
            *value = quant.dc(*value >> 1);
        }
        let luma_dc: [i16; 16] = std::array::from_fn(|i| dc[ZIGZAG[i]] as i16);
        hadamard4x4(&mut dc);
        for (i, &(bx, by)) in LUMA_BLOCKS.iter().enumerate() {
            // Clause 8.5.10; `scale` already contains the << (qp / 6).
            coeffs[i][0] = (dc[by * 4 + bx] * quant.scale[0] + 2) >> 2;
            reconstruct4x4(&mut block, bx, by, &mut coeffs[i], block_has_ac[i]);
        }
        self.recon[0].store_block(px, py, &block);

        // Chroma: both planes share one prediction mode.
        let (cx, cy) = (mb_x * 8, mb_y * 8);
        let chroma_src: [[[u8; 8]; 8]; 2] =
            std::array::from_fn(|p| self.source[p + 1].copy_block(cx, cy));
        let edges: [_; 2] = std::array::from_fn(|p| self.recon[p + 1].neighbours::<8>(cx, cy));
        let cost = |pred: &[[[u8; 8]; 8]; 2]| {
            sad(&chroma_src[0], &pred[0]) + sad(&chroma_src[1], &pred[1])
        };
        let mut chroma: [[[u8; 8]; 8]; 2] = std::array::from_fn(|p| {
            chroma_dc_prediction(edges[p].0.as_ref(), edges[p].1.as_ref())
        });
        let mut chroma_mode = 0;
        let mut best = cost(&chroma);
        let left = edges[0].1.zip(edges[1].1).map(|(a, b)| [horizontal(a), horizontal(b)]);
        let top = edges[0].0.zip(edges[1].0).map(|(a, b)| [vertical(a), vertical(b)]);
        for (mode, candidate) in [(1, left), (2, top)] {
            if let Some(candidate) = candidate {
                let cost = cost(&candidate);
                if cost < best {
                    (best, chroma_mode, chroma) = (cost, mode, candidate);
                }
            }
        }

        let quant = &self.chroma_quant;
        let mut chroma_dc = [[0i16; 4]; 2];
        let mut chroma_ac = [[[0i16; 15]; 4]; 2];
        let mut chroma_cbp = 0;
        for p in 0..2 {
            let mut coeffs = [[0i32; 16]; 4];
            let mut has_ac = [false; 4];
            for i in 0..4 {
                coeffs[i] = residual4x4(&chroma_src[p], &chroma[p], i % 2, i / 2);
                forward4x4(&mut coeffs[i]);
                has_ac[i] = quant.ac(&mut coeffs[i], &mut chroma_ac[p][i]);
            }
            let levels = hadamard2x2(std::array::from_fn(|i| coeffs[i][0])).map(|v| quant.dc(v));
            chroma_dc[p] = levels.map(|v| v as i16);
            if has_ac.contains(&true) {
                chroma_cbp = 2;
            } else if levels != [0; 4] {
                chroma_cbp = chroma_cbp.max(1);
            }
            let dc = hadamard2x2(levels);
            for i in 0..4 {
                coeffs[i][0] = (dc[i] * quant.scale[0]) >> 1;
                reconstruct4x4(&mut chroma[p], i % 2, i / 2, &mut coeffs[i], has_ac[i]);
            }
            self.recon[p + 1].store_block(cx, cy, &chroma[p]);
        }

        // Entropy coding.
        let mark = self.bits.mark();
        let start = self.bits.bit_len();
        let bits = &mut self.bits;
        bits.ue(1 + luma_mode + 4 * chroma_cbp + if has_luma_ac { 12 } else { 0 });
        bits.ue(chroma_mode);
        bits.se(0); // mb_qp_delta
        let counts = &mut self.counts[0];
        let (bx0, by0) = (mb_x * 4, mb_y * 4);
        write_residual(bits, &luma_dc, Some(context(&counts.data, counts.stride, bx0, by0)));
        for (levels, &(bx, by)) in luma_ac.iter().zip(&LUMA_BLOCKS) {
            let (x, y) = (bx0 + bx, by0 + by);
            counts.data[y * counts.stride + x] = if has_luma_ac {
                write_residual(bits, levels, Some(context(&counts.data, counts.stride, x, y)))
            } else {
                0
            };
        }
        if chroma_cbp > 0 {
            for levels in &chroma_dc {
                write_residual(bits, levels, None);
            }
        }
        for (levels, counts) in chroma_ac.iter().zip(&mut self.counts[1..]) {
            for (i, levels) in levels.iter().enumerate() {
                let (x, y) = (mb_x * 2 + i % 2, mb_y * 2 + i / 2);
                counts.data[y * counts.stride + x] = if chroma_cbp == 2 {
                    write_residual(bits, levels, Some(context(&counts.data, counts.stride, x, y)))
                } else {
                    0
                };
            }
        }

        if self.bits.bit_len() - start > MAX_MB_BITS {
            self.bits.rewind(mark);
            self.write_pcm(mb_x, mb_y, &src, &chroma_src);
        }
    }

    fn write_pcm(
        &mut self,
        mb_x: usize,
        mb_y: usize,
        luma: &[[u8; 16]; 16],
        chroma: &[[[u8; 8]; 8]; 2],
    ) {
        self.bits.ue(25); // mb_type: I_PCM
        self.bits.align();
        self.bits.buf.extend_from_slice(luma.as_flattened());
        self.bits.buf.extend_from_slice(chroma.as_flattened().as_flattened());
        self.recon[0].store_block(mb_x * 16, mb_y * 16, luma);
        self.recon[1].store_block(mb_x * 8, mb_y * 8, &chroma[0]);
        self.recon[2].store_block(mb_x * 8, mb_y * 8, &chroma[1]);
        // Clause 9.2.1: I_PCM neighbours count as 16 coefficients.
        self.counts[0].store_block(mb_x * 4, mb_y * 4, &[[16; 4]; 4]);
        for counts in &mut self.counts[1..] {
            counts.store_block(mb_x * 2, mb_y * 2, &[[16; 2]; 2]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gradient, hard-edged and noise thirds, integer-only so hashes are portable.
    fn frame(width: usize, height: usize) -> Vec<u8> {
        let mut seed = 12345u32;
        let mut out = Vec::new();
        for y in 0..height {
            for x in 0..width {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let [r, g, b, _] = match x * 3 / width {
                    0 => [(x * 255 / width) as u8, (y * 255 / height) as u8, 90, 0],
                    1 if (x / 3 + y / 5) % 2 == 0 => [240; 4],
                    1 => [20, 24, 60, 0],
                    _ => seed.to_le_bytes(),
                };
                out.extend_from_slice(&[r, g, b, 255]);
            }
        }
        out
    }

    fn fnv(data: &[u8]) -> u64 {
        data.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
    }

    #[test]
    fn code_tables_are_prefix_free() {
        let check = |name: &str, lens: &[u8], bits: &[u8]| {
            let codes: Vec<_> = lens.iter().zip(bits).filter(|(l, _)| **l > 0).collect();
            for (i, (la, a)) in codes.iter().enumerate() {
                for (lb, b) in &codes[i + 1..] {
                    let n = **la.min(lb);
                    assert_ne!(u32::from(**a) >> (*la - n), u32::from(**b) >> (*lb - n), "{name}");
                }
            }
        };
        for i in 0..3 {
            check("coeff_token", &COEFF_TOKEN_LEN[i], &COEFF_TOKEN_BITS[i]);
            check("chroma zeros", CHROMA_DC_ZEROS_LEN[i], CHROMA_DC_ZEROS_BITS[i]);
        }
        check("chroma token", &CHROMA_DC_TOKEN_LEN, &CHROMA_DC_TOKEN_BITS);
        for i in 0..15 {
            check("total_zeros", TOTAL_ZEROS_LEN[i], TOTAL_ZEROS_BITS[i]);
        }
        for i in 0..7 {
            check("run_before", RUN_LEN[i], RUN_BITS[i]);
        }
    }

    #[test]
    fn emulation_prevention_escapes_start_codes() {
        let mut out = Vec::new();
        append_nal(&mut out, 0x65, &[0, 0, 0, 0, 1, 0, 0, 4, 0, 0, 3]);
        assert_eq!(out, [0x65, 0, 0, 3, 0, 0, 3, 1, 0, 0, 4, 0, 0, 3, 3]);
    }

    #[test]
    fn alpha_composites_over_black_and_short_input_is_black() {
        let mut encoder = H264Encoder::new(16, 16, 30.0, 22);
        encoder.convert(&[255, 255, 255, 0].repeat(256));
        assert!(encoder.source[0].data.iter().all(|&y| y == 16));
        encoder.convert(&[255; 1024]);
        assert!(encoder.source[0].data.iter().all(|&y| y == 235));
        assert!(encoder.source[1].data.iter().all(|&c| c == 128));
        encoder.encode(&[]);
        assert!(encoder.source[0].data.iter().all(|&y| y == 16));
    }

    #[test]
    fn degenerate_sizes_do_not_panic() {
        for (w, h) in [(0, 0), (1, 1), (3, 17), (35, 19)] {
            let mut encoder = H264Encoder::new(w, h, f64::NAN, 0);
            assert!(encoder.encode(&vec![200; (w * h * 4) as usize]).len() > 5);
        }
    }

    #[test]
    fn level_follows_size_and_rate() {
        for (w, h, fps, level) in [(320, 180, 30.0, 13), (1920, 1080, 30.0, 40), (1920, 1080, 60.0, 42), (3840, 2160, 60.0, 52)] {
            assert_eq!(H264Encoder::new(w, h, fps, 22).sps()[..4], [0x67, 66, 0xC0, level]);
        }
    }

    /// Hashes of streams whose ffmpeg 6.1 decode matched `recon` sample for sample.
    #[test]
    fn streams_match_verified_output() {
        let hashes = [10, 22, 40].map(|qp| {
            let mut encoder = H264Encoder::new(98, 50, 30.0, qp);
            let rgba = frame(98, 50);
            let first = encoder.encode(&rgba);
            let second = encoder.encode(&rgba);
            assert_ne!(first, second, "idr_pic_id must alternate");
            assert_eq!(first, encoder.encode(&rgba));
            assert_eq!(first[..4], (first.len() as u32 - 4).to_be_bytes());
            fnv(&first)
        });
        assert_eq!(hashes, GOLDEN);
    }

    const GOLDEN: [u64; 3] =
        [16104980643383594895, 10589025862044779443, 12723217053436481728];
}
