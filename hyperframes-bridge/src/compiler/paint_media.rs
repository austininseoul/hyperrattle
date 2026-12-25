//! Images, video, audio, Lottie and After Effects sources.
use rattlefx_engine::model::property::Keyframe;
use rattlefx_engine::model::{BezierPath, Layer, Mask, PropValue, Property, ShapeItem};

use super::{PaintCx, boxes, fill, finish, group, keys, next, number, prop, rect, shape_layer, timeline, uids, warn};
use crate::anim::{apply_combined, sample_track};
use crate::api::{HfElement, HfElementKind, HfKeyframeSpec};
use crate::css::{ComputedStyle, LenPct, ObjectFit};
use crate::media::assets::{self, Imported};
use crate::media::audio::volume_to_db;
use crate::vfx::masks::rounded_rect_path;

/// Playback of a source ends just before its duration, where the engine would already show nothing.
const END_GAP: f64 = 1e-3;
/// Separates the two keys of a loop's jump back to the start.
const JUMP: f64 = 1e-5;
const MAX_LOOPS: usize = 4_000;

/// Paints the element's external media, if it has any.
pub(super) fn paint(cx: &mut PaintCx<'_>, el: &HfElement, style: &ComputedStyle) -> Vec<Layer> {
    if matches!(el.tag.as_str(), "canvas" | "iframe") {
        warn(cx, el, "unsupported-element", format!("<{}> content cannot be rendered natively", el.tag));
        return Vec::new();
    }
    if let Some(src) = source(el, "data-aep-src", &[".aep", ".aepx"]) {
        return nested(cx, el, style, &src, assets::import_aep);
    }
    if let Some(src) = source(el, "data-lottie-src", &[".json", ".lottie"]) {
        return nested(cx, el, style, &src, assets::import_lottie);
    }
    match (el.kind, el.tag.as_str()) {
        (HfElementKind::Audio, _) => audio(cx, el),
        (HfElementKind::Video, _) => video(cx, el, style),
        (HfElementKind::Image, _) | (_, "img") => {
            let (area, radii) = content_box(el, style);
            let Some(src) = el.src.as_deref().filter(|s| !s.trim().is_empty()) else {
                warn(cx, el, "asset-missing", "image has no src");
                return vec![placeholder(cx, el, area, radii)];
            };
            let name = format!("{}/image", el.id);
            match image(cx, el, &name, src, area, style.object_fit, style.object_position, radii) {
                Some(l) => vec![l],
                None => vec![placeholder(cx, el, area, radii)],
            }
        }
        _ => Vec::new(),
    }
}

/// Still image fitted into `area` (`[x, y, w, h]` in stage px) and clipped to its rounded outline. `None` plus a
/// diagnostic when the asset cannot be loaded.
#[allow(clippy::too_many_arguments)]
pub(super) fn image(
    cx: &mut PaintCx<'_>,
    el: &HfElement,
    name: &str,
    src: &str,
    area: [f64; 4],
    fit: ObjectFit,
    position: [LenPct; 2],
    radii: [f64; 4],
) -> Option<Layer> {
    let asset = match import_image_cached(cx, src) {
        Ok(a) => a,
        Err(e) => {
            warn(cx, el, "asset-missing", e);
            return None;
        }
    };
    report(cx, el, &asset);
    let mut l = source_layer(cx, el, name, &asset);
    // Only SVG files are rasterised above their natural size; raster images already report natural dims.
    let is_svg = src.to_ascii_lowercase().contains(".svg") || src.starts_with("data:image/svg");
    let natural = if asset.is_comp || !is_svg { None } else { assets::natural_size(src, cx.base_dir) };
    let (w, h) = natural.unwrap_or((asset.width, asset.height));
    if asset.is_comp {
        play(cx, &mut l, el.start, 0.0, 1.0, el.start + el.duration, asset.duration, true);
    }
    place(cx, el, &mut l, [asset.width, asset.height], [w, h], area, fit, position, radii);
    Some(l)
}


