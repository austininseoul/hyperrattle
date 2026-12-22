// AUTO-GENERATED from crates/color (.rt) by tools/rattle_to_rust.py
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_patterns, clippy::all)]


/// Color representations, sRGB/linear conversions, fixed-point HSL,
/// premultiplication, luminance, and ALL 38 EffectCraft blend modes for RattleFX (L0).
/// Pure integer fixed-point math for deterministic verification.

use crate::rt_core::geom::{FP_SCALE, clamp_i32, clamp_i64, clamp_u32, sqrt_u64};

pub const BLEND_MODE_COUNT: u32 = 38;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    pub fn new(r: u8, g: u8, b: u8, a: u8) -> Rgba8 {
        Rgba8 { r, g, b, a }
    }

    pub fn transparent() -> Rgba8 {
        Rgba8 { r: 0, g: 0, b: 0, a: 0 }
    }

    pub fn white() -> Rgba8 {
        Rgba8 { r: 255, g: 255, b: 255, a: 255 }
    }

    pub fn black() -> Rgba8 {
        Rgba8 { r: 0, g: 0, b: 0, a: 255 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba16 {
    pub r: u16,
    pub g: u16,
    pub b: u16,
    pub a: u16,
}

impl Rgba16 {
    pub fn new(r: u16, g: u16, b: u16, a: u16) -> Rgba16 {
        Rgba16 { r, g, b, a }
    }

    pub fn transparent() -> Rgba16 {
        Rgba16 { r: 0, g: 0, b: 0, a: 0 }
    }

    pub fn from_rgba8(px: Rgba8) -> Rgba16 {
        Rgba16 {
            r: (px.r as u16) * 257u16,
            g: (px.g as u16) * 257u16,
            b: (px.b as u16) * 257u16,
            a: (px.a as u16) * 257u16,
        }
    }

    pub fn to_rgba8(self) -> Rgba8 {
        Rgba8 {
            r: (((self.r as u32) * 255u32 + 32_767u32) / 65_535u32) as u8,
            g: (((self.g as u32) * 255u32 + 32_767u32) / 65_535u32) as u8,
            b: (((self.b as u32) * 255u32 + 32_767u32) / 65_535u32) as u8,
            a: (((self.a as u32) * 255u32 + 32_767u32) / 65_535u32) as u8,
        }
    }
}

/// Fixed-point HSL:
/// - `h`: Hue in millidegrees (`0..360_000`)
/// - `s`: Saturation in `0..=10_000` (`FP_SCALE` = 100%)
/// - `l`: Lightness in `0..=10_000` (`FP_SCALE` = 100%)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HslFp {
    pub h: i64,
    pub s: i64,
    pub l: i64,
}

/// All 38 EffectCraft / After Effects layer blend modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendMode {
    Normal,
    Dissolve,
    DancingDissolve,
    Darken,
    Multiply,
    ColorBurn,
    ClassicColorBurn,
    LinearBurn,
    DarkerColor,
    Add,
    Lighten,
    Screen,
    ColorDodge,
    ClassicColorDodge,
    LinearDodge,
    LighterColor,
    Overlay,
    SoftLight,
    HardLight,
    LinearLight,
    VividLight,
    PinLight,
    HardMix,
    Difference,
    ClassicDifference,
    Exclusion,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
    StencilAlpha,
    StencilLuma,
    SilhouetteAlpha,
    SilhouetteLuma,
    AlphaAdd,
    LuminescentPremul,
}

