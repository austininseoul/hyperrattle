//! Bezier masks, CSS `clip-path`, blend modes, track mattes.
use rattlefx_engine::model::{BezierPath, BezierVertex, BlendMode, Mask, MaskMode, PropValue, TrackMatteType};

use crate::css::values::{UnitCtx, parse_len, split_top_level};
use crate::media::svg::path_to_beziers;

/// CSS and AE names in any case/slug form -> all 38 modes (`plus-lighter`/`add`, `color-dodge`, ...).
pub fn parse_blend_mode(s: &str) -> Option<BlendMode> {
    match key(s).as_str() {
        "pluslighter" | "lighter" => Some(BlendMode::Add),
        "plusdarker" => Some(BlendMode::LinearBurn),
        k => BlendMode::from_name(k),
    }
}

/// Kebab-case slug; round-trips through [`parse_blend_mode`] for every mode.
pub fn blend_mode_slug(m: BlendMode) -> String {
    m.name().to_ascii_lowercase().replace(' ', "-")
}

/// `data-mask` SVG path (one mask per subpath) in element-local px. `mode`: `add | subtract | intersect | ...`,
/// `feather`: `"12"` or `"12 4"`.
pub fn build_masks(d: &str, mode: Option<&str>, feather: Option<&str>, uid: &mut u64) -> Result<Vec<Mask>, String> {
    let mode = mode.map_or(Ok(MaskMode::Add), parse_mask_mode)?;
    let feather = feather.map_or(Ok([0.0, 0.0]), parse_feather)?;
    let paths = path_to_beziers(d)?;
    let mut masks = Vec::with_capacity(paths.len());
    for mut path in paths.into_iter().filter(|p| p.vertices.len() > 1) {
        path.closed = true;
        let mut mask = Mask::new(*uid, format!("Mask {}", masks.len() + 1), path);
        // `Mask::new` derives its four property uids from the mask uid.
        *uid += 5;
        mask.mode = mode;
        mask.feather.value = PropValue::Vec2(feather);
        masks.push(mask);
    }
    if masks.is_empty() {
        return Err(format!("mask path `{d}` contains no area"));
    }
    Ok(masks)
}

fn parse_mask_mode(s: &str) -> Result<MaskMode, String> {
    Ok(match key(s).as_str() {
        "" | "add" => MaskMode::Add,
        "none" => MaskMode::None,
        "subtract" | "exclude" => MaskMode::Subtract,
        "intersect" => MaskMode::Intersect,
        "lighten" => MaskMode::Lighten,
        "darken" => MaskMode::Darken,
        "difference" => MaskMode::Difference,
        _ => return Err(format!("unknown mask mode `{s}`")),
    })
}

fn parse_feather(s: &str) -> Result<[f64; 2], String> {
    let values = s
        .split([' ', ','])
        .filter(|p| !p.is_empty())
        .map(|p| p.trim_end_matches("px").parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0))
        .collect::<Option<Vec<_>>>();
    match values.as_deref() {
        Some([]) => Ok([0.0, 0.0]),
        Some([v]) => Ok([*v, *v]),
        Some([x, y]) => Ok([*x, *y]),
        _ => Err(format!("invalid mask feather `{s}`")),
    }
}

/// `alpha | alpha-inverted | luma | luma-inverted` optionally with a target: `alpha:#id` / `#id luma` / bare `#id`.
/// Returns `(type, target element id)`.
pub fn parse_track_matte(s: &str) -> Option<(TrackMatteType, Option<String>)> {
    let mut kind = None;
    let mut target = None;
    let mut inverted = false;
    for part in s.split([':', ' ', '\t', '\n', ',']).filter(|p| !p.is_empty()) {
        if let Some(id) = part.strip_prefix('#') {
            if id.is_empty() || target.replace(id.to_string()).is_some() {
                return None;
            }
            continue;
        }
        let parsed = match key(part).as_str() {
            "inverted" | "invert" => {
                inverted = true;
                continue;
            }
            "alpha" => TrackMatteType::Alpha,
            "alphainverted" | "alphainvert" => TrackMatteType::AlphaInverted,
            "luma" | "luminance" => TrackMatteType::Luma,
            "lumainverted" | "lumainvert" => TrackMatteType::LumaInverted,
            _ if kind.is_some() && target.is_none() => {
                target = Some(part.to_string());
                continue;
            }
            _ => return None,
        };
        if kind.replace(parsed).is_some() {
            return None;
        }
    }
    if kind.is_none() && target.is_none() {
        return None;
    }
    let kind = match (kind.unwrap_or(TrackMatteType::Alpha), inverted) {
        (TrackMatteType::Alpha, true) => TrackMatteType::AlphaInverted,
        (TrackMatteType::Luma, true) => TrackMatteType::LumaInverted,
        (k, _) => k,
    };
    Some((kind, target))
}