fn import_image_cached(cx: &mut PaintCx<'_>, src: &str) -> Result<Imported, String> {
    if let Some(cache) = cx.media_cache
        && let Ok(path) = assets::resolve_src(src, cx.base_dir)
        && let Some(img) = cache.get_image(&path)
    {
        let (w, h) = (img.width, img.height);
        let id = cx.project.alloc_uid();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut item = rattlefx_engine::model::FootageItem::new(id, name, path, rattlefx_engine::model::FootageKind::Still);
        item.width = w;
        item.height = h;
        item.cached_image = Some((*img).clone());
        cx.project.add_item(rattlefx_engine::model::ProjectItem::Footage(item));
        return Ok(Imported {
            item_id: id,
            is_comp: false,
            width: f64::from(w),
            height: f64::from(h),
            duration: None,
            warnings: Vec::new(),
        });
    }
    assets::import_image(cx.project, src, cx.base_dir)
}

fn import_video_cached(cx: &mut PaintCx<'_>, src: &str) -> Result<Imported, String> {
    if let Some(cache) = cx.media_cache
        && let Ok(path) = assets::resolve_src(src, cx.base_dir)
        && let Some(vid) = cache.get_video(&path)
    {
        let (w, h, dur, fps) = (vid.width, vid.height, vid.duration, vid.fps);
        let id = cx.project.alloc_uid();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut item = rattlefx_engine::model::FootageItem::new(id, name, path, rattlefx_engine::model::FootageKind::Video);
        item.width = w;
        item.height = h;
        item.duration = dur;
        item.frame_rate = rattlefx_engine::model::FrameRate::from_f64(fps);
        item.cached_video = Some(vid);
        cx.project.add_item(rattlefx_engine::model::ProjectItem::Footage(item));
        return Ok(Imported {
            item_id: id,
            is_comp: false,
            width: f64::from(w),
            height: f64::from(h),
            duration: Some(dur),
            warnings: Vec::new(),
        });
    }
    assets::import_video(cx.project, src, cx.base_dir)
}

fn source(el: &HfElement, attr: &str, extensions: &[&str]) -> Option<String> {
    if let Some(v) = el.attrs.get(attr).filter(|v| !v.trim().is_empty()) {
        return Some(v.clone());
    }
    let src = el.src.as_deref()?;
    let path = src.split(['?', '#']).next()?.to_ascii_lowercase();
    (!path.starts_with("data:") && extensions.iter().any(|e| path.ends_with(e))).then(|| src.to_string())
}

fn report(cx: &mut PaintCx<'_>, el: &HfElement, asset: &Imported) {
    for w in &asset.warnings {
        warn(cx, el, "asset-import", w.clone());
    }
}

/// The CSS content box and its inner corner radii.
fn content_box(el: &HfElement, s: &ComputedStyle) -> ([f64; 4], [f64; 4]) {
    let r = &el.rect;
    let mut inset = s.border_width;
    for (i, p) in inset.iter_mut().zip(s.padding) {
        *i += p.resolve(r.width);
    }
    let [top, right, bottom, left] = inset;
    let area = [r.x + left, r.y + top, (r.width - left - right).max(0.0), (r.height - top - bottom).max(0.0)];
    let radii = s.border_radius.map(|v| (v.resolve(r.width.min(r.height)) - top.max(left)).max(0.0));
    (area, radii)
}

fn source_layer(cx: &mut PaintCx<'_>, el: &HfElement, name: &str, asset: &Imported) -> Layer {
    let uid = cx.project.alloc_uid();
    let (w, h) = (asset.width.max(1.0) as u32, asset.height.max(1.0) as u32);
    let mut l = if asset.is_comp {
        Layer::new_precomp(uid, name, asset.item_id, w, h, timeline(cx))
    } else {
        Layer::new_footage(uid, name, asset.item_id, w, h, timeline(cx))
    };
    finish(&mut l, el);
    l
}

