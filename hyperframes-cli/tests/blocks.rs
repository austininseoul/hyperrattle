use std::collections::BTreeSet;
use std::error::Error;

use hyperframes_bridge::{CompositionDocument, HtmlPatchOp, parse_html};
use hyperframes_cli::blocks::{BlockPlan, Placement, catalog_json, plan};
use hyperframes_server::ProjectStore;
use hyperframes_server::store::bridge_can_patch;
use rattlefx_engine::effects::effect_catalog;
use rattlefx_engine::io_policy::IoPolicy;

type Test = Result<(), Box<dyn Error>>;

const IDS: [&str; 10] = [
    "kinetic-title",
    "glass-lower-third",
    "animated-captions",
    "card-stage-3d",
    "hdr-glow-title",
    "particle-burst",
    "animated-bar-chart",
    "flash-through-white",
    "film-grain-vignette",
    "lottie-badge",
];
const SIZES: [(u32, u32); 3] = [(1920, 1080), (1080, 1920), (1080, 1080)];
const LONG: &str = "Rendering every frame natively makes the whole team faster & <calmer>";

fn html(w: u32, h: u32) -> String {
    format!(
        "<!doctype html><html><body><div id=\"root\" data-composition-id=\"main\" data-start=\"0\" data-duration=\"6\" \
         data-width=\"{w}\" data-height=\"{h}\" data-fps=\"30\"></div></body></html>"
    )
}

/// The stub bridge ignores the source, so the values under test are set here.
fn doc(w: u32, h: u32) -> Result<CompositionDocument, Box<dyn Error>> {
    let mut doc = parse_html(&html(w, h), None)?;
    (doc.width, doc.height, doc.duration) = (w, h, 6.0);
    Ok(doc)
}

fn place(id: &str, start: f64) -> Placement {
    Placement { start, text: (id == "lottie-badge").then(|| "assets/badge.json".to_string()), ..Placement::default() }
}

fn attr(snippet: &str, name: &str) -> Result<f64, Box<dyn Error>> {
    let (_, rest) = snippet.split_once(&format!("{name}=\"")).ok_or("attribute missing")?;
    Ok(rest.split('"').next().ok_or("unterminated")?.parse()?)
}

fn check(plan: &BlockPlan, doc: &CompositionDocument, label: &str) -> Test {
    let (w, h) = (f64::from(doc.width), f64::from(doc.height));
    let mut text = false;
    let mut added = 0;
    for op in &plan.ops {
        let back: HtmlPatchOp = serde_json::from_str(&serde_json::to_string(op)?)?;
        assert_eq!(&back, op, "{label}");
        match op {
            HtmlPatchOp::AddElement { html_snippet: s } => {
                added += 1;
                text = !s.contains("></div>");
                let (start, duration) = (attr(s, "data-start")?, attr(s, "data-duration")?);
                assert!(start >= plan.start && duration > 0.0, "{label}: {s}");
                assert!(start + duration <= plan.start + plan.duration + 1e-9, "{label}: {s}");
                assert!(attr(s, "data-track-index")? >= f64::from(plan.track_index), "{label}: {s}");
            }
            HtmlPatchOp::SetTransform { x: Some(x), y: Some(y), width: Some(rw), height: Some(rh), .. } => {
                let margin = if text { 0.1 } else { 0.0 };
                assert!(*rw > 0.0 && *rh > 0.0, "{label}: {op:?}");
                assert!(*x >= w * margin - 0.5 && x + rw <= w * (1.0 - margin) + 0.5, "{label}: {op:?}");
                assert!(*y >= h * margin - 0.5 && y + rh <= h * (1.0 - margin) + 0.5, "{label}: {op:?}");
            }
            HtmlPatchOp::AddKeyframe { keyframe: k, .. } => {
                assert!(k.time >= plan.start && k.time <= doc.duration, "{label}: {k:?}");
            }
            HtmlPatchOp::AddEffect { effect, .. } => {
                let spec = effect_catalog().iter().find(|s| s.id == effect.effect_id).ok_or("unknown effect")?;
                for (name, value) in &effect.params {
                    let p = spec.params.iter().find(|p| &p.id == name).ok_or_else(|| format!("unknown {name}"))?;
                    if let Some(v) = value.as_f64() {
                        assert!(p.min.is_none_or(|m| v >= m), "{label}: {name} = {v}");
                        assert!(p.max.is_none_or(|m| v <= m), "{label}: {name} = {v}");
                    }
                }
            }
            _ => {}
        }
    }
    assert_eq!(added, plan.element_ids.len(), "{label}");
    Ok(())
}