/// CSS `clip-path` (`inset(.. round ..)`, `circle()`, `ellipse()`, `polygon()`, `path()`, `rect()`) for a
/// `w x h` box, in local px. Vertex count depends only on the function kind and argument count so that
/// animated clip paths interpolate. `None` for `none` / unsupported.
pub fn clip_path_to_bezier(css: &str, w: f64, h: f64) -> Option<BezierPath> {
    let css = css.trim();
    let open = css.find('(')?;
    let close = css.rfind(')')?;
    let args = css.get(open + 1..close)?.trim();
    match css.get(..open)?.trim().to_ascii_lowercase().as_str() {
        "inset" => {
            let (edges, radii) = split_round(args);
            let [t, r, b, l] = four_sides(edges, |i, s| len(s, if i % 2 == 0 { h } else { w }))?;
            box_path(l, t, w - r, h - b, radii, w, h)
        }
        "rect" => {
            let (edges, radii) = split_round(args);
            let [t, r, b, l] = four_sides(edges, |i, s| match (s, i) {
                ("auto", 0 | 3) => Some(0.0),
                ("auto", 1) => Some(w),
                ("auto", _) => Some(h),
                _ => len(s, if i % 2 == 0 { h } else { w }),
            })?;
            box_path(l, t, r, b, radii, w, h)
        }
        "xywh" => {
            let (edges, radii) = split_round(args);
            let parts = split_top_level(edges, ' ');
            let [x, y, bw, bh] = parts.as_slice() else { return None };
            let (x, y) = (len(x, w)?, len(y, h)?);
            box_path(x, y, x + len(bw, w)?, y + len(bh, h)?, radii, w, h)
        }
        "circle" => {
            let (radius, [cx, cy]) = radius_and_center(args, w, h)?;
            let r = match radius.as_slice() {
                [] => closest(cx, w).min(closest(cy, h)),
                [r] => match r.as_str() {
                    "closest-side" => closest(cx, w).min(closest(cy, h)),
                    "farthest-side" => farthest(cx, w).max(farthest(cy, h)),
                    r => len(r, w.hypot(h) / std::f64::consts::SQRT_2)?,
                },
                _ => return None,
            }
            .max(0.0);
            Some(BezierPath::ellipse(cx, cy, r, r))
        }
        "ellipse" => {
            let (radius, [cx, cy]) = radius_and_center(args, w, h)?;
            let side = |s: &str, c: f64, basis: f64| match s {
                "closest-side" => Some(closest(c, basis)),
                "farthest-side" => Some(farthest(c, basis)),
                s => len(s, basis),
            };
            let (rx, ry) = match radius.as_slice() {
                [] => (closest(cx, w), closest(cy, h)),
                [x, y] => (side(x, cx, w)?, side(y, cy, h)?),
                _ => return None,
            };
            Some(BezierPath::ellipse(cx, cy, rx.max(0.0), ry.max(0.0)))
        }
        "polygon" => {
            let mut points = split_top_level(args, ',');
            if points.first().is_some_and(|p| matches!(p.as_str(), "nonzero" | "evenodd")) {
                points.remove(0);
            }
            let vertices = points
                .iter()
                .map(|p| {
                    let xy = split_top_level(p, ' ');
                    let [x, y] = xy.as_slice() else { return None };
                    Some(BezierVertex::corner(len(x, w)?, len(y, h)?))
                })
                .collect::<Option<Vec<_>>>()?;
            (vertices.len() >= 3).then_some(BezierPath { vertices, closed: true })
        }
        "path" => {
            let start = args.find(['"', '\''])?;
            let end = args.rfind(['"', '\''])?;
            let mut path = path_to_beziers(args.get(start + 1..end)?).ok()?.into_iter().next()?;
            path.closed = true;
            Some(path)
        }
        _ => None,
    }
}

