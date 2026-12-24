//! CSS colour parsing and formatting.
use super::Rgba;

const MAX_MIX_DEPTH: u32 = 8;

/// Named colours, `#rgb[a]`, `#rrggbb[aa]`, `rgb()/rgba()`, `hsl()/hsla()`, `hwb()`, `oklch()/oklab()`,
/// `color-mix(in srgb, ..)`, `transparent`. (`currentColor` is resolved by the cascade.)
pub fn parse_color(s: &str) -> Option<Rgba> {
    parse_at(&s.trim().to_ascii_lowercase(), 0)
}

/// `#rrggbb`, or `#rrggbbaa` when alpha < 1.
pub fn format_color(c: Rgba) -> String {
    let [r, g, b, a] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") }
}

fn parse_at(s: &str, depth: u32) -> Option<Rgba> {
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    if s == "transparent" {
        return Some([0.0; 4]);
    }
    let Some((func, rest)) = s.split_once('(') else {
        return NAMED.iter().find(|(n, _)| *n == s).map(|&(_, v)| rgb24(v));
    };
    let args = rest.strip_suffix(')')?;
    let func = func.trim();
    if func == "color-mix" {
        return if depth < MAX_MIX_DEPTH { color_mix(args, depth + 1) } else { None };
    }
    let parts: Vec<&str> =
        args.split(|c: char| c.is_ascii_whitespace() || c == ',' || c == '/').filter(|p| !p.is_empty()).collect();
    let (c1, c2, c3, alpha) = match parts.as_slice() {
        [a, b, c] => (*a, *b, *c, 1.0),
        [a, b, c, d] => (*a, *b, *c, component(d, 1.0, 1.0)?.clamp(0.0, 1.0)),
        _ => return None,
    };
    let [r, g, b] = match func {
        "rgb" | "rgba" => [
            component(c1, 255.0, 1.0)?,
            component(c2, 255.0, 1.0)?,
            component(c3, 255.0, 1.0)?,
        ],
        "hsl" | "hsla" => hsl(hue(c1)?, component(c2, 100.0, 1.0)?, component(c3, 100.0, 1.0)?),
        "hwb" => {
            let (w, k) = (component(c2, 100.0, 1.0)?.max(0.0), component(c3, 100.0, 1.0)?.max(0.0));
            if w + k >= 1.0 {
                [w / (w + k); 3]
            } else {
                hsl(hue(c1)?, 1.0, 0.5).map(|v| v * (1.0 - w - k) + w)
            }
        }
        "oklab" => oklab_to_srgb([component(c1, 1.0, 1.0)?, component(c2, 1.0, 0.4)?, component(c3, 1.0, 0.4)?]),
        "oklch" => {
            let (l, c, h) = (component(c1, 1.0, 1.0)?, component(c2, 1.0, 0.4)?.max(0.0), hue(c3)?.to_radians());
            oklab_to_srgb([l, c * h.cos(), c * h.sin()])
        }
        _ => return None,
    };
    Some([r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0), alpha])
}

/// A number divided by `scale`, or a percentage of `full`. `none` is zero.
fn component(s: &str, scale: f64, full: f64) -> Option<f64> {
    if s == "none" {
        return Some(0.0);
    }
    let v = match s.strip_suffix('%') {
        Some(p) => p.parse::<f64>().ok()? / 100.0 * full,
        None => s.parse::<f64>().ok()? / scale,
    };
    v.is_finite().then_some(v)
}

fn hue(s: &str) -> Option<f64> {
    if s == "none" { Some(0.0) } else { super::values::parse_angle(s) }
}

fn hsl(h: f64, s: f64, l: f64) -> [f64; 3] {
    let h = h.rem_euclid(360.0) / 30.0;
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    let a = s * l.min(1.0 - l);
    [0.0, 8.0, 4.0].map(|n| {
        let k: f64 = (n + h) % 12.0;
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    })
}

fn to_linear(v: f64) -> f64 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn to_gamma(v: f64) -> f64 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn oklab_to_srgb([l, a, b]: [f64; 3]) -> [f64; 3] {
    let x = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let y = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let z = (l - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        4.076_741_662_1 * x - 3.307_711_591_3 * y + 0.230_969_929_2 * z,
        -1.268_438_004_6 * x + 2.609_757_401_1 * y - 0.341_319_396_5 * z,
        -0.004_196_086_3 * x - 0.703_418_614_7 * y + 1.707_614_701 * z,
    ]
    .map(to_gamma)
}

fn srgb_to_oklab(c: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = c.map(to_linear);
    let x = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let y = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let z = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * x + 0.793_617_785 * y - 0.004_072_046_8 * z,
        1.977_998_495_1 * x - 2.428_592_205 * y + 0.450_593_709_9 * z,
        0.025_904_037_1 * x + 0.782_771_766_2 * y - 0.808_675_766 * z,
    ]
}