/// Fits `pixels` source pixels representing `natural` CSS px into `area`, following `width` / `height` /
/// `borderRadius` tracks, and masks what sticks out. The mask lives in source pixels.
#[allow(clippy::too_many_arguments)]
fn place(
    cx: &mut PaintCx<'_>,
    el: &HfElement,
    l: &mut Layer,
    pixels: [f64; 2],
    natural: [f64; 2],
    area: [f64; 4],
    fit: ObjectFit,
    position: [LenPct; 2],
    radii: [f64; 4],
) {
    let (widths, heights, rounds) = (keys(el, "width"), keys(el, "height"), keys(el, "borderRadius"));
    let (w0, h0) = (el.rect.width, el.rect.height);
    let tracks: [(&[HfKeyframeSpec], f64); 3] = [(&widths, w0), (&heights, h0), (&rounds, -1.0)];
    let fitted = move |v: &[f64]| {
        let get = |i: usize, d: f64| v.get(i).copied().unwrap_or(d);
        let size = [(area[2] + get(0, w0) - w0).max(0.0), (area[3] + get(1, h0) - h0).max(0.0)];
        let (offset, painted) = boxes::fit_object(natural, size, fit, position);
        let scale = [painted[0] / pixels[0].max(1.0), painted[1] / pixels[1].max(1.0)];
        (size, offset, scale)
    };
    let outline = move |v: &[f64]| {
        let (size, offset, scale) = fitted(v);
        let corner = v.get(2).copied().filter(|r| *r >= 0.0).map_or(radii, |r| [r; 4]);
        let mut path: BezierPath = rounded_rect_path(0.0, 0.0, size[0], size[1], corner);
        let k = scale.map(|s| if s > 1e-6 { 1.0 / s } else { 0.0 });
        for p in &mut path.vertices {
            p.pos = [(p.pos[0] - offset[0]) * k[0], (p.pos[1] - offset[1]) * k[1]];
            p.in_tangent = [p.in_tangent[0] * k[0], p.in_tangent[1] * k[1]];
            p.out_tangent = [p.out_tangent[0] * k[0], p.out_tangent[1] * k[1]];
        }
        path
    };

    l.transform.anchor_point.value = PropValue::Vec3([0.0; 3]);
    apply_combined(&mut l.transform.position, &tracks[..2], &|v| {
        let (_, offset, _) = fitted(v);
        PropValue::Vec3([area[0] + offset[0], area[1] + offset[1], 0.0])
    });
    apply_combined(&mut l.transform.scale, &tracks[..2], &|v| {
        let (_, _, scale) = fitted(v);
        PropValue::Vec3([scale[0] * 100.0, scale[1] * 100.0, 100.0])
    });

    let overflow = matches!(fit, ObjectFit::Cover | ObjectFit::None | ObjectFit::ScaleDown)
        || position.iter().any(|p| p.px != 0.0 || !(0.0..=1.0).contains(&p.pct));
    let (size, offset, scale) = fitted(&[w0, h0]);
    let cropped = (0..2).any(|i| offset[i] < -0.01 || offset[i] + scale[i] * pixels[i] > size[i] + 0.01);
    let animated = tracks.iter().any(|t| !t.0.is_empty());
    if cropped || radii.iter().any(|r| *r > 0.0) || !rounds.is_empty() || (animated && overflow) {
        let uid = cx.project.alloc_uid();
        // `Mask::new` hands the four following uids to its properties.
        cx.project.next_uid += 4;
        let mut mask = Mask::new(uid, "content box", outline(&[w0, h0]));
        apply_combined(&mut mask.path, &tracks, &|v| PropValue::Path(outline(v)));
        l.masks.push(mask);
    }
}