/// Rounded-rect path with per-corner radii (tl, tr, br, bl), always 8 vertices, CSS radius reduction applied.
pub fn rounded_rect_path(x: f64, y: f64, w: f64, h: f64, radii: [f64; 4]) -> BezierPath {
    const HANDLE: f64 = 0.552_284_749_830_793_6;
    let (w, h) = (w.max(0.0), h.max(0.0));
    let [tl, tr, br, bl] = radii.map(|r| if r.is_finite() { r.max(0.0) } else { 0.0 });
    let fit = |size: f64, sum: f64| if sum > size { size / sum } else { 1.0 };
    let k = fit(w, tl + tr).min(fit(w, bl + br)).min(fit(h, tl + bl)).min(fit(h, tr + br));
    let [tl, tr, br, bl] = [tl * k, tr * k, br * k, bl * k];
    let (right, bottom) = (x + w, y + h);
    let zero = [0.0, 0.0];
    let v = BezierVertex::new;
    BezierPath {
        vertices: vec![
            v([x + tl, y], [-tl * HANDLE, 0.0], zero),
            v([right - tr, y], zero, [tr * HANDLE, 0.0]),
            v([right, y + tr], [0.0, -tr * HANDLE], zero),
            v([right, bottom - br], zero, [0.0, br * HANDLE]),
            v([right - br, bottom], [br * HANDLE, 0.0], zero),
            v([x + bl, bottom], zero, [-bl * HANDLE, 0.0]),
            v([x, bottom - bl], [0.0, bl * HANDLE], zero),
            v([x, y + tl], zero, [0.0, -tl * HANDLE]),
        ],
        closed: true,
    }
}