fn color_mix(args: &str, depth: u32) -> Option<Rgba> {
    let parts = super::values::split_top_level(args, ',');
    let [space, first, second] = parts.as_slice() else { return None };
    let space = space.strip_prefix("in ")?.split_whitespace().next()?;
    let side = |s: &str| -> Option<(Rgba, Option<f64>)> {
        let mut pct = None;
        let mut color = Vec::new();
        for token in super::values::split_top_level(s, ' ') {
            match token.strip_suffix('%').and_then(|p| p.parse::<f64>().ok()) {
                Some(p) => pct = Some((p / 100.0).clamp(0.0, 1.0)),
                None => color.push(token),
            }
        }
        Some((parse_at(&color.join(" "), depth)?, pct))
    };
    let ((c1, p1), (c2, p2)) = (side(first)?, side(second)?);
    let (p1, p2) = match (p1, p2) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) => (a, 1.0 - a),
        (None, Some(b)) => (1.0 - b, b),
        (None, None) => (0.5, 0.5),
    };
    let sum = p1 + p2;
    if sum <= 0.0 {
        return None;
    }
    let (w1, w2) = (p1 / sum, p2 / sum);
    let convert = |c: Rgba| -> [f64; 3] {
        let rgb = [c[0], c[1], c[2]];
        match space {
            "oklab" | "oklch" => srgb_to_oklab(rgb),
            "srgb-linear" => rgb.map(to_linear),
            _ => rgb,
        }
    };
    let (a1, a2) = (c1[3] * w1, c2[3] * w2);
    let alpha = a1 + a2;
    let (x, y) = (convert(c1), convert(c2));
    let mixed: [f64; 3] = std::array::from_fn(|i| {
        let (u, v) = (x.get(i).copied().unwrap_or(0.0), y.get(i).copied().unwrap_or(0.0));
        if alpha > 0.0 { (u * a1 + v * a2) / alpha } else { u * w1 + v * w2 }
    });
    let [r, g, b] = match space {
        "oklab" | "oklch" => oklab_to_srgb(mixed),
        "srgb-linear" => mixed.map(to_gamma),
        _ => mixed,
    };
    Some([r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0), alpha * sum.min(1.0)])
}

fn parse_hex(hex: &str) -> Option<Rgba> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    let short = |shift: u32| f64::from((n >> shift) & 0xf) / 15.0;
    let long = |shift: u32| f64::from((n >> shift) & 0xff) / 255.0;
    match hex.len() {
        3 => Some([short(8), short(4), short(0), 1.0]),
        4 => Some([short(12), short(8), short(4), short(0)]),
        6 => Some(rgb24(n)),
        8 => Some([long(24), long(16), long(8), long(0)]),
        _ => None,
    }
}

fn rgb24(v: u32) -> Rgba {
    let ch = |shift: u32| f64::from((v >> shift) & 0xff) / 255.0;
    [ch(16), ch(8), ch(0), 1.0]
}