#[test]
fn every_block_fits_every_aspect_ratio() -> Test {
    for (w, h) in SIZES {
        let doc = doc(w, h)?;
        for id in IDS {
            // 5.9 s leaves a tenth of a second: the plan must shrink to fit.
            for start in [0.0, 1.3, 5.9] {
                let p = plan(id, &doc, &place(id, start))?;
                assert!(p.start + p.duration <= doc.duration + 1e-9, "{id}");
                check(&p, &doc, &format!("{id} {w}x{h} at {start}"))?;
            }
        }
        for id in ["kinetic-title", "glass-lower-third", "animated-captions", "card-stage-3d", "hdr-glow-title", "animated-bar-chart"] {
            let p = plan(id, &doc, &Placement { text: Some(LONG.into()), ..Placement::default() })?;
            check(&p, &doc, &format!("{id} {w}x{h} long text"))?;
            let markup: String = p.ops.iter().map(|o| format!("{o:?}")).collect();
            assert!(markup.contains("&lt;calmer&gt;") && !markup.contains("<calmer>"), "{id} must escape text");
        }
    }
    Ok(())
}

#[test]
fn text_contrasts_with_the_background_in_any_css_form() -> Test {
    let light = [
        "#fff", "#F8FAFC", "#f8fafcff", "White", "ivory", "lightGrey", "rgb(248, 250, 252)", "rgb(97% 98% 99% / 1)",
        "rgba(248,250,252,0.9)", "hsl(210, 40%, 98%)", "hsl(210deg 40 98)", "hwb(210 96% 1%)", "lab(98% 0 -1)",
        "oklch(0.98 0.01 250)", "color(srgb 0.97 0.98 0.99)", "linear-gradient(135deg, #ffffff 0%, #e2e8f0 100%)",
        "url(assets/black.png) center / cover #fafafa", "var(--black, #f5f5f5)",
    ];
    let dark = [
        "#000", "#10141c", "navy", "rgb(16 20 28)", "hsl(220, 27%, 9%)", "hwb(220 6% 89%)", "lab(7% 0 -5)", "oklch(19% 0.02 260)",
        "color(display-p3 0.06 0.08 0.11)", "radial-gradient(circle, #1e293b, #020617)", "transparent", "rgba(255, 255, 255, 0)",
        "#ffffff00", "var(--white)", "", "#", "rgb(", "é", "url(white.png)",
    ];
    let mut doc = doc(1920, 1080)?;
    for (backgrounds, main, title) in [(&light[..], "#0f172a", "#0f172a"), (&dark[..], "#ffffff", "#e0f2fe")] {
        for background in backgrounds {
            doc.background = (*background).to_string();
            for id in ["kinetic-title", "animated-captions", "hdr-glow-title", "animated-bar-chart"] {
                let p = plan(id, &doc, &Placement::default())?;
                let color = p.ops.iter().find_map(|op| match op {
                    HtmlPatchOp::SetStyle { property, value, .. } if property == "color" => Some(value.as_str()),
                    _ => None,
                });
                assert_eq!(color, Some(if id == "hdr-glow-title" { title } else { main }), "{id} on '{background}'");
            }
        }
    }
    doc.background = "#ffffff".to_string();
    let on_light = plan("glass-lower-third", &doc, &Placement::default())?.ops;
    doc.background = "#000000".to_string();
    assert_eq!(plan("glass-lower-third", &doc, &Placement::default())?.ops, on_light, "the panel is its own background");
    Ok(())
}

