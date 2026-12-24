//! Built-in block catalog. A block is a list of patch operations, so the bridge alone decides
//! how effects, keyframes and expressions are written in HTML.
//!
//! Keyframes follow the HyperFrames (GSAP) vocabulary: `x`/`y` are pixel offsets from the
//! element's rest position, rotations are degrees, `opacity` and `scale*` are factors, and an
//! easing describes the segment that arrives at its keyframe. Times are composition seconds.

use hyperframes_bridge::{CompositionDocument, HfEffectSpec, HfKeyframeSpec, HfRect, HtmlPatchOp};
use hyperframes_server::HfError;
use serde_json::{Value, json};

const FONT: &str = "Inter, sans-serif";
/// Share of the frame that is title-safe, centred.
const SAFE: f64 = 0.8;
/// Smallest readable text for a 1080 px short side.
const MIN_FONT: f64 = 24.0;
/// The WCAG AA contrast for text.
const MIN_CONTRAST: f64 = 4.5;
const LIGHT: &str = "#ffffff";
const DARK: &str = "#0f172a";

/// Where and how to insert a block.
#[derive(Clone, Debug, Default)]
pub struct Placement {
    pub start: f64,
    pub duration: Option<f64>,
    pub track: Option<i32>,
    pub text: Option<String>,
}

/// An inserted block: the ids it adds and the operations that add it.
#[derive(Clone, Debug)]
pub struct BlockPlan {
    pub element_ids: Vec<String>,
    pub start: f64,
    pub duration: f64,
    pub track_index: i32,
    pub ops: Vec<HtmlPatchOp>,
}

struct Block {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    category: &'static str,
    duration: f64,
    accepts_text: bool,
    elements: &'static str,
    build: fn(&mut Builder, Option<&str>) -> Result<(), HfError>,
}

const BLOCKS: &[Block] = &[
    Block {
        id: "kinetic-title",
        name: "Kinetic Title",
        description: "Bold centred headline, up to three rows that rise in one after the other.",
        category: "text",
        duration: 4.0,
        accepts_text: true,
        elements: "1-3 text rows",
        build: kinetic_title,
    },
    Block {
        id: "glass-lower-third",
        name: "Glass Lower Third",
        description: "Frosted glass panel with an accent bar. First text line is the name, the rest the role.",
        category: "text",
        duration: 5.0,
        accepts_text: true,
        elements: "glass panel, accent bar, 1-2 text lines",
        build: glass_lower_third,
    },
    Block {
        id: "animated-captions",
        name: "Animated Captions",
        description: "Splits the text into short caption groups timed by length. Without a duration, long text gets 0.4 s per word.",
        category: "text",
        duration: 4.0,
        accepts_text: true,
        elements: "one text element per caption group, on one track",
        build: animated_captions,
    },
    Block {
        id: "card-stage-3d",
        name: "3D Card Stage",
        description: "Up to three cards that swing in with perspective. Each text line is one card; lines after the third join the last card.",
        category: "3d",
        duration: 5.0,
        accepts_text: true,
        elements: "1-3 cards with text",
        build: card_stage_3d,
    },
    Block {
        id: "hdr-glow-title",
        name: "HDR Glow Title",
        description: "Headline pushed above display white with a wide bloom. Best on a dark background.",
        category: "text",
        duration: 4.0,
        accepts_text: true,
        elements: "1 text element with exposure and glow",
        build: hdr_glow_title,
    },
    Block {
        id: "particle-burst",
        name: "Particle Burst",
        description: "Full-frame burst of glowing particles, screened over the layers below.",
        category: "vfx",
        duration: 2.5,
        accepts_text: false,
        elements: "1 full-frame particle layer",
        build: particle_burst,
    },
    Block {
        id: "animated-bar-chart",
        name: "Animated Bar Chart",
        description: "Five bars that grow in sequence. The text is the chart title; values and labels are sample data to edit.",
        category: "data",
        duration: 5.0,
        accepts_text: true,
        elements: "title, 5 bars, 5 values, 5 labels",
        build: animated_bar_chart,
    },
    Block {
        id: "flash-through-white",
        name: "Flash Through White",
        description: "Transition that peaks at white halfway through. Centre it on a cut.",
        category: "transition",
        duration: 0.6,
        accepts_text: false,
        elements: "1 full-frame white layer",
        build: flash_through_white,
    },
    Block {
        id: "film-grain-vignette",
        name: "Film Grain and Vignette",
        description: "Film grain and darkened edges over everything on lower tracks.",
        category: "vfx",
        duration: 5.0,
        accepts_text: false,
        elements: "1 full-frame overlay layer",
        build: film_grain_vignette,
    },
    Block {
        id: "lottie-badge",
        name: "Lottie Badge",
        description: "Corner badge that plays a Lottie file. REQUIRED: the file must exist in the project; pass its relative path as the text, e.g. assets/badge.json or assets/badge.lottie.",
        category: "lottie",
        duration: 4.0,
        accepts_text: true,
        elements: "1 Lottie element",
        build: lottie_badge,
    },
];

pub fn catalog_json() -> Value {
    BLOCKS
        .iter()
        .map(|b| {
            json!({
                "id": b.id,
                "name": b.name,
                "description": b.description,
                "category": b.category,
                "defaultDuration": b.duration,
                "acceptsText": b.accepts_text,
                "elements": b.elements,
            })
        })
        .collect()
}