/// Maps composition time to source time from `trim` at `start`, looping or holding the last frame until `end`.
#[allow(clippy::too_many_arguments)]
fn play(cx: &mut PaintCx<'_>, l: &mut Layer, start: f64, trim: f64, rate: f64, end: f64, duration: Option<f64>, looped: bool) {
    let rate = if rate.is_finite() && rate > 1e-6 { rate } else { 1.0 };
    l.start_time = start - trim / rate;
    l.time_stretch = 100.0 / rate;
    let Some(total) = duration.filter(|d| d.is_finite() && *d > 2.0 * END_GAP) else { return };
    let last = total - END_GAP;
    let mut from = if looped { trim.rem_euclid(total) } else { trim }.min(last);
    let mut t = start;
    if t + (last - from) / rate >= end {
        if looped && from != trim {
            l.start_time = start - from / rate;
        }
        return;
    }
    let mut remap = Property::new(cx.project.alloc_uid(), "Time Remap", "ADBE Time Remapping", PropValue::Scalar(from));
    let mut push = |time: f64, value: f64| {
        let id = remap.keyframes.len() as u64 + 1;
        remap.keyframes.push(Keyframe::new(id, time, PropValue::Scalar(value)));
    };
    for _ in 0..MAX_LOOPS {
        push(t, from);
        t += (total - from) / rate;
        if !looped {
            push(t - END_GAP / rate, last);
            break;
        }
        push(t - JUMP, total - JUMP * rate.min(1.0));
        from = 0.0;
        if t >= end {
            break;
        }
    }
    l.time_remap = Some(remap);
}

fn flag(el: &HfElement, names: &[&str]) -> bool {
    names.iter().filter_map(|n| el.attrs.get(*n)).any(|v| !matches!(v.trim(), "false" | "0"))
}

type Importer = fn(
    &mut rattlefx_engine::model::Project,
    &str,
    Option<&std::path::Path>,
) -> Result<Imported, String>;

/// Lottie or After Effects composition as a precomp layer.
fn nested(cx: &mut PaintCx<'_>, el: &HfElement, style: &ComputedStyle, src: &str, import: Importer) -> Vec<Layer> {
    let (area, radii) = content_box(el, style);
    let active = cx.project.active_comp_id;
    let asset = import(cx.project, src, cx.base_dir);
    cx.project.active_comp_id = active;
    let asset = match asset {
        Ok(a) => a,
        Err(e) => {
            warn(cx, el, "asset-missing", e);
            return vec![placeholder(cx, el, area, radii)];
        }
    };
    report(cx, el, &asset);
    let mut l = source_layer(cx, el, &format!("{}/comp", el.id), &asset);
    let looped = flag(el, &["data-loop", "loop"]);
    play(cx, &mut l, el.start, el.trim_start, el.playback_rate, el.start + el.duration, asset.duration, looped);
    let size = [asset.width, asset.height];
    let fit = if style.raw.contains_key("object-fit") { style.object_fit } else { ObjectFit::Contain };
    place(cx, el, &mut l, size, size, area, fit, style.object_position, radii);
    vec![l]
}

fn video(cx: &mut PaintCx<'_>, el: &HfElement, style: &ComputedStyle) -> Vec<Layer> {
    let (area, radii) = content_box(el, style);
    let src = el.src.as_deref().unwrap_or_default();
    let error = match import_video_cached(cx, src) {
        Ok(asset) => {
            report(cx, el, &asset);
            let mut l = source_layer(cx, el, &format!("{}/video", el.id), &asset);
            let looped = flag(el, &["loop", "data-loop"]);
            if let Some(sample_t) = el
                .attrs
                .get("data-time")
                .and_then(|s| s.trim().parse::<f64>().ok())
                .filter(|t| t.is_finite())
            {
                let total = asset.duration.filter(|d| d.is_finite() && *d > 2.0 * END_GAP);
                let resolved = match total {
                    Some(dur) if looped => sample_t.rem_euclid(dur).min(dur - END_GAP),
                    Some(dur) => sample_t.clamp(0.0, dur - END_GAP),
                    None => sample_t.max(0.0),
                };
                l.start_time = 0.0;
                l.time_remap = Some(Property::new(
                    cx.project.alloc_uid(),
                    "Time Remap",
                    "ADBE Time Remapping",
                    PropValue::Scalar(resolved),
                ));
            } else {
                play(cx, &mut l, el.start, el.trim_start, el.playback_rate, el.start + el.duration, asset.duration, looped);
            }
            let size = [asset.width, asset.height];
            place(cx, el, &mut l, size, size, area, video_fit(style), style.object_position, radii);
            return vec![l];
        }
        Err(e) => e,
    };
    let code = if error.starts_with("video-codec-unavailable") { "video-codec-unavailable" } else { "asset-missing" };
    warn(cx, el, code, error);
    if let Some(poster) = el.attrs.get("poster").filter(|p| !p.trim().is_empty()) {
        let name = format!("{}/poster", el.id);
        if let Some(l) = image(cx, el, &name, poster, area, video_fit(style), style.object_position, radii) {
            return vec![l];
        }
    }
    vec![slate(cx, el, area, radii)]
}