impl BlendMode {
    pub fn to_u8(self) -> u8 {
        match self {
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

    pub fn from_u8(v: u8) -> BlendMode {
        match v {
            0 => BlendMode::Normal,
            1 => BlendMode::Dissolve,
            2 => BlendMode::DancingDissolve,
            3 => BlendMode::Darken,
            4 => BlendMode::Multiply,
            5 => BlendMode::ColorBurn,
            6 => BlendMode::ClassicColorBurn,
            7 => BlendMode::LinearBurn,
            8 => BlendMode::DarkerColor,
            9 => BlendMode::Add,
            10 => BlendMode::Lighten,
            11 => BlendMode::Screen,
            12 => BlendMode::ColorDodge,
            13 => BlendMode::ClassicColorDodge,
            14 => BlendMode::LinearDodge,
            15 => BlendMode::LighterColor,
            16 => BlendMode::Overlay,
            17 => BlendMode::SoftLight,
            18 => BlendMode::HardLight,
            19 => BlendMode::LinearLight,
            20 => BlendMode::VividLight,
            21 => BlendMode::PinLight,
            22 => BlendMode::HardMix,
            23 => BlendMode::Difference,
            24 => BlendMode::ClassicDifference,
            25 => BlendMode::Exclusion,
            26 => BlendMode::Subtract,
            27 => BlendMode::Divide,
            28 => BlendMode::Hue,
            29 => BlendMode::Saturation,
            30 => BlendMode::Color,
            31 => BlendMode::Luminosity,
            32 => BlendMode::StencilAlpha,
            33 => BlendMode::StencilLuma,
            34 => BlendMode::SilhouetteAlpha,
            35 => BlendMode::SilhouetteLuma,
            36 => BlendMode::AlphaAdd,
            37 => BlendMode::LuminescentPremul,
            _ => BlendMode::Normal,
        }
    }
}

pub fn clamp_u8_i32(v: i32) -> u8
{
    clamp_i32(v, 0, 255) as u8
}

pub fn clamp_u8_u32(v: u32) -> u8
{
    if v > 255 { 255 } else { v as u8 }
}

/// Rec. 709 integer luminance (`0..=255`): `0.2126 R + 0.7152 G + 0.0722 B` (~54/256, 183/256, 19/256).
pub fn luma_8(px: Rgba8) -> u8
{
    let num: u32 = 54u32 * (px.r as u32) + 183u32 * (px.g as u32) + 19u32 * (px.b as u32);
    ((num + 128u32) / 256u32) as u8
}

/// Rec. 601 integer luminance for W3C/Photoshop HSL blend modes (`0.299 R + 0.587 G + 0.114 B`).
fn luma_601_u8(r: u8, g: u8, b: u8) -> u8 {
    let num: u32 = 77u32 * (r as u32) + 150u32 * (g as u32) + 29u32 * (b as u32);
    ((num + 128u32) / 256u32) as u8
}

/// Premultiplies straight RGBA8 pixel channels by alpha.
pub fn premultiply_8(px: Rgba8) -> Rgba8 {
    let a = px.a as u32;
    Rgba8 {
        r: (((px.r as u32) * a + 127u32) / 255u32) as u8,
        g: (((px.g as u32) * a + 127u32) / 255u32) as u8,
        b: (((px.b as u32) * a + 127u32) / 255u32) as u8,
        a: px.a,
    }
}

/// Unpremultiplies premultiplied RGBA8 pixel channels back to straight alpha.
pub fn unpremultiply_8(px: Rgba8) -> Rgba8 {
    if px.a == 0 {
        return Rgba8::transparent();
    }
    if px.a == 255 {
        return px;
    }
    let a = px.a as u32;
    let half = a / 2;
    Rgba8 {
        r: clamp_u8_u32(((px.r as u32) * 255u32 + half) / a),
        g: clamp_u8_u32(((px.g as u32) * 255u32 + half) / a),
        b: clamp_u8_u32(((px.b as u32) * 255u32 + half) / a),
        a: px.a,
    }
}

/// Exact IEC 61966-2-1 sRGB (0..=255) -> 16-bit linear (0..=65535) lookup table.
const SRGB_TO_LINEAR_LUT: [u16; 256] = [
        0,    20,    40,    60,    80,    99,   119,   139,
      159,   179,   199,   219,   241,   264,   288,   313,
      340,   367,   396,   427,   458,   491,   526,   562,
      599,   637,   677,   718,   761,   805,   851,   898,
      947,   997,  1048,  1101,  1156,  1212,  1270,  1330,
     1391,  1453,  1517,  1583,  1651,  1720,  1790,  1863,
     1937,  2013,  2090,  2170,  2250,  2333,  2418,  2504,
     2592,  2681,  2773,  2866,  2961,  3058,  3157,  3258,
     3360,  3464,  3570,  3678,  3788,  3900,  4014,  4129,
     4247,  4366,  4488,  4611,  4736,  4864,  4993,  5124,
     5257,  5392,  5530,  5669,  5810,  5953,  6099,  6246,
     6395,  6547,  6700,  6856,  7014,  7174,  7335,  7500,
     7666,  7834,  8004,  8177,  8352,  8528,  8708,  8889,
     9072,  9258,  9445,  9635,  9828, 10022, 10219, 10417,
    10619, 10822, 11028, 11235, 11446, 11658, 11873, 12090,
    12309, 12530, 12754, 12980, 13209, 13440, 13673, 13909,
    14146, 14387, 14629, 14874, 15122, 15371, 15623, 15878,
    16135, 16394, 16656, 16920, 17187, 17456, 17727, 18001,
    18277, 18556, 18837, 19121, 19407, 19696, 19987, 20281,
    20577, 20876, 21177, 21481, 21787, 22096, 22407, 22721,
    23038, 23357, 23678, 24002, 24329, 24658, 24990, 25325,
    25662, 26001, 26344, 26688, 27036, 27386, 27739, 28094,
    28452, 28813, 29176, 29542, 29911, 30282, 30656, 31033,
    31412, 31794, 32179, 32567, 32957, 33350, 33745, 34143,
    34544, 34948, 35355, 35764, 36176, 36591, 37008, 37429,
    37852, 38278, 38706, 39138, 39572, 40009, 40449, 40891,
    41337, 41785, 42236, 42690, 43147, 43606, 44069, 44534,
    45002, 45473, 45947, 46423, 46903, 47385, 47871, 48359,
    48850, 49344, 49841, 50341, 50844, 51349, 51858, 52369,
    52884, 53401, 53921, 54445, 54971, 55500, 56032, 56567,
    57105, 57646, 58190, 58737, 59287, 59840, 60396, 60955,
    61517, 62082, 62650, 63221, 63795, 64372, 64952, 65535,
];

/// Converts an 8-bit sRGB channel to 16-bit linear light (`0..=65535`).
pub fn srgb_to_linear_u16(s: u8) -> u16 {
    SRGB_TO_LINEAR_LUT[s as usize]
}

/// Converts a 16-bit linear light value (`0..=65535`) to the nearest 8-bit sRGB code value.
pub fn linear_to_srgb_u8(lin: u16) -> u8
{
    if lin == 0 {
        return 0;
    }
    if lin >= 65_535 {
        return 255;
    }
    let mut lo: usize = 0;
    let mut hi: usize = 255;
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        if SRGB_TO_LINEAR_LUT[mid] <= lin {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo < 255 {
        let d_lo = (lin as u32) - (SRGB_TO_LINEAR_LUT[lo] as u32);
        let d_hi = (SRGB_TO_LINEAR_LUT[lo + 1] as u32) - (lin as u32);
        if d_hi < d_lo {
            return (lo + 1) as u8;
        }
    }
    lo as u8
}

/// Deterministic integer hash (`0..=255`) for Dissolve and DancingDissolve.
pub fn seed_hash_u8(seed: u32) -> u8 {
    let mut h: u32 = seed.wrapping_mul(747_796_405u32).wrapping_add(2_891_336_453u32);
    h = ((h >> ((h >> 28).wrapping_add(4))) ^ h).wrapping_mul(277_803_737u32);
    h = h ^ (h >> 22);
    (h & 255u32) as u8
}

/// Modern Color Burn separable kernel (white backdrop stays white).
fn ch_color_burn(d: u32, s: u32) -> u32 {
    if d == 255 {
        255
    } else if s == 0 {
        0
    } else {
        let inv = ((255u32 - d) * 255u32) / s;
        if inv >= 255 { 0 } else { 255 - inv }
    }
}

/// Legacy After Effects Classic Color Burn (black source forces black even over white).
fn ch_classic_color_burn(d: u32, s: u32) -> u32 {
    if s == 0 {
        0
    } else {
        let inv = ((255u32 - d) * 255u32) / s;
        if inv >= 255 { 0 } else { 255 - inv }
    }
}

/// Modern Color Dodge separable kernel (black backdrop stays black).
fn ch_color_dodge(d: u32, s: u32) -> u32 {
    if d == 0 {
        0
    } else if s == 255 {
        255
    } else {
        let v = (d * 255u32) / (255u32 - s);
        if v > 255 { 255 } else { v }
    }
}

/// Legacy After Effects Classic Color Dodge (white source forces white even over black).
fn ch_classic_color_dodge(d: u32, s: u32) -> u32 {
    if s == 255 {
        255
    } else {
        let v = (d * 255u32) / (255u32 - s);
        if v > 255 { 255 } else { v }
    }
}

/// W3C / ISO 32000-2 Soft Light exact integer approximation.
fn ch_soft_light(d: u32, s: u32) -> u32 {
    if s <= 127 {
        let term = ((255u32 - 2u32 * s) * d * (255u32 - d) + 32_512u32) / 65_025u32;
        if d > term { d - term } else { 0 }
    } else {
        let dd = if d * 4 <= 255 {
            d * (16u32 * d * d + 260_100u32 - 3_060u32 * d) / 255u32
        } else {
            sqrt_u64((d as u64) * 16_581_375u64) as u32
        };
        let base = d * 255u32;
        let delta = if dd > base { dd - base } else { 0 };
        let v = d + ((2u32 * s - 255u32) * delta + 32_512u32) / 65_025u32;
        if v > 255 { 255 } else { v }
    }
}

/// Separable per-channel blend formula (`0..=255`).
pub fn blend_channel(mode: BlendMode, dst: u8, src: u8) -> u8
{
    let d: u32 = dst as u32;
    let s: u32 = src as u32;
    let res: u32 = match mode {
        BlendMode::Normal => s,
        BlendMode::Dissolve => s,
        BlendMode::DancingDissolve => s,
        BlendMode::Darken => if d < s { d } else { s },
        BlendMode::Multiply => (d * s + 127u32) / 255u32,
        BlendMode::ColorBurn => ch_color_burn(d, s),
        BlendMode::ClassicColorBurn => ch_classic_color_burn(d, s),
        BlendMode::LinearBurn => if d + s > 255 { d + s - 255 } else { 0 },
        BlendMode::Add => if d + s > 255 { 255 } else { d + s },
        BlendMode::Lighten => if d > s { d } else { s },
        BlendMode::Screen => 255u32 - ((255u32 - d) * (255u32 - s) + 127u32) / 255u32,
        BlendMode::ColorDodge => ch_color_dodge(d, s),
        BlendMode::ClassicColorDodge => ch_classic_color_dodge(d, s),
        BlendMode::LinearDodge => if d + s > 255 { 255 } else { d + s },
        BlendMode::Overlay => {
            if d <= 127 {
                (2u32 * d * s + 127u32) / 255u32
            } else {
                255u32 - (2u32 * (255u32 - d) * (255u32 - s) + 127u32) / 255u32
            }
        }
        BlendMode::SoftLight => ch_soft_light(d, s),
        BlendMode::HardLight => {
            if s <= 127 {
                (2u32 * d * s + 127u32) / 255u32
            } else {
                255u32 - (2u32 * (255u32 - d) * (255u32 - s) + 127u32) / 255u32
            }
        }
        BlendMode::LinearLight => {
            let v: i32 = (d as i32) + 2i32 * (s as i32) - 255i32;
            clamp_i32(v, 0, 255) as u32
        }
        BlendMode::VividLight => {
            if s <= 127 {
                ch_color_burn(d, 2u32 * s)
            } else {
                ch_color_dodge(d, 2u32 * (s - 128u32))
            }
        }
        BlendMode::PinLight => {
            if s <= 127 {
                let hi = 2u32 * s;
                if d < hi { d } else { hi }
            } else {
                let lo = 2u32 * (s - 128u32);
                if d > lo { d } else { lo }
            }
        }
        BlendMode::HardMix => if d + s >= 255 { 255 } else { 0 },
        BlendMode::Difference => if d >= s { d - s } else { s - d },
        BlendMode::ClassicDifference => if d >= s { d - s } else { s - d },
        BlendMode::Exclusion => d + s - (2u32 * d * s + 127u32) / 255u32,
        BlendMode::Subtract => if d > s { d - s } else { 0 },
        BlendMode::Divide => {
            if s == 0 {
                if d == 0 { 0 } else { 255 }
            } else {
                let v = (d * 255u32) / s;
                if v > 255 { 255 } else { v }
            }
        }
        _ => s,
    };
    clamp_u8_u32(res)
}

/// W3C `SetLum` helper for non-separable Hue / Saturation / Color / Luminosity blend modes.
fn set_luma(r: i32, g: i32, b: i32, target_l: i32) -> (u8, u8, u8) {
    let cur = (77 * r + 150 * g + 29 * b + 128) / 256;
    let d = target_l - cur;
    let mut nr = r + d;
    let mut ng = g + d;
    let mut nb = b + d;
    let mn = if nr < ng { if nr < nb { nr } else { nb } } else { if ng < nb { ng } else { nb } };
    let mx = if nr > ng { if nr > nb { nr } else { nb } } else { if ng > nb { ng } else { nb } };
    if mn < 0 && target_l > mn {
        let den = target_l - mn;
        nr = target_l + ((nr - target_l) * target_l) / den;
        ng = target_l + ((ng - target_l) * target_l) / den;
        nb = target_l + ((nb - target_l) * target_l) / den;
    }
    if mx > 255 && mx > target_l {
        let den = mx - target_l;
        let span = 255 - target_l;
        nr = target_l + ((nr - target_l) * span) / den;
        ng = target_l + ((ng - target_l) * span) / den;
        nb = target_l + ((nb - target_l) * span) / den;
    }
    (clamp_u8_i32(nr), clamp_u8_i32(ng), clamp_u8_i32(nb))
}

fn sat_i32(r: i32, g: i32, b: i32) -> i32 {
    let mn = if r < g { if r < b { r } else { b } } else { if g < b { g } else { b } };
    let mx = if r > g { if r > b { r } else { b } } else { if g > b { g } else { b } };
    mx - mn
}

/// W3C `SetSat` helper for Hue / Saturation blend modes.
fn set_sat(r: i32, g: i32, b: i32, s: i32) -> (i32, i32, i32) {
    let mn = if r < g { if r < b { r } else { b } } else { if g < b { g } else { b } };
    let mx = if r > g { if r > b { r } else { b } } else { if g > b { g } else { b } };
    if mx == mn {
        return (0, 0, 0);
    }
    let span = mx - mn;
    let sr = ((r - mn) * s) / span;
    let sg = ((g - mn) * s) / span;
    let sb = ((b - mn) * s) / span;
    (sr, sg, sb)
}

/// Full separable + non-separable RGB blend function (`0..=255`).
pub fn blend_rgb(mode: BlendMode, dst: Rgba8, src: Rgba8) -> (u8, u8, u8) {
    match mode {
        BlendMode::DarkerColor => {
            let dl = luma_601_u8(dst.r, dst.g, dst.b);
            let sl = luma_601_u8(src.r, src.g, src.b);
            if sl < dl { (src.r, src.g, src.b) } else { (dst.r, dst.g, dst.b) }
        }
        BlendMode::LighterColor => {
            let dl = luma_601_u8(dst.r, dst.g, dst.b);
            let sl = luma_601_u8(src.r, src.g, src.b);
            if sl > dl { (src.r, src.g, src.b) } else { (dst.r, dst.g, dst.b) }
        }
        BlendMode::Hue => {
            let ds = sat_i32(dst.r as i32, dst.g as i32, dst.b as i32);
            let dl = luma_601_u8(dst.r, dst.g, dst.b) as i32;
            let (nr, ng, nb) = set_sat(src.r as i32, src.g as i32, src.b as i32, ds);
            set_luma(nr, ng, nb, dl)
        }
        BlendMode::Saturation => {
            let ss = sat_i32(src.r as i32, src.g as i32, src.b as i32);
            let dl = luma_601_u8(dst.r, dst.g, dst.b) as i32;
            let (nr, ng, nb) = set_sat(dst.r as i32, dst.g as i32, dst.b as i32, ss);
            set_luma(nr, ng, nb, dl)
        }
        BlendMode::Color => {
            let dl = luma_601_u8(dst.r, dst.g, dst.b) as i32;
            set_luma(src.r as i32, src.g as i32, src.b as i32, dl)
        }
        BlendMode::Luminosity => {
            let sl = luma_601_u8(src.r, src.g, src.b) as i32;
            set_luma(dst.r as i32, dst.g as i32, dst.b as i32, sl)
        }
        _ => (
            blend_channel(mode, dst.r, src.r),
            blend_channel(mode, dst.g, src.g),
            blend_channel(mode, dst.b, src.b),
        ),
    }
}

/// Full Porter-Duff + W3C + After Effects pixel composite across all 38 blend modes.
/// `dst` and `src` are straight RGBA8 pixels, `opacity` is `0..=255`, and `seed` drives
/// deterministic dithering for `Dissolve` and `DancingDissolve`.
pub fn blend_pixel(dst: Rgba8, src: Rgba8, mode: BlendMode, opacity: u8, seed: u32) -> Rgba8 {
    let eff_sa: u32 = ((src.a as u32) * (opacity as u32) + 127u32) / 255u32;
    let da: u32 = dst.a as u32;

    // Handle special alpha-compositing / stencil / silhouette / luminescent modes first
    // because Stencil/Luminescent modes affect output even when eff_sa == 0!
    match mode {
        BlendMode::StencilAlpha => {
            let out_a = (da * eff_sa + 127u32) / 255u32;
            return Rgba8 { r: dst.r, g: dst.g, b: dst.b, a: clamp_u8_u32(out_a) };
        }
        BlendMode::StencilLuma => {
            let matte = ((luma_8(src) as u32) * eff_sa + 127u32) / 255u32;
            let out_a = (da * matte + 127u32) / 255u32;
            return Rgba8 { r: dst.r, g: dst.g, b: dst.b, a: clamp_u8_u32(out_a) };
        }
        BlendMode::SilhouetteAlpha => {
            let out_a = (da * (255u32 - eff_sa) + 127u32) / 255u32;
            return Rgba8 { r: dst.r, g: dst.g, b: dst.b, a: clamp_u8_u32(out_a) };
        }
        BlendMode::SilhouetteLuma => {
            let matte = ((luma_8(src) as u32) * eff_sa + 127u32) / 255u32;
            let out_a = (da * (255u32 - matte) + 127u32) / 255u32;
            return Rgba8 { r: dst.r, g: dst.g, b: dst.b, a: clamp_u8_u32(out_a) };
        }
        BlendMode::AlphaAdd => {
            if eff_sa == 0 {
                return dst;
            }
            if da == 0 {
                return Rgba8 { r: src.r, g: src.g, b: src.b, a: eff_sa as u8 };
            }
            let out_a_raw = da + eff_sa;
            let out_a = if out_a_raw > 255u32 { 255u32 } else { out_a_raw };
            let w_dst = if da < (255u32 - eff_sa) { da } else { 255u32 - eff_sa };
            let w_src = eff_sa;
            let w_sum = w_src + w_dst;
            if w_sum == 0 {
                return Rgba8 { r: src.r, g: src.g, b: src.b, a: out_a as u8 };
            }
            let r = (w_src * (src.r as u32) + w_dst * (dst.r as u32) + w_sum / 2) / w_sum;
            let g = (w_src * (src.g as u32) + w_dst * (dst.g as u32) + w_sum / 2) / w_sum;
            let b = (w_src * (src.b as u32) + w_dst * (dst.b as u32) + w_sum / 2) / w_sum;
            return Rgba8 {
                r: clamp_u8_u32(r),
                g: clamp_u8_u32(g),
                b: clamp_u8_u32(b),
                a: clamp_u8_u32(out_a),
            };
        }
        BlendMode::LuminescentPremul => {
            if opacity == 0 {
                return dst;
            }
            let op = opacity as u32;
            let out_a: u32 = eff_sa + ((da * (255u32 - eff_sa) + 127u32) / 255u32);
            // Source RGB is treated as already premultiplied luminous light scaled by opacity;
            // backdrop is attenuated by (1 - eff_sa).
            let dst_scale = (da * (255u32 - eff_sa) + 127u32) / 255u32;
            let pr = ((dst.r as u32) * dst_scale + (src.r as u32) * op + 127u32) / 255u32;
            let pg = ((dst.g as u32) * dst_scale + (src.g as u32) * op + 127u32) / 255u32;
            let pb = ((dst.b as u32) * dst_scale + (src.b as u32) * op + 127u32) / 255u32;
            if out_a == 0 {
                // Pure additive glow over transparent: preserve RGB with alpha from max glow
                let mx = if pr > pg { if pr > pb { pr } else { pb } } else { if pg > pb { pg } else { pb } };
                return Rgba8 {
                    r: clamp_u8_u32(pr),
                    g: clamp_u8_u32(pg),
                    b: clamp_u8_u32(pb),
                    a: clamp_u8_u32(mx),
                };
            }
            let r = (pr * 255u32 + out_a / 2) / out_a;
            let g = (pg * 255u32 + out_a / 2) / out_a;
            let b = (pb * 255u32 + out_a / 2) / out_a;
            return Rgba8 {
                r: clamp_u8_u32(r),
                g: clamp_u8_u32(g),
                b: clamp_u8_u32(b),
                a: clamp_u8_u32(out_a),
            };
        }
        BlendMode::Dissolve => {
            if eff_sa == 0 {
                return dst;
            }
            let thr = seed_hash_u8(seed) as u32;
            if thr >= eff_sa {
                return dst;
            }
            return Rgba8 { r: src.r, g: src.g, b: src.b, a: 255 };
        }
        BlendMode::DancingDissolve => {
            if eff_sa == 0 {
                return dst;
            }
            let thr = seed_hash_u8(seed.wrapping_mul(2_654_435_761u32) ^ 0x9e37_79b9u32) as u32;
            if thr >= eff_sa {
                return dst;
            }
            return Rgba8 { r: src.r, g: src.g, b: src.b, a: 255 };
        }
        BlendMode::ClassicDifference => {
            if eff_sa == 0 {
                return dst;
            }
            // Pre-AE5 Classic Difference: blends |dst - src| directly onto dst weighted by eff_sa,
            // preserving dst.a (does not lift transparent backdrop unless dst already has alpha).
            let dr = if dst.r >= src.r { dst.r - src.r } else { src.r - dst.r } as u32;
            let dg = if dst.g >= src.g { dst.g - src.g } else { src.g - dst.g } as u32;
            let db = if dst.b >= src.b { dst.b - src.b } else { src.b - dst.b } as u32;
            let inv = 255u32 - eff_sa;
            let r = ((dst.r as u32) * inv + dr * eff_sa + 127u32) / 255u32;
            let g = ((dst.g as u32) * inv + dg * eff_sa + 127u32) / 255u32;
            let b = ((dst.b as u32) * inv + db * eff_sa + 127u32) / 255u32;
            return Rgba8 {
                r: clamp_u8_u32(r),
                g: clamp_u8_u32(g),
                b: clamp_u8_u32(b),
                a: dst.a,
            };
        }
        _ => {}
    }

    if eff_sa == 0 {
        return dst;
    }
    if da == 0 {
        return Rgba8 { r: src.r, g: src.g, b: src.b, a: eff_sa as u8 };
    }

    let out_a: u32 = eff_sa + ((da * (255u32 - eff_sa) + 127u32) / 255u32);
    if out_a == 0 {
        return Rgba8::transparent();
    }

    let (br, bg, bb) = blend_rgb(mode, dst, src);
    // W3C non-premultiplied composite:
    // cr = ((1 - da) * sa * cs + (1 - sa) * da * cd + sa * da * B(cd, cs)) / out_a
    let w_src = eff_sa * (255u32 - da);
    let w_dst = da * (255u32 - eff_sa);
    let w_bld = eff_sa * da;
    let w_sum = w_src + w_dst + w_bld;
    if w_sum == 0 {
        return Rgba8 { r: src.r, g: src.g, b: src.b, a: out_a as u8 };
    }
    let r = (w_src * (src.r as u32) + w_dst * (dst.r as u32) + w_bld * (br as u32) + w_sum / 2) / w_sum;
    let g = (w_src * (src.g as u32) + w_dst * (dst.g as u32) + w_bld * (bg as u32) + w_sum / 2) / w_sum;
    let b = (w_src * (src.b as u32) + w_dst * (dst.b as u32) + w_bld * (bb as u32) + w_sum / 2) / w_sum;
    Rgba8 {
        r: clamp_u8_u32(r),
        g: clamp_u8_u32(g),
        b: clamp_u8_u32(b),
        a: clamp_u8_u32(out_a),
    }
}

/// Converts RGB8 -> fixed-point HSL (`h: 0..360_000` millidegrees, `s: 0..=10_000`, `l: 0..=10_000`).
pub fn rgb_to_hsl_fp(r: u8, g: u8, b: u8) -> HslFp {
    let ri = r as i64;
    let gi = g as i64;
    let bi = b as i64;
    let mx = if ri > gi { if ri > bi { ri } else { bi } } else { if gi > bi { gi } else { bi } };
    let mn = if ri < gi { if ri < bi { ri } else { bi } } else { if gi < bi { gi } else { bi } };
    let delta = mx - mn;
    let l = ((mx + mn) * FP_SCALE + 255) / 510;
    if delta == 0 {
        return HslFp { h: 0, s: 0, l };
    }
    let denom = if l <= FP_SCALE / 2 { mx + mn } else { 510 - mx - mn };
    let s = if denom == 0 {
        0
    } else {
        clamp_i64((delta * FP_SCALE + denom / 2) / denom, 0, FP_SCALE)
    };
    let h_raw: i64 = if mx == ri {
        (60_000 * (gi - bi)) / delta
    } else if mx == gi {
        120_000 + (60_000 * (bi - ri)) / delta
    } else {
        240_000 + (60_000 * (ri - gi)) / delta
    };
    let mut h = h_raw % 360_000;
    if h < 0 {
        h += 360_000;
    }
    HslFp { h, s, l }
}

fn hue_to_rgb_fp(p: i64, q: i64, t_in: i64) -> i64 {
    let mut t = t_in % 360_000;
    if t < 0 {
        t += 360_000;
    }
    if t < 60_000 {
        p + ((q - p) * t) / 60_000
    } else if t < 180_000 {
        q
    } else if t < 240_000 {
        p + ((q - p) * (240_000 - t)) / 60_000
    } else {
        p
    }
}

/// Converts fixed-point HSL (`h: 0..360_000`, `s: 0..=10_000`, `l: 0..=10_000`) -> RGB8 tuple.
pub fn hsl_to_rgb_fp(hsl: HslFp) -> (u8, u8, u8) {
    let s = clamp_i64(hsl.s, 0, FP_SCALE);
    let l = clamp_i64(hsl.l, 0, FP_SCALE);
    if s == 0 {
        let v = clamp_u8_i32(((l * 255 + FP_SCALE / 2) / FP_SCALE) as i32);
        return (v, v, v);
    }
    let q = if l < FP_SCALE / 2 {
        (l * (FP_SCALE + s) + FP_SCALE / 2) / FP_SCALE
    } else {
        l + s - (l * s + FP_SCALE / 2) / FP_SCALE
    };
    let p = 2 * l - q;
    let r = (hue_to_rgb_fp(p, q, hsl.h + 120_000) * 255 + FP_SCALE / 2) / FP_SCALE;
    let g = (hue_to_rgb_fp(p, q, hsl.h) * 255 + FP_SCALE / 2) / FP_SCALE;
    let b = (hue_to_rgb_fp(p, q, hsl.h - 120_000) * 255 + FP_SCALE / 2) / FP_SCALE;
    (clamp_u8_i32(r as i32), clamp_u8_i32(g as i32), clamp_u8_i32(b as i32))
}