pub fn plan(id: &str, doc: &CompositionDocument, at: &Placement) -> Result<BlockPlan, HfError> {
    let block = BLOCKS.iter().find(|b| b.id == id).ok_or_else(|| {
        let ids: Vec<&str> = BLOCKS.iter().map(|b| b.id).collect();
        HfError::new("unknown-block", format!("Unknown block '{id}'")).with_hint(format!("Valid blocks: {}", ids.join(", ")))
    })?;
    let start = round(at.start);
    // Rounded down, so that the block cannot pass the end.
    let remaining = ((doc.duration - start) * 1e6 + 1e-3).floor() / 1e6;
    if !start.is_finite() || start < 0.0 || remaining <= 0.0 {
        return Err(HfError::new("invalid-start", format!("Start {} s is outside the composition (0 to {} s)", at.start, doc.duration)));
    }
    if let Some(d) = at.duration.filter(|d| !d.is_finite() || round(*d) <= 0.0) {
        return Err(HfError::new("invalid-duration", format!("Duration {d} must be a positive number of seconds")));
    }
    let track = match at.track {
        Some(t) if t < 0 => return Err(HfError::new("invalid-track", format!("Track {t} must be 0 or higher"))),
        Some(t) => t,
        None => doc.elements.iter().map(|e| e.track_index).max().map_or(0, |t| t.saturating_add(1)).max(0),
    };
    let text = at.text.as_deref().map(str::trim).filter(|t| !t.is_empty());
    if text.is_some() && !block.accepts_text {
        return Err(HfError::new("text-not-supported", format!("Block '{id}' shows no text"))
            .with_hint("Omit the text, or choose a block with acceptsText in the catalog"));
    }

    let mut wanted = at.duration.unwrap_or(block.duration);
    if at.duration.is_none() && id == "animated-captions" {
        wanted = wanted.max(0.4 * text.map_or(0, |t| t.split_whitespace().count()) as f64);
    }
    let duration = round(wanted).min(remaining);
    let mut n = 1;
    loop {
        let mut b = Builder {
            w: f64::from(doc.width),
            h: f64::from(doc.height),
            start,
            duration,
            track,
            ink: legible(&doc.background, &[LIGHT, DARK]),
            soft_ink: legible(&doc.background, &["#cbd5e1", "#334155", LIGHT, DARK]),
            prefix: if n == 1 { id.to_string() } else { format!("{id}-{n}") },
            ids: Vec::new(),
            ops: Vec::new(),
        };
        (block.build)(&mut b, text)?;
        if !b.ids.iter().any(|id| id_taken(doc, id)) {
            return Ok(BlockPlan { element_ids: b.ids, start, duration, track_index: track, ops: b.ops });
        }
        n += 1;
    }
}

/// Drops float noise such as 0.30000000000000004, which would end up in the authored HTML.
fn round(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

/// The document model lists timed elements only, so other ids are looked up in the source.
fn id_taken(doc: &CompositionDocument, id: &str) -> bool {
    doc.elements.iter().any(|e| e.id == id) || doc.raw_html.contains(&format!("\"{id}\"")) || doc.raw_html.contains(&format!("'{id}'"))
}

struct Builder {
    w: f64,
    h: f64,
    start: f64,
    duration: f64,
    track: i32,
    /// Colours for main and secondary text that stands directly on the document's background.
    ink: &'static str,
    soft_ink: &'static str,
    prefix: String,
    ids: Vec<String>,
    ops: Vec<HtmlPatchOp>,
}

/// An element to insert. `lane` counts tracks up from the block's own.
struct Item<'a> {
    part: &'a str,
    lane: i32,
    rect: HfRect,
    content: Content<'a>,
    from: f64,
    to: f64,
}