/// Browsers letterbox `<video>` by default.
fn video_fit(style: &ComputedStyle) -> ObjectFit {
    if style.raw.contains_key("object-fit") { style.object_fit } else { ObjectFit::Contain }
}

fn box_layer(
    cx: &mut PaintCx<'_>,
    el: &HfElement,
    name: &str,
    area: [f64; 4],
    radii: [f64; 4],
    color: [f64; 4],
    mark: Option<BezierPath>,
) -> Layer {
    let (widths, heights) = (keys(el, "width"), keys(el, "height"));
    let radius = radii.into_iter().fold(0.0, f64::max);
    let items = uids(cx.project, |uid| {
        let mut shape = rect(uid, area, radius);
        if let ShapeItem::Rect { size, position, .. } = &mut shape {
            let (w0, h0) = (el.rect.width, el.rect.height);
            let tracks: [(&[HfKeyframeSpec], f64); 2] = [(&widths, w0), (&heights, h0)];
            let dims = |v: &[f64]| {
                let grow = |i: usize, base: f64| v.get(i).map_or(0.0, |n| n - base);
                [(area[2] + grow(0, w0)).max(0.0), (area[3] + grow(1, h0)).max(0.0)]
            };
            apply_combined(size, &tracks, &|v| PropValue::Vec2(dims(v)));
            apply_combined(position, &tracks, &|v| {
                let [w, h] = dims(v);
                PropValue::Vec2([area[0] + w / 2.0, area[1] + h / 2.0])
            });
        }
        let paint = fill(uid, color);
        let mut items = vec![group(uid, "Box", vec![shape, paint])];
        if let Some(path) = mark {
            let outline = ShapeItem::Path {
                uid: next(uid),
                name: "Play".into(),
                enabled: true,
                path: prop(uid, "Path", PropValue::Path(path)),
                reversed: false,
            };
            let paint = fill(uid, [0.62, 0.66, 0.74, 1.0]);
            items.insert(0, group(uid, "Play", vec![outline, paint]));
        }
        items
    });
    shape_layer(cx, el, name, items, Some(area))
}

fn placeholder(cx: &mut PaintCx<'_>, el: &HfElement, area: [f64; 4], radii: [f64; 4]) -> Layer {
    box_layer(cx, el, &format!("{}/placeholder", el.id), area, radii, [0.5, 0.5, 0.5, 1.0], None)
}

/// Dark frame with a play mark, standing in for video the engine cannot decode.
fn slate(cx: &mut PaintCx<'_>, el: &HfElement, area: [f64; 4], radii: [f64; 4]) -> Layer {
    let r = area[2].min(area[3]) * 0.16;
    let (x, y) = (area[0] + area[2] / 2.0, area[1] + area[3] / 2.0);
    let mut mark = rounded_rect_path(0.0, 0.0, 0.0, 0.0, [0.0; 4]);
    mark.vertices = [[x - r * 0.5, y - r * 0.87], [x + r, y], [x - r * 0.5, y + r * 0.87]]
        .into_iter()
        .map(|[x, y]| rattlefx_engine::model::property::BezierVertex::corner(x, y))
        .collect();
    mark.closed = true;
    box_layer(cx, el, &format!("{}/slate", el.id), area, radii, [0.1, 0.11, 0.14, 1.0], Some(mark))
}