#[test]
fn a_second_insert_gets_new_ids() -> Test {
    for id in IDS {
        let mut doc = doc(1920, 1080)?;
        let first = plan(id, &doc, &place(id, 0.0))?;
        assert_eq!(first.element_ids.first().map(String::as_str), Some(id));
        for op in &first.ops {
            if let HtmlPatchOp::AddElement { html_snippet } = op {
                doc.raw_html.push_str(html_snippet);
            }
        }
        let second = plan(id, &doc, &place(id, 0.0))?;
        assert_eq!(second.element_ids.first(), Some(&format!("{id}-2")));
        let all: BTreeSet<&String> = first.element_ids.iter().chain(&second.element_ids).collect();
        assert_eq!(all.len(), first.element_ids.len() + second.element_ids.len(), "{id}");
    }
    Ok(())
}

#[test]
fn captions_follow_each_other() -> Test {
    let doc = doc(1080, 1920)?;
    let p = plan("animated-captions", &doc, &Placement { text: Some(LONG.into()), ..Placement::default() })?;
    let mut end = 0.0;
    for op in &p.ops {
        if let HtmlPatchOp::AddElement { html_snippet: s } = op {
            assert!((attr(s, "data-start")? - end).abs() < 1e-9, "{s}");
            end = attr(s, "data-start")? + attr(s, "data-duration")?;
        }
    }
    assert!(p.element_ids.len() > 2);
    assert!((end - p.duration).abs() < 1e-9);
    Ok(())
}

#[test]
fn bad_requests_name_the_problem() -> Test {
    let doc = doc(1920, 1080)?;
    let code = |id: &str, at: Placement| plan(id, &doc, &at).err().map(|e| e.code).unwrap_or_default();
    let unknown = plan("nope", &doc, &Placement::default()).err().ok_or("must fail")?;
    assert_eq!(unknown.code, "unknown-block");
    let hint = unknown.hint.ok_or("no hint")?;
    assert!(IDS.iter().all(|id| hint.contains(id)));
    for start in [-1.0, 6.0, f64::NAN] {
        assert_eq!(code("kinetic-title", Placement { start, ..Placement::default() }), "invalid-start");
    }
    for d in [0.0, -1.0, f64::INFINITY, f64::NAN] {
        assert_eq!(code("kinetic-title", Placement { duration: Some(d), ..Placement::default() }), "invalid-duration");
    }
    let text = |t: &str| Placement { text: Some(t.into()), ..Placement::default() };
    assert_eq!(code("lottie-badge", Placement::default()), "missing-source");
    assert_eq!(code("lottie-badge", text("../badge.json")), "invalid-source");
    assert_eq!(code("kinetic-title", text(&LONG.repeat(20))), "text-too-long");
    assert_eq!(code("particle-burst", text("x")), "text-not-supported");
    Ok(())
}

#[test]
fn catalog_lists_every_block() -> Test {
    let catalog = catalog_json();
    let entries = catalog.as_array().ok_or("not an array")?;
    let ids: Vec<&str> = entries.iter().filter_map(|e| e["id"].as_str()).collect();
    assert_eq!(ids, IDS);
    for e in entries {
        assert!(e["defaultDuration"].as_f64().is_some_and(|d| d > 0.0) && e["acceptsText"].is_boolean());
        assert!(["name", "description", "category", "elements"].iter().all(|k| e[*k].is_string()), "{e}");
    }
    Ok(())
}

#[test]
fn plans_apply_through_the_store() -> Test {
    for (w, h) in SIZES {
        for id in IDS {
            let mut store = ProjectStore::from_html(html(w, h), None, IoPolicy::default())?;
            let before = store.html().to_string();
            let p = plan(id, store.doc(), &place(id, 0.0))?;
            let result = store.patch(&p.ops);
            if bridge_can_patch() {
                assert!(result?.html_changed, "{id}");
                for element in &p.element_ids {
                    assert!(store.doc().elements.iter().any(|e| &e.id == element), "{element}");
                }
                let again = plan(id, store.doc(), &place(id, 0.0))?;
                assert!(again.track_index > p.track_index, "{id}");
                assert!(again.element_ids.iter().all(|e| !p.element_ids.contains(e)), "{id}");
            } else {
                assert_eq!(result.err().map(|e| e.code).as_deref(), Some("bridge-unavailable"), "{id}");
                assert_eq!(store.html(), before);
            }
        }
    }
    Ok(())
}