enum Content<'a> {
    Shape,
    Text(&'a str),
    Lottie(&'a str),
}

impl Builder {
    fn end(&self) -> f64 {
        round(self.start + self.duration)
    }

    /// Scales a length designed for a 1080 px short side.
    fn px(&self, v: f64) -> f64 {
        round(v * self.w.min(self.h) / 1080.0)
    }

    fn portrait(&self) -> bool {
        self.h > self.w
    }

    fn frame(&self) -> HfRect {
        HfRect { x: 0.0, y: 0.0, width: self.w, height: self.h }
    }

    /// A centred row as wide as the title-safe area.
    fn row(&self, y: f64, height: f64) -> HfRect {
        HfRect { x: self.w * (1.0 - SAFE) / 2.0, y, width: self.w * SAFE, height }
    }

    /// Adds an element that lasts as long as the block.
    fn add(&mut self, part: &str, lane: i32, rect: HfRect, content: Content) -> Result<String, HfError> {
        let (from, to) = (self.start, self.end());
        self.add_timed(Item { part, lane, rect, content, from, to })
    }

    /// `HtmlPatchOp::AddElement` takes markup, so this writes the bare timed element that the
    /// HyperFrames format documents. Layout, style, effects and motion follow as operations.
    fn add_timed(&mut self, item: Item) -> Result<String, HfError> {
        let id = if item.part.is_empty() { self.prefix.clone() } else { format!("{}-{}", self.prefix, item.part) };
        let track = self.track.checked_add(item.lane).ok_or_else(|| HfError::new("invalid-track", "The track number is too large"))?;
        let timing = format!(
            "id=\"{id}\" class=\"clip\" data-start=\"{}\" data-duration=\"{}\" data-track-index=\"{track}\"",
            item.from,
            round(item.to - item.from)
        );
        let html_snippet = match item.content {
            Content::Shape => format!("<div {timing}></div>"),
            Content::Text(text) => format!("<div {timing}>{}</div>", escape(text)),
            Content::Lottie(src) => format!("<div {timing} data-lottie-src=\"{}\"></div>", escape(src)),
        };
        self.ops.push(HtmlPatchOp::AddElement { html_snippet });
        self.style(&id, "position", "absolute");
        self.ops.push(HtmlPatchOp::SetTransform {
            element_id: id.clone(),
            x: Some(round(item.rect.x)),
            y: Some(round(item.rect.y)),
            width: Some(round(item.rect.width)),
            height: Some(round(item.rect.height)),
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: None,
        });
        self.ids.push(id.clone());
        Ok(id)
    }

    fn style(&mut self, id: &str, property: &str, value: impl Into<String>) {
        self.ops.push(HtmlPatchOp::SetStyle { element_id: id.into(), property: property.into(), value: value.into() });
    }

    fn type_style(&mut self, id: &str, size: f64, weight: u32, align: &str, color: &str) {
        self.style(id, "font-family", FONT);
        self.style(id, "font-size", format!("{size:.1}px"));
        self.style(id, "font-weight", weight.to_string());
        self.style(id, "line-height", "1.2");
        self.style(id, "text-align", align);
        self.style(id, "color", color);
    }

    fn effect(&mut self, id: &str, effect_id: &str, params: &[(&str, Value)]) {
        self.ops.push(HtmlPatchOp::AddEffect {
            element_id: id.into(),
            effect: HfEffectSpec {
                effect_id: effect_id.into(),
                display_name: String::new(),
                enabled: true,
                params: params.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect(),
            },
        });
    }

    fn shadow(&mut self, id: &str, opacity: f64, distance: f64, softness: f64) {
        let (distance, softness) = (self.px(distance), self.px(softness));
        self.effect(id, "ec.perspective.dropshadow", &[("opacity", json!(opacity)), ("distance", json!(distance)), ("softness", json!(softness))]);
    }

    /// A black shadow lifts light text off its background, but smears dark text.
    fn text_shadow(&mut self, id: &str, opacity: f64, distance: f64, softness: f64) {
        if self.ink == LIGHT {
            self.shadow(id, opacity, distance, softness);
        }
    }

    fn glow(&mut self, id: &str, threshold: f64, radius: f64, intensity: f64) {
        let radius = self.px(radius);
        self.effect(
            id,
            "ec.stylize.glow",
            &[("glow_threshold", json!(threshold)), ("glow_radius", json!(radius)), ("glow_intensity", json!(intensity))],
        );
    }

    fn blend(&mut self, id: &str, mode: &str) {
        self.ops.push(HtmlPatchOp::SetBlendMode { element_id: id.into(), blend_mode: mode.into() });
    }

    fn keys(&mut self, id: &str, property: &str, keys: &[(f64, f64, &str)]) {
        for (time, value, easing) in keys {
            self.ops.push(HtmlPatchOp::AddKeyframe {
                element_id: id.into(),
                keyframe: HfKeyframeSpec { property: property.into(), time: round(*time), value: json!(round(*value)), easing: (*easing).into() },
            });
        }
    }

    /// Entrance time, short enough that a brief block still holds its rest pose.
    fn enter(&self) -> f64 {
        (self.duration * 0.25).min(0.7)
    }

    /// Delay of item `i` of `count`; all entrances start within a quarter of the block.
    fn stagger(&self, i: usize, count: usize) -> f64 {
        i as f64 * (self.duration * 0.25 / count.max(1) as f64).min(0.12)
    }

    fn fade(&mut self, id: &str, delay: f64) {
        let (from, to) = (self.start + delay, self.end());
        let (enter, exit) = (self.enter(), (self.duration * 0.15).min(0.4));
        self.keys(id, "opacity", &[(from, 0.0, "none"), (from + enter, 1.0, "power2.out"), (to - exit, 1.0, "none"), (to, 0.0, "power2.in")]);
    }

    /// Moves `property` to its rest value while the element enters.
    fn arrive(&mut self, id: &str, property: &str, delay: f64, from: f64, rest: f64, easing: &str) {
        let t = self.start + delay;
        let enter = self.enter();
        self.keys(id, property, &[(t, from, "none"), (t + enter, rest, easing)]);
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Generous advance-width estimate for bold sans text, in em; the renderer owns the real metrics.
fn text_width(text: &str) -> f64 {
    text.chars()
        .map(|c| match c {
            ' ' => 0.3,
            'M' | 'W' | 'm' | 'w' | '@' | '%' => 0.95,
            c if c.is_uppercase() => 0.75,
            c if (c as u32) < 0x1100 => 0.62,
            _ => 1.05,
        })
        .sum()
}

fn wrap(text: &str, max_em: f64) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            if !line.is_empty() && text_width(&line) + 0.3 + text_width(word) > max_em {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines
}

/// The largest size up to `max` at which `text` fits the box, and its lines at that size.
/// Below a third of `max` a headline no longer reads as one, so that is an error.
fn fit(b: &Builder, text: &str, width: f64, height: f64, max: f64) -> Result<(f64, Vec<String>), HfError> {
    let mut size = max;
    while size >= b.px(MIN_FONT).max(max / 3.0) {
        let lines = wrap(text, width / size);
        if lines.len() as f64 * size * 1.2 <= height && lines.iter().all(|l| text_width(l) * size <= width) {
            return Ok((size, lines));
        }
        size *= 0.95;
    }
    Err(HfError::new("text-too-long", format!("'{}' does not fit this block at a readable size", clip(text)))
        .with_hint("Shorten the text, or use animated-captions for long text"))
}

fn clip(text: &str) -> String {
    let mut out: String = text.chars().take(40).collect();
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

fn kinetic_title(b: &mut Builder, text: Option<&str>) -> Result<(), HfError> {
    let max = b.px(if b.portrait() { 130.0 } else { 150.0 });
    let (size, lines) = fit(b, text.unwrap_or("Make It Move"), b.w * SAFE, max * 3.7, max)?;
    // Small type can wrap to more than three lines; a row then holds several.
    let per_row = lines.len().div_ceil(3).max(1);
    let rows: Vec<String> = lines.chunks(per_row).map(|c| c.join(" ")).collect();
    let height = size * 1.2 * per_row as f64;
    let top = (b.h - height * rows.len() as f64) / 2.0;
    for (i, row) in rows.iter().enumerate() {
        let part = if i == 0 { String::new() } else { format!("row-{}", i + 1) };
        let rect = b.row(top + height * i as f64, height);
        let id = b.add(&part, i as i32, rect, Content::Text(row))?;
        b.type_style(&id, size, 800, "center", b.ink);
        b.style(&id, "letter-spacing", "-0.02em");
        b.text_shadow(&id, 45.0, 6.0, 24.0);
        let delay = b.stagger(i, rows.len());
        b.fade(&id, delay);
        b.arrive(&id, "y", delay, size * 0.7, 0.0, "power4.out");
        b.arrive(&id, "scale", delay, 0.92, 1.0, "power3.out");
    }
    Ok(())
}

fn glass_lower_third(b: &mut Builder, text: Option<&str>) -> Result<(), HfError> {
    let text = text.unwrap_or("Ada Lovelace\nMathematician");
    let (name, role) = text.split_once('\n').map_or((text, ""), |(name, role)| (name.trim(), role.trim()));
    let width = b.w * if b.w > b.h { 0.42 } else { SAFE };
    let (left, pad, bar) = (b.w * (1.0 - SAFE) / 2.0, b.px(36.0), b.px(8.0));
    let text_x = left + pad * 1.5 + bar;
    let text_w = width - pad * 2.5 - bar;
    let (name_size, name_lines) = fit(b, name, text_w, b.px(130.0), b.px(54.0))?;
    let name_h = name_lines.len() as f64 * name_size * 1.2;
    let gap = b.px(8.0);
    let (role_size, role_lines) = fit(b, role, text_w, b.px(80.0), b.px(32.0))?;
    let role_h = role_lines.len() as f64 * role_size * 1.2;
    let inset = pad * 0.8;
    let height = name_h + inset * 2.0 + if role.is_empty() { 0.0 } else { gap + role_h };
    let top = b.h * (1.0 + SAFE) / 2.0 - height;
    let slide = -b.px(80.0);

    let panel = b.add("", 0, HfRect { x: left, y: top, width, height }, Content::Shape)?;
    b.style(&panel, "background", "rgba(20, 28, 44, 0.62)");
    b.style(&panel, "border-radius", format!("{:.1}px", b.px(22.0)));
    b.style(&panel, "backdrop-filter", format!("blur({:.1}px)", b.px(24.0)));
    let softness = b.px(8.0);
    b.effect(
        &panel,
        "ec.stylize.ccglass",
        &[
            ("softness", json!(softness)),
            ("height", json!(18.0)),
            ("displacement", json!(20.0)),
            ("light_intensity", json!(110.0)),
            ("specular", json!(55.0)),
        ],
    );
    b.fade(&panel, 0.0);
    b.arrive(&panel, "x", 0.0, slide, 0.0, "power3.out");

    let accent_rect = HfRect { x: left + pad * 0.75, y: top + inset, width: bar, height: height - inset * 2.0 };
    let accent = b.add("accent", 1, accent_rect, Content::Shape)?;
    b.style(&accent, "background", "#38bdf8");
    b.style(&accent, "border-radius", format!("{:.1}px", bar / 2.0));
    let delay = b.stagger(1, 4);
    b.fade(&accent, delay);
    b.arrive(&accent, "scaleY", delay, 0.0, 1.0, "power3.out");

    let texts = [
        ("name", name, top + inset, name_h, name_size, 700, "#ffffff"),
        ("role", role, top + inset + name_h + gap, role_h, role_size, 500, "#cbd5e1"),
    ];
    for (i, (part, text, y, height, size, weight, color)) in texts.into_iter().enumerate() {
        if text.is_empty() {
            continue;
        }
        let lane = 2 + i as i32;
        let id = b.add(part, lane, HfRect { x: text_x, y, width: text_w, height }, Content::Text(text))?;
        b.type_style(&id, size, weight, "left", color);
        let delay = b.stagger(2 + i, 4);
        b.fade(&id, delay);
        b.arrive(&id, "x", delay, slide / 2.0, 0.0, "power3.out");
    }
    Ok(())
}

fn animated_captions(b: &mut Builder, text: Option<&str>) -> Result<(), HfError> {
    let max_em = if b.portrait() { 11.0 } else { 20.0 };
    let groups = wrap(text.unwrap_or("Every word lands right on time, in short readable groups"), max_em);
    let total: usize = groups.iter().map(|g| g.chars().count()).sum();
    let max = b.px(64.0);
    let height = max * 1.8;
    let y = b.h * if b.portrait() { 0.72 } else { 0.9 } - height;
    let mut seen = 0;
    for (i, group) in groups.iter().enumerate() {
        let from = round(b.start + b.duration * seen as f64 / total as f64);
        seen += group.chars().count();
        let to = round(b.start + b.duration * seen as f64 / total as f64);
        let (size, _) = fit(b, group, b.w * SAFE, height, max)?;
        let part = if i == 0 { String::new() } else { format!("group-{}", i + 1) };
        let rect = b.row(y, height);
        let id = b.add_timed(Item { part: &part, lane: 0, rect, content: Content::Text(group), from, to })?;
        b.type_style(&id, size, 800, "center", b.ink);
        b.text_shadow(&id, 85.0, 3.0, 10.0);
        let enter = ((to - from) * 0.25).min(0.18);
        let exit = ((to - from) * 0.15).min(0.1);
        b.keys(&id, "opacity", &[(from, 0.0, "none"), (from + enter, 1.0, "power2.out"), (to - exit, 1.0, "none"), (to, 0.0, "power2.in")]);
        b.keys(&id, "scale", &[(from, 0.85, "none"), (from + enter, 1.0, "back.out")]);
    }
    Ok(())
}

fn card_stage_3d(b: &mut Builder, text: Option<&str>) -> Result<(), HfError> {
    let cards: Vec<&str> = text.unwrap_or("Design\nAnimate\nShip").splitn(3, '\n').map(str::trim).filter(|t| !t.is_empty()).collect();
    let count = cards.len() as f64;
    let (gap, pad, column) = (b.px(40.0), b.px(28.0), b.portrait());
    let along = if column { b.h } else { b.w } * SAFE;
    let long = ((along - gap * 2.0) / 3.0).min(b.px(480.0));
    let (width, height) = if column { (b.w * 0.7, long) } else { (long, (long * 1.25).min(b.h * SAFE)) };
    let used = long * count + gap * (count - 1.0);
    for (i, (card, color)) in cards.iter().zip(["#4338ca", "#0f766e", "#be185d"]).enumerate() {
        let offset = i as f64 * (long + gap);
        let (x, y) = if column { ((b.w - width) / 2.0, (b.h - used) / 2.0 + offset) } else { ((b.w - used) / 2.0 + offset, (b.h - height) / 2.0) };
        let (size, _) = fit(b, card, width - pad * 2.0, height - pad * 2.0, b.px(60.0))?;
        let part = if i == 0 { String::new() } else { format!("card-{}", i + 1) };
        let id = b.add(&part, i as i32, HfRect { x, y, width, height }, Content::Text(card))?;
        b.type_style(&id, size, 700, "center", "#ffffff");
        b.style(&id, "background", color);
        b.style(&id, "border-radius", format!("{:.1}px", b.px(28.0)));
        b.style(&id, "box-sizing", "border-box");
        b.style(&id, "padding", format!("{pad:.1}px"));
        b.style(&id, "display", "flex");
        b.style(&id, "align-items", "center");
        b.style(&id, "justify-content", "center");
        b.shadow(&id, 50.0, 24.0, 60.0);
        // The outer cards keep a slight turn towards the middle one.
        let rest = (i as f64 - (count - 1.0) / 2.0) * -10.0;
        let delay = b.stagger(i, cards.len());
        b.keys(&id, "transformPerspective", &[(b.start, b.px(1400.0), "none")]);
        b.fade(&id, delay);
        b.arrive(&id, if column { "rotationX" } else { "rotationY" }, delay, rest + 65.0, rest, "power3.out");
        b.arrive(&id, "z", delay, -b.px(500.0), 0.0, "power3.out");
    }
    Ok(())
}

fn hdr_glow_title(b: &mut Builder, text: Option<&str>) -> Result<(), HfError> {
    let max = b.px(if b.portrait() { 140.0 } else { 170.0 });
    let (size, lines) = fit(b, text.unwrap_or("Brilliant"), b.w * SAFE, b.h * 0.5, max)?;
    let height = lines.len() as f64 * size * 1.2;
    let id = b.add("", 0, b.row((b.h - height) / 2.0, height), Content::Text(&lines.join(" ")))?;
    b.type_style(&id, size, 800, "center", if b.ink == LIGHT { "#e0f2fe" } else { b.ink });
    b.effect(&id, "ec.color.exposure", &[("master_exposure", json!(1.0))]);
    b.glow(&id, 35.0, 48.0, 1.6);
    b.fade(&id, 0.0);
    b.keys(&id, "scale", &[(b.start, 0.94, "none"), (b.end(), 1.0, "power2.out")]);
    Ok(())
}

fn particle_burst(b: &mut Builder, _text: Option<&str>) -> Result<(), HfError> {
    let id = b.add("", 0, b.frame(), Content::Shape)?;
    // Black disappears in screen mode, and gives the effect pixels to work on.
    b.style(&id, "background", "#000000");
    b.blend(&id, "screen");
    let (birth, death) = (b.px(16.0), b.px(4.0));
    b.effect(
        &id,
        "ec.sim.ccparticleworld",
        &[
            ("birth_rate", json!(220.0)),
            ("longevity", json!(1.8)),
            ("velocity", json!(1.6)),
            ("gravity", json!(0.3)),
            ("floor_action", json!(0)),
            ("birth_size", json!(birth.clamp(0.5, 160.0))),
            ("death_size", json!(death.min(160.0))),
            ("composite_on_original", json!(false)),
        ],
    );
    b.glow(&id, 40.0, 20.0, 1.0);
    let (start, d) = (b.start, b.duration);
    b.keys(
        &id,
        "opacity",
        &[(start, 0.0, "none"), (start + d * 0.06, 1.0, "power3.out"), (start + d * 0.5, 1.0, "none"), (start + d, 0.0, "power2.inOut")],
    );
    b.keys(&id, "scale", &[(start, 0.6, "none"), (start + d * 0.5, 1.0, "expo.out")]);
    Ok(())
}

fn animated_bar_chart(b: &mut Builder, text: Option<&str>) -> Result<(), HfError> {
    const DATA: [(&str, f64); 5] = [("Mon", 42.0), ("Tue", 58.0), ("Wed", 51.0), ("Thu", 76.0), ("Fri", 94.0)];
    let top = b.h * (1.0 - SAFE) / 2.0;
    let title_h = b.px(150.0);
    let title = text.unwrap_or("Weekly Growth");
    let (size, _) = fit(b, title, b.w * SAFE, title_h, b.px(64.0))?;
    let id = b.add("", 0, b.row(top, title_h), Content::Text(title))?;
    b.type_style(&id, size, 700, "center", b.ink);
    b.fade(&id, 0.0);
    b.arrive(&id, "y", 0.0, b.px(30.0), 0.0, "power3.out");

    let row = b.px(44.0);
    let base = b.h * (1.0 + SAFE) / 2.0 - row * 1.4;
    let tallest = (base - top - title_h - row * 1.4).min(b.w * SAFE);
    let slot = b.w * SAFE / DATA.len() as f64;
    let left = b.w * (1.0 - SAFE) / 2.0;
    for (i, (label, value)) in DATA.into_iter().enumerate() {
        let (n, lane) = (i + 1, 1 + 3 * i as i32);
        let height = tallest * value / 100.0;
        let x = left + slot * i as f64;
        let delay = b.stagger(n, DATA.len() + 1);

        let rect = HfRect { x: x + slot * 0.18, y: base - height, width: slot * 0.64, height };
        let bar = b.add(&format!("bar-{n}"), lane, rect, Content::Shape)?;
        b.style(&bar, "background", if n == DATA.len() { "#38bdf8" } else { "#6366f1" });
        b.style(&bar, "border-radius", format!("{:.1}px", b.px(12.0)));
        b.style(&bar, "transform-origin", "50% 100%");
        b.fade(&bar, delay);
        b.arrive(&bar, "scaleY", delay, 0.0, 1.0, "power3.out");

        let rect = HfRect { x, y: base - height - row * 1.3, width: slot, height: row * 1.2 };
        let id = b.add(&format!("value-{n}"), lane + 1, rect, Content::Text(&value.to_string()))?;
        b.type_style(&id, b.px(36.0), 700, "center", b.ink);
        b.fade(&id, delay);
        b.arrive(&id, "y", delay, height, 0.0, "power3.out");

        let rect = HfRect { x, y: base + row * 0.2, width: slot, height: row * 1.2 };
        let id = b.add(&format!("label-{n}"), lane + 2, rect, Content::Text(label))?;
        b.type_style(&id, b.px(30.0), 500, "center", b.soft_ink);
        b.fade(&id, delay);
    }
    Ok(())
}

fn flash_through_white(b: &mut Builder, _text: Option<&str>) -> Result<(), HfError> {
    let id = b.add("", 0, b.frame(), Content::Shape)?;
    b.style(&id, "background", "#ffffff");
    let (start, d) = (b.start, b.duration);
    b.keys(&id, "opacity", &[(start, 0.0, "none"), (start + d * 0.5, 1.0, "power3.in"), (start + d, 0.0, "power2.out")]);
    Ok(())
}

fn film_grain_vignette(b: &mut Builder, _text: Option<&str>) -> Result<(), HfError> {
    let id = b.add("", 0, b.frame(), Content::Shape)?;
    // The documented HTML has no adjustment layer. Middle grey is neutral in overlay mode, so
    // only the grain and the darkened edges reach the layers below.
    b.style(&id, "background", "#808080");
    b.blend(&id, "overlay");
    let size = b.px(1.6).clamp(0.25, 16.0);
    b.effect(&id, "ec.noise.addgrain", &[("intensity", json!(0.8)), ("size", json!(size)), ("softness", json!(0.3)), ("monochromatic", json!(true))]);
    b.effect(&id, "ec.stylize.ccvignette", &[("amount", json!(70.0)), ("angle_of_view", json!(60.0))]);
    b.fade(&id, 0.0);
    Ok(())
}

fn lottie_badge(b: &mut Builder, text: Option<&str>) -> Result<(), HfError> {
    let hint = "Put a .json or .lottie file in the project and pass its relative path as the text, e.g. assets/badge.json";
    let src = text.ok_or_else(|| HfError::new("missing-source", "lottie-badge needs a Lottie file").with_hint(hint))?;
    let lower = src.to_ascii_lowercase();
    let inside = !src.starts_with('/') && !src.contains([':', '\\']) && !src.split('/').any(|p| p == "..");
    if !inside || !(lower.ends_with(".json") || lower.ends_with(".lottie")) {
        return Err(HfError::new("invalid-source", format!("'{}' is not a Lottie file in the project", clip(src))).with_hint(hint));
    }
    let side = b.px(240.0);
    let rect = HfRect { x: b.w * 0.9 - side, y: b.h * 0.1, width: side, height: side };
    let id = b.add("", 0, rect, Content::Lottie(src))?;
    b.fade(&id, 0.0);
    b.arrive(&id, "scale", 0.0, 0.5, 1.0, "back.out");
    Ok(())
}

/// The first option that reads well on every colour of the document's background, else the best
/// of them. A background that names no colour counts as black, which is what video shows where
/// nothing is drawn.
fn legible(background: &str, options: &[&'static str]) -> &'static str {
    let mut behind = css_luminances(background);
    if behind.is_empty() {
        behind.push(0.0);
    }
    let worst = |ink: &str| {
        let ink = css_luminances(ink).first().copied().unwrap_or_default();
        behind.iter().map(|b| (ink.max(*b) + 0.05) / (ink.min(*b) + 0.05)).fold(f64::INFINITY, f64::min)
    };
    let good = options.iter().find(|o| worst(o) >= MIN_CONTRAST);
    good.or_else(|| options.iter().max_by(|a, b| worst(a).total_cmp(&worst(b)))).copied().unwrap_or(LIGHT)
}

/// The relative luminance of every mostly opaque colour in a CSS value, so gradients, `var()`
/// fallbacks and layered backgrounds count with all their colours.
fn css_luminances(css: &str) -> Vec<f64> {
    let css = css.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut rest = css.as_str();
    while let Some(start) = rest.find(|c: char| c == '#' || c == '-' || c.is_ascii_alphanumeric()) {
        rest = &rest[start..];
        let end = rest[1..].find(|c: char| c != '-' && !c.is_ascii_alphanumeric()).map_or(rest.len(), |i| i + 1);
        let (word, after) = rest.split_at(end);
        rest = after;
        let arguments = after.strip_prefix('(').and_then(|a| a.split_once(')'));
        match (word, arguments) {
            ("url", Some((_, after))) => rest = after,
            ("rgb" | "rgba" | "hsl" | "hsla" | "hwb" | "lab" | "lch" | "oklab" | "oklch" | "color", Some((arguments, after))) => {
                found.extend(function_luminance(word, arguments));
                rest = after;
            }
            _ => found.extend(word.strip_prefix('#').map_or_else(|| named_luminance(word), hex_luminance)),
        }
    }
    found
}

fn hex_luminance(hex: &str) -> Option<f64> {
    let digits: Vec<f64> = hex.chars().map(|c| c.to_digit(16).map(f64::from)).collect::<Option<_>>()?;
    let channels: Vec<f64> = match digits.len() {
        3 | 4 => digits.iter().map(|d| d / 15.0).collect(),
        6 | 8 => digits.chunks(2).map(|d| d.iter().fold(0.0, |sum, digit| sum * 16.0 + digit) / 255.0).collect(),
        _ => return None,
    };
    match channels.as_slice() {
        [r, g, b] => Some(luminance([*r, *g, *b])),
        [r, g, b, alpha] if *alpha >= 0.5 => Some(luminance([*r, *g, *b])),
        _ => None,
    }
}

fn function_luminance(name: &str, arguments: &str) -> Option<f64> {
    // `none` is a missing component, which counts as 0.
    let number = |word: &str| -> Option<f64> {
        let unit = word.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'));
        let value: f64 = word.strip_suffix(unit)?.parse().ok()?;
        Some(match unit {
            "%" => value / 100.0,
            "turn" => value * 360.0,
            "rad" => value.to_degrees(),
            "grad" => value * 0.9,
            _ => value,
        })
    };
    let parts: Vec<&str> = arguments.split([' ', ',', '/', '\t', '\n']).filter(|p| !p.is_empty()).collect();
    let parts = if name == "color" { parts.get(1..)? } else { &parts[..] };
    let component = |i: usize| parts.get(i).and_then(|p| if *p == "none" { Some(0.0) } else { number(p) });
    let (a, b, c) = (component(0)?, component(1)?, component(2)?);
    if parts.len() > 3 && component(3)? < 0.5 {
        return None;
    }
    // Old and new syntax write shares with and without a percent sign.
    let share = |i: usize, value: f64| if parts.get(i).is_some_and(|p| p.ends_with('%')) { value } else { value / 100.0 };
    let hue = |s: f64, l: f64| {
        [0.0, 8.0, 4.0].map(|n| {
            let k = (n + a / 30.0).rem_euclid(12.0);
            l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
        })
    };
    Some(match name {
        "rgb" | "rgba" => {
            let channel = |i: usize, v: f64| if parts.get(i).is_some_and(|p| p.ends_with('%')) { v } else { v / 255.0 };
            luminance([channel(0, a), channel(1, b), channel(2, c)])
        }
        "hsl" | "hsla" => luminance(hue(share(1, b), share(2, c))),
        "hwb" => {
            let (white, black) = (share(1, b), share(2, c));
            let gray = (white + black).max(1.0);
            luminance(hue(1.0, 0.5).map(|v| (v * (1.0 - white - black).max(0.0) + white) / gray))
        }
        // Lightness alone gives the luminance: exactly in Lab, closely in Oklab.
        "lab" | "lch" => ((share(0, a) * 100.0 + 16.0) / 116.0).powi(3).clamp(0.0, 1.0),
        "oklab" | "oklch" => a.powi(3).clamp(0.0, 1.0),
        _ => luminance([a, b, c]),
    })
}

fn named_luminance(name: &str) -> Option<f64> {
    let name = name.replace("grey", "gray");
    let hex = NAMED_COLORS.split_whitespace().find_map(|entry| entry.strip_prefix(name.as_str())?.strip_prefix('#'))?;
    hex_luminance(hex)
}

fn luminance(srgb: [f64; 3]) -> f64 {
    let [r, g, b] = srgb.map(|v| v.clamp(0.0, 1.0)).map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

const NAMED_COLORS: &str = "aliceblue#f0f8ff antiquewhite#faebd7 aqua#00ffff aquamarine#7fffd4 azure#f0ffff beige#f5f5dc \
    bisque#ffe4c4 black#000000 blanchedalmond#ffebcd blue#0000ff blueviolet#8a2be2 brown#a52a2a burlywood#deb887 \
    cadetblue#5f9ea0 chartreuse#7fff00 chocolate#d2691e coral#ff7f50 cornflowerblue#6495ed cornsilk#fff8dc \
    crimson#dc143c cyan#00ffff darkblue#00008b darkcyan#008b8b darkgoldenrod#b8860b darkgray#a9a9a9 darkgreen#006400 \
    darkkhaki#bdb76b darkmagenta#8b008b darkolivegreen#556b2f darkorange#ff8c00 darkorchid#9932cc darkred#8b0000 \
    darksalmon#e9967a darkseagreen#8fbc8f darkslateblue#483d8b darkslategray#2f4f4f darkturquoise#00ced1 \
    darkviolet#9400d3 deeppink#ff1493 deepskyblue#00bfff dimgray#696969 dodgerblue#1e90ff firebrick#b22222 \
    floralwhite#fffaf0 forestgreen#228b22 fuchsia#ff00ff gainsboro#dcdcdc ghostwhite#f8f8ff gold#ffd700 \
    goldenrod#daa520 gray#808080 green#008000 greenyellow#adff2f honeydew#f0fff0 hotpink#ff69b4 indianred#cd5c5c \
    indigo#4b0082 ivory#fffff0 khaki#f0e68c lavender#e6e6fa lavenderblush#fff0f5 lawngreen#7cfc00 lemonchiffon#fffacd \
    lightblue#add8e6 lightcoral#f08080 lightcyan#e0ffff lightgoldenrodyellow#fafad2 lightgray#d3d3d3 lightgreen#90ee90 \
    lightpink#ffb6c1 lightsalmon#ffa07a lightseagreen#20b2aa lightskyblue#87cefa lightslategray#778899 \
    lightsteelblue#b0c4de lightyellow#ffffe0 lime#00ff00 limegreen#32cd32 linen#faf0e6 magenta#ff00ff maroon#800000 \
    mediumaquamarine#66cdaa mediumblue#0000cd mediumorchid#ba55d3 mediumpurple#9370db mediumseagreen#3cb371 \
    mediumslateblue#7b68ee mediumspringgreen#00fa9a mediumturquoise#48d1cc mediumvioletred#c71585 midnightblue#191970 \
    mintcream#f5fffa mistyrose#ffe4e1 moccasin#ffe4b5 navajowhite#ffdead navy#000080 oldlace#fdf5e6 olive#808000 \
    olivedrab#6b8e23 orange#ffa500 orangered#ff4500 orchid#da70d6 palegoldenrod#eee8aa palegreen#98fb98 \
    paleturquoise#afeeee palevioletred#db7093 papayawhip#ffefd5 peachpuff#ffdab9 peru#cd853f pink#ffc0cb plum#dda0dd \
    powderblue#b0e0e6 purple#800080 rebeccapurple#663399 red#ff0000 rosybrown#bc8f8f royalblue#4169e1 \
    saddlebrown#8b4513 salmon#fa8072 sandybrown#f4a460 seagreen#2e8b57 seashell#fff5ee sienna#a0522d silver#c0c0c0 \
    skyblue#87ceeb slateblue#6a5acd slategray#708090 snow#fffafa springgreen#00ff7f steelblue#4682b4 tan#d2b48c \
    teal#008080 thistle#d8bfd8 tomato#ff6347 turquoise#40e0d0 violet#ee82ee wheat#f5deb3 white#ffffff \
    whitesmoke#f5f5f5 yellow#ffff00 yellowgreen#9acd32";