fn key(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

fn len(s: &str, basis: f64) -> Option<f64> {
    parse_len(s, &UnitCtx::default()).map(|l| l.resolve(basis))
}

fn closest(c: f64, size: f64) -> f64 {
    c.abs().min((size - c).abs())
}

fn farthest(c: f64, size: f64) -> f64 {
    c.abs().max((size - c).abs())
}

fn split_round(args: &str) -> (&str, Option<&str>) {
    match args.split_once("round") {
        Some((edges, radii)) => (edges.trim(), Some(radii.trim())),
        None => (args, None),
    }
}

/// CSS 1-4 value shorthand expansion; `parse` receives the first side index the value applies to.
fn four_sides(s: &str, parse: impl Fn(usize, &str) -> Option<f64>) -> Option<[f64; 4]> {
    let parts = split_top_level(s, ' ');
    let pick = match parts.len() {
        1 => [0, 0, 0, 0],
        2 => [0, 1, 0, 1],
        3 => [0, 1, 2, 1],
        4 => [0, 1, 2, 3],
        _ => return None,
    };
    let mut out = [0.0; 4];
    for (side, (slot, index)) in out.iter_mut().zip(pick).enumerate() {
        *slot = parse(side, parts.get(index)?)?;
    }
    Some(out)
}

fn box_path(l: f64, t: f64, r: f64, b: f64, radii: Option<&str>, w: f64, h: f64) -> Option<BezierPath> {
    let radii = match radii {
        Some(s) => four_sides(s.split('/').next().unwrap_or(s), |_, v| len(v, w.min(h)))?,
        None => [0.0; 4],
    };
    Some(rounded_rect_path(l, t, r - l, b - t, radii))
}

fn radius_and_center(args: &str, w: f64, h: f64) -> Option<(Vec<String>, [f64; 2])> {
    let mut radius = split_top_level(args, ' ');
    let mut center = Vec::new();
    if let Some(i) = radius.iter().position(|p| p.eq_ignore_ascii_case("at")) {
        center = radius.split_off(i);
        center.remove(0);
    }
    let coord = |s: &str, basis: f64| match s {
        "left" | "top" => Some(0.0),
        "center" => Some(basis * 0.5),
        "right" | "bottom" => Some(basis),
        s => len(s, basis),
    };
    let center = match center.as_slice() {
        [] => [w * 0.5, h * 0.5],
        [v] if matches!(v.as_str(), "top" | "bottom") => [w * 0.5, coord(v, h)?],
        [v] => [coord(v, w)?, h * 0.5],
        [a, b] if matches!(a.as_str(), "top" | "bottom") || matches!(b.as_str(), "left" | "right") => {
            [coord(b, w)?, coord(a, h)?]
        }
        [a, b] => [coord(a, w)?, coord(b, h)?],
        _ => return None,
    };
    Some((radius.into_iter().filter(|p| !p.is_empty()).collect(), center))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_blend_mode_slug_round_trips() {
        for &m in BlendMode::all() {
            let slug = blend_mode_slug(m);
            assert_eq!(parse_blend_mode(&slug), Some(m), "{slug}");
            assert_eq!(parse_blend_mode(&slug.replace('-', "_").to_uppercase()), Some(m));
            assert_eq!(parse_blend_mode(m.name()), Some(m));
        }
        assert_eq!(blend_mode_slug(BlendMode::ColorDodge), "color-dodge");
        assert_eq!(parse_blend_mode("plus-lighter"), Some(BlendMode::Add));
        assert_eq!(parse_blend_mode("plus-darker"), Some(BlendMode::LinearBurn));
        assert_eq!(parse_blend_mode("bogus"), None);
    }

    #[test]
    fn track_matte_forms() {
        let id = Some("logo".to_string());
        assert_eq!(parse_track_matte("alpha:#logo"), Some((TrackMatteType::Alpha, id.clone())));
        assert_eq!(parse_track_matte("#logo luma"), Some((TrackMatteType::Luma, id.clone())));
        assert_eq!(parse_track_matte("luma inverted #logo"), Some((TrackMatteType::LumaInverted, id.clone())));
        assert_eq!(parse_track_matte("#logo"), Some((TrackMatteType::Alpha, id)));
        assert_eq!(parse_track_matte("alpha-inverted"), Some((TrackMatteType::AlphaInverted, None)));
        assert_eq!(parse_track_matte("none"), None);
        assert_eq!(parse_track_matte(""), None);
    }

    #[test]
    fn rounded_rect_reduces_radii_and_keeps_eight_vertices() {
        let p = rounded_rect_path(10.0, 20.0, 100.0, 40.0, [999.0; 4]);
        assert_eq!(p.vertices.len(), 8);
        assert!((p.vertices[0].pos[0] - 30.0).abs() < 1e-9 && p.vertices[0].pos[1] == 20.0);
        assert_eq!(p.bounds(), Some([10.0, 20.0, 110.0, 60.0]));
        assert_eq!(rounded_rect_path(0.0, 0.0, 5.0, 5.0, [0.0; 4]).vertices.len(), 8);
    }

    #[test]
    fn clip_path_shapes() {
        let b = |s: &str| clip_path_to_bezier(s, 200.0, 100.0).and_then(|p| p.bounds());
        assert_eq!(b("inset(10% 20px 0 25%)"), Some([50.0, 10.0, 180.0, 100.0]));
        assert_eq!(b("inset(10px round 8px)"), Some([10.0, 10.0, 190.0, 90.0]));
        assert_eq!(b("circle(30px at 50px 40px)"), Some([20.0, 10.0, 80.0, 70.0]));
        assert_eq!(b("circle()"), Some([50.0, 0.0, 150.0, 100.0]));
        assert_eq!(b("ellipse(25% 50% at center)"), Some([50.0, 0.0, 150.0, 100.0]));
        assert_eq!(b("polygon(0 0, 100% 0, 50% 100%)"), Some([0.0, 0.0, 200.0, 100.0]));
        assert_eq!(b("none"), None);
        assert_eq!(b("polygon(0 0"), None);
    }

    #[test]
    fn masks_per_subpath_with_mode_and_feather() {
        let mut uid = 7;
        let m = build_masks("M0 0H10V10H0Z M20 0H30V10H20Z", Some("Subtract"), Some("12 4"), &mut uid).unwrap();
        assert_eq!((m.len(), uid), (2, 17));
        assert_eq!(m[1].mode, MaskMode::Subtract);
        assert_eq!(m[1].feather.value, PropValue::Vec2([12.0, 4.0]));
        assert!(build_masks("M0 0H10V10Z", Some("sideways"), None, &mut uid).is_err());
        assert!(build_masks("M0 0H10V10Z", None, Some("wide"), &mut uid).is_err());
    }
}