#[rustfmt::skip]
const NAMED: [(&str, u32); 148] = [
    ("aliceblue", 0xf0f8ff), ("antiquewhite", 0xfaebd7), ("aqua", 0x00ffff), ("aquamarine", 0x7fffd4),
    ("azure", 0xf0ffff), ("beige", 0xf5f5dc), ("bisque", 0xffe4c4), ("black", 0x000000),
    ("blanchedalmond", 0xffebcd), ("blue", 0x0000ff), ("blueviolet", 0x8a2be2), ("brown", 0xa52a2a),
    ("burlywood", 0xdeb887), ("cadetblue", 0x5f9ea0), ("chartreuse", 0x7fff00), ("chocolate", 0xd2691e),
    ("coral", 0xff7f50), ("cornflowerblue", 0x6495ed), ("cornsilk", 0xfff8dc), ("crimson", 0xdc143c),
    ("cyan", 0x00ffff), ("darkblue", 0x00008b), ("darkcyan", 0x008b8b), ("darkgoldenrod", 0xb8860b),
    ("darkgray", 0xa9a9a9), ("darkgreen", 0x006400), ("darkgrey", 0xa9a9a9), ("darkkhaki", 0xbdb76b),
    ("darkmagenta", 0x8b008b), ("darkolivegreen", 0x556b2f), ("darkorange", 0xff8c00), ("darkorchid", 0x9932cc),
    ("darkred", 0x8b0000), ("darksalmon", 0xe9967a), ("darkseagreen", 0x8fbc8f), ("darkslateblue", 0x483d8b),
    ("darkslategray", 0x2f4f4f), ("darkslategrey", 0x2f4f4f), ("darkturquoise", 0x00ced1), ("darkviolet", 0x9400d3),
    ("deeppink", 0xff1493), ("deepskyblue", 0x00bfff), ("dimgray", 0x696969), ("dimgrey", 0x696969),
    ("dodgerblue", 0x1e90ff), ("firebrick", 0xb22222), ("floralwhite", 0xfffaf0), ("forestgreen", 0x228b22),
    ("fuchsia", 0xff00ff), ("gainsboro", 0xdcdcdc), ("ghostwhite", 0xf8f8ff), ("gold", 0xffd700),
    ("goldenrod", 0xdaa520), ("gray", 0x808080), ("green", 0x008000), ("greenyellow", 0xadff2f),
    ("grey", 0x808080), ("honeydew", 0xf0fff0), ("hotpink", 0xff69b4), ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082), ("ivory", 0xfffff0), ("khaki", 0xf0e68c), ("lavender", 0xe6e6fa),
    ("lavenderblush", 0xfff0f5), ("lawngreen", 0x7cfc00), ("lemonchiffon", 0xfffacd), ("lightblue", 0xadd8e6),
    ("lightcoral", 0xf08080), ("lightcyan", 0xe0ffff), ("lightgoldenrodyellow", 0xfafad2), ("lightgray", 0xd3d3d3),
    ("lightgreen", 0x90ee90), ("lightgrey", 0xd3d3d3), ("lightpink", 0xffb6c1), ("lightsalmon", 0xffa07a),
    ("lightseagreen", 0x20b2aa), ("lightskyblue", 0x87cefa), ("lightslategray", 0x778899), ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xb0c4de), ("lightyellow", 0xffffe0), ("lime", 0x00ff00), ("limegreen", 0x32cd32),
    ("linen", 0xfaf0e6), ("magenta", 0xff00ff), ("maroon", 0x800000), ("mediumaquamarine", 0x66cdaa),
    ("mediumblue", 0x0000cd), ("mediumorchid", 0xba55d3), ("mediumpurple", 0x9370db), ("mediumseagreen", 0x3cb371),
    ("mediumslateblue", 0x7b68ee), ("mediumspringgreen", 0x00fa9a), ("mediumturquoise", 0x48d1cc), ("mediumvioletred", 0xc71585),
    ("midnightblue", 0x191970), ("mintcream", 0xf5fffa), ("mistyrose", 0xffe4e1), ("moccasin", 0xffe4b5),
    ("navajowhite", 0xffdead), ("navy", 0x000080), ("oldlace", 0xfdf5e6), ("olive", 0x808000),
    ("olivedrab", 0x6b8e23), ("orange", 0xffa500), ("orangered", 0xff4500), ("orchid", 0xda70d6),
    ("palegoldenrod", 0xeee8aa), ("palegreen", 0x98fb98), ("paleturquoise", 0xafeeee), ("palevioletred", 0xdb7093),
    ("papayawhip", 0xffefd5), ("peachpuff", 0xffdab9), ("peru", 0xcd853f), ("pink", 0xffc0cb),
    ("plum", 0xdda0dd), ("powderblue", 0xb0e0e6), ("purple", 0x800080), ("rebeccapurple", 0x663399),
    ("red", 0xff0000), ("rosybrown", 0xbc8f8f), ("royalblue", 0x4169e1), ("saddlebrown", 0x8b4513),
    ("salmon", 0xfa8072), ("sandybrown", 0xf4a460), ("seagreen", 0x2e8b57), ("seashell", 0xfff5ee),
    ("sienna", 0xa0522d), ("silver", 0xc0c0c0), ("skyblue", 0x87ceeb), ("slateblue", 0x6a5acd),
    ("slategray", 0x708090), ("slategrey", 0x708090), ("snow", 0xfffafa), ("springgreen", 0x00ff7f),
    ("steelblue", 0x4682b4), ("tan", 0xd2b48c), ("teal", 0x008080), ("thistle", 0xd8bfd8),
    ("tomato", 0xff6347), ("turquoise", 0x40e0d0), ("violet", 0xee82ee), ("wheat", 0xf5deb3),
    ("white", 0xffffff), ("whitesmoke", 0xf5f5f5), ("yellow", 0xffff00), ("yellowgreen", 0x9acd32),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Option<String> {
        parse_color(s).map(format_color)
    }

    #[test]
    fn hex_named_and_functional_forms() {
        assert_eq!(hex("#F00").as_deref(), Some("#ff0000"));
        assert_eq!(hex("#11223344").as_deref(), Some("#11223344"));
        assert_eq!(hex("RebeccaPurple").as_deref(), Some("#663399"));
        assert_eq!(hex("rgb(255 0 0 / 50%)").as_deref(), Some("#ff000080"));
        assert_eq!(hex("rgba(0, 128, 255, 0)").as_deref(), Some("#0080ff00"));
        assert_eq!(hex("hsl(120deg 100% 25%)").as_deref(), Some("#008000"));
        assert_eq!(hex("hwb(0 0% 0%)").as_deref(), Some("#ff0000"));
    }

    #[test]
    fn perceptual_spaces_and_mix() {
        assert_eq!(hex("oklch(62.8% 0.2577 29.23)").as_deref(), Some("#ff0000"));
        assert_eq!(hex("oklab(1 0 0)").as_deref(), Some("#ffffff"));
        assert_eq!(hex("color-mix(in srgb, red 25%, blue)").as_deref(), Some("#4000bf"));
        assert_eq!(hex("color-mix(in srgb, red 50%, transparent)").as_deref(), Some("#ff000080"));
    }

    #[test]
    fn rejects_garbage() {
        for s in ["", "#ff", "#+12", "rgb(1,2)", "nope", "rgb(a,b,c)", "#ééé"] {
            assert_eq!(parse_color(s), None, "{s}");
        }
    }
}