fn audio(cx: &mut PaintCx<'_>, el: &HfElement) -> Vec<Layer> {
    if flag(el, &["muted"]) {
        return Vec::new();
    }
    let src = el.src.as_deref().unwrap_or_default();
    let asset = match assets::import_audio(cx.project, src, cx.base_dir) {
        Ok(a) => a,
        Err(e) => {
            let code = if e.starts_with("audio-codec") { "audio-codec-unavailable" } else { "asset-missing" };
            warn(cx, el, code, e);
            return Vec::new();
        }
    };
    report(cx, el, &asset);
    let mut l = source_layer(cx, el, &format!("{}/audio", el.id), &asset);
    l.enabled = false;
    l.audio_enabled = true;
    let looped = flag(el, &["loop", "data-loop"]);
    play(cx, &mut l, el.start, el.trim_start, el.playback_rate, el.start + el.duration, asset.duration, looped);
    if !looped {
        // Held last samples would be a DC offset; past its end the source is silent.
        l.time_remap = None;
    }
    levels(el, &mut l.audio_levels);
    vec![l]
}

/// Volume track x `data-gain` (dB) x linear edge fades, as decibel keys.
fn levels(el: &HfElement, target: &mut Property) {
    const STEP: f64 = 0.02;
    const MAX_KEYS: f64 = 4_000.0;
    let seconds = |name: &str| el.attrs.get(name).and_then(|v| v.trim().trim_end_matches('s').parse::<f64>().ok());
    let edge = |name: &str| seconds(name).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0).min(el.duration);
    let (fade_in, fade_out) = (edge("data-fade-in"), edge("data-fade-out"));
    let gain = el.attrs.get("data-gain").and_then(|v| v.trim().trim_end_matches(|c: char| c.is_alphabetic()).trim().parse::<f64>().ok());
    let gain = 10f64.powf(gain.filter(|g| g.is_finite()).unwrap_or(0.0).clamp(-96.0, 48.0) / 20.0);
    let track = keys(el, "volume");
    let (start, end) = (el.start, el.start + el.duration);
    let at = |t: f64| {
        let volume = sample_track(&track, t).as_ref().and_then(number).unwrap_or(el.volume).max(0.0);
        let up = if fade_in > 0.0 { ((t - start) / fade_in).clamp(0.0, 1.0) } else { 1.0 };
        let down = if fade_out > 0.0 { ((end - t) / fade_out).clamp(0.0, 1.0) } else { 1.0 };
        PropValue::Vec2([volume_to_db(volume * gain * up * down); 2])
    };
    target.value = at(start + fade_in);
    let mut spans = Vec::new();
    if fade_in > 0.0 {
        spans.push((start, start + fade_in));
    }
    if fade_out > 0.0 {
        spans.push((end - fade_out, end));
    }
    if let (Some(a), Some(b)) = (track.first(), track.last()) {
        spans.push((a.time.max(start), b.time.min(end)));
    }
    let mut times = Vec::new();
    for (a, b) in spans.into_iter().filter(|(a, b)| b >= a && (b - a).is_finite()) {
        let n = ((b - a) / STEP).ceil().clamp(1.0, MAX_KEYS);
        times.extend((0..=n as u32).map(|i| a + (b - a) * f64::from(i) / n));
    }
    times.sort_by(f64::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    target.keyframes = (1u64..).zip(times).map(|(id, t)| Keyframe::new(id, t, at(t))).collect();
}

#[cfg(test)]
mod tests {
    use super::super::tests::{near, px, render};
    use crate::api::{ExportFormat, ExportOptions, compile_html_to_project, render_html_to_bytes};
    use crate::media::audio::mix_comp_audio;
    use rattlefx_engine::export::{GifOptions, encode_gif};
    use rattlefx_engine::model::ImageF32;

    const RED: [i32; 4] = [255, 0, 0, 255];
    const GREEN: [i32; 4] = [0, 255, 0, 255];
    const BLUE: [i32; 4] = [0, 0, 255, 255];

    /// 40x20: red, green, green, blue columns of 10 px.
    const BARS: &str = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><rect width='10' height='20' fill='%23f00'/><rect x='10' width='20' height='20' fill='%230f0'/><rect x='30' width='10' height='20' fill='%2300f'/></svg>";

    fn img(css: &str, time: f64) -> ImageF32 {
        let tag = format!(r#"<img id="i" src="{BARS}" style="position:absolute;left:50px;top:50px;width:100px;height:100px;{css}">"#);
        render(200, "", &tag, time)
    }

    #[track_caller]
    fn check(img: &ImageF32, x: i32, y: i32, want: [i32; 4]) {
        assert!(near(px(img, x, y), want, 4), "({x},{y}) = {:?}, want {want:?}", px(img, x, y));
    }

    #[test]
    fn object_fit_fill_contain_cover_none() {
        let i = img("", 0.0);
        let back = px(&i, 10, 10);
        check(&i, 60, 60, RED);
        check(&i, 140, 140, BLUE);
        let i = img("object-fit:contain", 0.0);
        check(&i, 60, 100, RED);
        check(&i, 100, 80, GREEN);
        check(&i, 100, 70, back);
        let i = img("object-fit:cover", 0.0);
        check(&i, 55, 55, GREEN);
        check(&i, 145, 145, GREEN);
        check(&i, 45, 100, back);
        check(&i, 155, 100, back);
        let i = img("object-fit:cover;object-position:0% 50%", 0.0);
        check(&i, 70, 100, RED);
        let i = img("object-fit:none", 0.0);
        check(&i, 85, 100, RED);
        check(&i, 75, 100, back);
    }

    #[test]
    fn radius_clips_the_image() {
        let i = img("border-radius:50%", 0.0);
        let back = px(&i, 10, 10);
        check(&i, 54, 54, back);
        check(&i, 146, 146, back);
        check(&i, 54, 100, RED);
        check(&i, 100, 54, GREEN);
    }

    #[test]
    fn missing_image_shows_a_placeholder_and_warns() {
        let tag = r#"<img id="i" src="nope.png" style="position:absolute;left:50px;top:50px;width:100px;height:100px">"#;
        let i = render(200, "", tag, 0.0);
        check(&i, 100, 100, [128, 128, 128, 255]);
        let html = format!(r#"<div data-composition-id="t" data-width="200" data-height="200" data-duration="4">{tag}</div>"#);
        let (doc, _) = compile_html_to_project(&html, None).expect("compiles");
        assert!(doc.diagnostics.iter().any(|d| d.code == "asset-missing" && d.element_id.as_deref() == Some("i")));
    }

    #[test]
    fn animated_width_rescales_the_image() {
        let tag = format!(
            r##"<img id="i" src="{BARS}" style="position:absolute;left:0;top:0;width:40px;height:20px">
            <script>const tl = gsap.timeline({{paused:true}}); tl.to("#i", {{width:160, duration:2, ease:"none"}}, 0);
            window.__timelines = {{t: tl}};</script>"##
        );
        check(&render(200, "", &tag, 0.0), 35, 10, BLUE);
        let i = render(200, "", &tag, 3.0);
        check(&i, 35, 10, RED);
        check(&i, 150, 10, BLUE);
    }

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("hf-paint-media-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("temp dir");
        d
    }

    #[test]
    fn animated_gif_plays_and_loops() {
        let frames = [[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]].map(|c| ImageF32::filled(16, 16, c));
        let gif = encode_gif(&frames, &GifOptions { fps: 2.0, repeat_count: None, speed: 1 }).expect("gif");
        let path = dir("gif").join("a.gif");
        std::fs::write(&path, gif).expect("write");
        let tag = format!(r#"<img src="{}" style="display:block;width:100px;height:100px">"#, path.display());
        for (t, want) in [(0.2, RED), (0.7, BLUE), (1.2, RED), (3.7, BLUE)] {
            assert!(near(px(&render(100, "", &tag, t), 50, 50), want, 8), "{t}");
        }
    }

    #[test]
    fn undecodable_video_uses_its_poster_then_a_slate() {
        let path = dir("video").join("v.mp4");
        std::fs::write(&path, b"\0\0\0\x08free").expect("write");
        let src = path.display();
        let css = "position:absolute;left:0;top:0;width:200px;height:100px";
        let i = render(200, "", &format!(r#"<video src="{src}" poster="{BARS}" data-start="0" data-duration="4" style="{css}"></video>"#), 1.0);
        check(&i, 20, 50, RED);
        let i = render(200, "", &format!(r#"<video src="{src}" data-start="0" data-duration="4" style="{css}"></video>"#), 1.0);
        check(&i, 10, 10, [26, 28, 36, 255]);
        assert!(px(&i, 100, 50)[0] > 140);
    }

    fn wav(seconds: usize) -> Vec<u8> {
        let data = vec![[0u8, 0x40]; 8_000 * seconds].concat();
        let mut b = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data".to_vec();
        b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        b.extend_from_slice(&data);
        b
    }

    #[test]
    fn audio_mixes_with_fades_trim_and_loop_and_reaches_the_mp4() {
        let d = dir("audio");
        std::fs::write(d.join("a.wav"), wav(1)).expect("write");
        let html = |attrs: &str| {
            format!(r#"<div data-composition-id="t" data-width="64" data-height="64" data-duration="2" data-fps="10"><audio id="a" src="a.wav" data-start="0.5" data-duration="1.5" {attrs}></audio></div>"#)
        };
        let level = |attrs: &str, times: &[f64]| -> Vec<f32> {
            let (_, p) = compile_html_to_project(&html(attrs), Some(&d)).expect("compiles");
            let comp = p.active_comp_id.expect("comp");
            let mix = mix_comp_audio(&p, comp, 0.0, 2.0, 8_000).expect("audible");
            times.iter().map(|t| mix.samples[(t * 8_000.0) as usize * 2]).collect()
        };
        let same = |a: Vec<f32>, b: &[f32]| assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02), "{a:?} vs {b:?}");
        same(level(r#"data-volume="0.5""#, &[0.2, 0.7, 1.4, 1.8]), &[0.0, 0.25, 0.25, 0.0]);
        same(level(r#"data-media-start="0.5""#, &[0.7, 1.2]), &[0.5, 0.0]);
        same(level(r#"loop data-fade-in="0.4" data-fade-out="0.4""#, &[0.7, 1.2, 1.55, 1.8]), &[0.25, 0.5, 0.5, 0.25]);
        same(level(r#"data-playback-rate="2""#, &[0.7, 1.2]), &[0.5, 0.0]);
        same(level(r#"data-gain="-6.0206""#, &[0.7]), &[0.25]);
        let mp4 = render_html_to_bytes(&html(""), Some(&d), ExportFormat::Mp4H264, ExportOptions::default()).expect("mp4");
        assert!(mp4.windows(4).any(|w| w == b"soun"));
    }

    #[test]
    fn hidden_or_transparent_audio_stays_audible() {
        let d = dir("audio-hidden");
        std::fs::write(d.join("a.wav"), wav(1)).expect("write");
        for body in [
            r#"<audio id="a" src="a.wav" data-start="0" data-duration="1" style="display:none"></audio>"#,
            r#"<audio id="a" src="a.wav" data-start="0" data-duration="1" style="opacity:0"></audio>"#,
            r#"<div style="display:none"><audio id="a" src="a.wav" data-start="0" data-duration="1"></audio></div>"#,
        ] {
            let html = format!(
                r#"<div data-composition-id="t" data-width="64" data-height="64" data-duration="1" data-fps="10">{body}</div>"#
            );
            let (_, p) = compile_html_to_project(&html, Some(&d)).expect("compiles");
            let comp = p.active_comp_id.expect("comp");
            let mix = mix_comp_audio(&p, comp, 0.0, 1.0, 8_000).expect("audible");
            assert!((mix.samples[4_000 * 2] - 0.5).abs() < 0.02, "{body}");
        }
    }
}
