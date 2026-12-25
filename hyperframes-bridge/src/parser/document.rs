//! Assembles a [`CompositionDocument`] from HTML.
//!
//! Phases: sub-composition inlining, canvas and variables, scripts, final cascade + layout, timing,
//! track merging (CSS < script < `data-keyframes`), then one [`HfElement`] per rendered element.
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::Value;

use super::contract::{ClipTiming, composition_root, resolve_timings};
use super::{dims, frame_md, variables};
use crate::anim::{TrackMap, canonical_property};
use crate::api::{
    BridgeError, CompositionDocument, DiagnosticSeverity, HfDiagnostic, HfEffectSpec, HfElement, HfElementKind,
    HfElementStyle, HfKeyframeSpec, HfRect, HfTextLine,
};
use crate::css::anim::compile_css_animations;
use crate::css::cascade::{StyleMap, cascade, collect_stylesheets, materialize_pseudo_elements};
use crate::css::layout::{LayoutTree, layout};
use crate::css::parser::Stylesheet;
use crate::css::style::{ComputedStyle, Dim, Display, Position, TextAlignCss};
use crate::dom::{Dom, NodeId, NodeKind};
use crate::gsap::{ScriptEnv, run_scripts};
use crate::media::assets;
use crate::vfx::{effects, styles};

const DEFAULT_SIZE: (u32, u32) = (1920, 1080);
const DEFAULT_DURATION: f64 = 5.0;
const MAX_SUB_DEPTH: usize = 8;
const MAX_SUB_COMPOSITIONS: usize = 256;
const SCOPE_ATTR: &str = "data-hf-scope";

/// Parses, lays out and animates a HyperFrames document. Only blank input (no element at all) is an error;
/// everything else degrades to diagnostics.
pub fn parse_document(html: &str, base_dir: Option<&Path>) -> Result<CompositionDocument, BridgeError> {
    parse_document_with_cache(html, base_dir, None)
}

/// Parses and lays out HTML using an optional shared [`crate::frame_stream::MediaCache`] to avoid
/// per-frame disk reads when probing video/image natural dimensions and durations.
pub fn parse_document_with_cache(
    html: &str,
    base_dir: Option<&Path>,
    media_cache: Option<&crate::frame_stream::MediaCache>,
) -> Result<CompositionDocument, BridgeError> {
    parse_document_with_cache_and_io(
        html,
        base_dir,
        media_cache,
        &rattlefx_engine::io_policy::IoPolicy::unrestricted(),
    )
}

/// Parses and lays out HTML while enforcing `io` confinement on sub-compositions and media probes.
pub fn parse_document_with_cache_and_io(
    html: &str,
    base_dir: Option<&Path>,
    media_cache: Option<&crate::frame_stream::MediaCache>,
    io: &rattlefx_engine::io_policy::IoPolicy,
) -> Result<CompositionDocument, BridgeError> {
    if html.trim().is_empty() {
        return Err(BridgeError::new("empty-html", "the document is empty"));
    }
    let mut dom = Dom::parse(html);
    unwrap_root_template(&mut dom);
    let root = stage_root(&dom).ok_or_else(|| BridgeError::new("empty-html", "the document has no elements"))?;
    let mut diagnostics = Vec::new();
    expand_sub_compositions(&mut dom, root, base_dir, io, &mut diagnostics)?;

    let frame_tokens = base_dir
        .filter(|d| !io.is_confined() || io.check_read(d.join("frame.md")).is_ok() || io.check_read(d.join("DESIGN.md")).is_ok())
        .map(frame_md::load_tokens)
        .unwrap_or_default();
    let (vars, var_diags) = variables::collect_variables(&dom, root);
    diagnostics.extend(var_diags);
    variables::apply_variables(&mut dom, root, &vars);
    let mut root_vars: BTreeMap<String, String> = frame_tokens.iter().map(|(k, v)| (custom(k), v.clone())).collect();
    root_vars.extend(vars.iter().map(|(k, v)| (custom(k), variables::value_to_string(v))));

    let (width, height) = canvas_size(&dom, root, &root_vars);
    let styler = Rc::new(Styler {
        root,
        root_vars,
        viewport: (f64::from(width), f64::from(height)),
        base_dir: base_dir.map(Path::to_path_buf),
        io: io.clone(),
        media_cache: media_cache.cloned(),
        naturals: RefCell::default(),
        cache: RefCell::default(),
    });
    let fps = num_attr(&dom, root, "data-fps").filter(|f| *f > 0.0 && *f <= 1000.0).unwrap_or(30.0);
    let authored = num_attr(&dom, root, "data-duration")
        .or_else(|| num_attr(&dom, root, "data-composition-duration"))
        .filter(|d| *d > 0.0);

    let env = script_env(&styler, &dom, fps, authored.unwrap_or(0.0), vars.clone());
    let script = run_scripts(&mut dom, env);
    diagnostics.extend(script.diagnostics);
    let mut tracks = script.tracks;
    reveal_animated_display(&mut dom, &styler, &mut tracks);

    let mut natural_durations = HashMap::new();
    for n in dom.descendants(root) {
        if matches!(dom.tag(n), "video" | "audio")
            && !dom.has_attr(n, "data-duration")
            && let Some(d) = media_src(&dom, n).and_then(|s| {
                if io.is_confined()
                    && !s.trim().split_once(':').is_some_and(|(sc, _)| sc.eq_ignore_ascii_case("data"))
                {
                    let resolved = assets::resolve_src(&s, base_dir).ok()?;
                    io.check_read(&resolved).ok()?;
                }
                media_cache
                    .and_then(|c| c.natural_duration(&s, base_dir))
                    .or_else(|| assets::natural_duration(&s, base_dir))
            })
        {
            natural_durations.insert(n, d);
        }
    }
    let (clips, timing_diags) = resolve_timings(&dom, root, &|n| natural_durations.get(&n).copied());
    diagnostics.extend(timing_diags);
    let duration = authored.unwrap_or_else(|| derived_duration(&dom, &clips, &script.timelines));

    let text_hints = animated_text_hints(&dom, &mut tracks);
    let state = {
        let initial = styler.solve_with_text_hints(&dom, &text_hints);
        if apply_data_fit_and_fill(&mut dom, root, &initial) {
            styler.solve_with_text_hints(&dom, &text_hints)
        } else {
            initial
        }
    };
    let mut dom = state.dom.clone();
    let clips: HashMap<NodeId, ClipTiming> = clips.into_iter().map(|c| (c.node, c)).collect();
    let mut merged = compile_css_animations(
        &dom,
        &state.styles,
        &state.layout,
        &state.sheets,
        &|n| nearest_clip(&dom, &clips, n).map_or(0.0, |c| c.start),
        duration,
        styler.viewport,
    );
    merged.extend(tracks);
    apply_keyframe_overrides(&dom, root, &mut merged, &mut diagnostics);

    let keys = element_keys(&dom, root);
    let hf_ids = mint_hf_ids(&dom);
    let animated: HashSet<NodeId> = merged.keys().map(|(n, _)| *n).collect();
    let svg_inner = tag_svg_inner(&mut dom, root, &keys, &animated);
    let mut emitter = Emitter {
        dom: &dom,
        state: &state,
        tracks: &merged,
        clips: &clips,
        keys: &keys,
        hf_ids: &hf_ids,
        svg_inner: &svg_inner,
        duration,
        elements: Vec::new(),
        diagnostics,
    };
    emitter.walk(root);
    let Emitter { elements, diagnostics, .. } = emitter;

    Ok(CompositionDocument {
        composition_id: dom
            .attr(root, "data-composition-id")
            .filter(|s| !s.is_empty())
            .map_or_else(|| dom.element_key(root), str::to_string),
        width,
        height,
        fps,
        duration,
        resolution_preset: dims::preset_for(width, height).to_string(),
        background: document_background(&dom, root, &state.styles),
        elements,
        variables: vars.iter().map(|(k, v)| (k.clone(), variables::value_to_string(v))).collect(),
        frame_tokens,
        diagnostics,
        raw_html: html.to_string(),
        base_dir: base_dir.map(|p| p.to_string_lossy().into_owned()),
    })
}

/// The element painted as the stage. `<html data-composition-id>` only labels the file: the scene root is
/// the composition (or else the first rendered element) inside it.
fn stage_root(dom: &Dom) -> Option<NodeId> {
    let rendered = |&n: &NodeId| dom.is_element(n) && !is_skipped_tag(dom.tag(n)) && !in_template(dom, n);
    let root = composition_root(dom).filter(rendered);
    root.or_else(|| {
        let all: Vec<NodeId> = dom.descendants(0).into_iter().filter(rendered).collect();
        all.iter().copied().find(|&n| dom.has_attr(n, "data-composition-id")).or_else(|| all.first().copied())
    })
}

fn custom(name: &str) -> String {
    if name.starts_with("--") { name.to_string() } else { format!("--{name}") }
}

/// Leading number of an attribute (`"1920px"` is 1920).
fn num_attr(dom: &Dom, n: NodeId, name: &str) -> Option<f64> {
    let s = dom.attr(n, name)?.trim();
    let end = s.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))).unwrap_or(s.len());
    s.get(..end)?.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// HTML boolean attribute semantics, except that `"false"`, `"0"`, `"no"` and `"off"` disable.
fn flag_attr(dom: &Dom, n: NodeId, name: &str) -> Option<bool> {
    dom.attr(n, name).map(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "false" | "0" | "no" | "off"))
}

fn is_skipped_tag(tag: &str) -> bool {
    matches!(
        tag,
        "" | "html" | "head" | "body" | "script" | "style" | "template" | "meta" | "link" | "title" | "base" | "br"
            | "wbr" | "source" | "track" | "noscript" | "param"
    )
}

fn diag(
    dom: &Dom,
    n: NodeId,
    severity: DiagnosticSeverity,
    code: &str,
    attribute: &str,
    message: String,
) -> HfDiagnostic {
    let attr = dom.attr_node(n, attribute);
    HfDiagnostic {
        severity,
        code: code.to_string(),
        message,
        element_id: Some(dom.element_key(n)),
        attribute: Some(attribute.to_string()),
        span: attr
            .and_then(|a| a.value_span.or(a.span))
            .or_else(|| dom.element(n).and_then(|e| e.start_tag)),
    }
}

// ---- sub-compositions ----

/// The template holding a scene: carries `data-composition-id` itself or on a direct child.
fn scene_template(dom: &Dom) -> Option<NodeId> {
    let templates: Vec<NodeId> = dom.descendants(0).into_iter().filter(|&n| dom.tag(n) == "template").collect();
    let is_scene = |t: NodeId| {
        dom.has_attr(t, "data-composition-id")
            || dom.child_elements(t).iter().any(|&c| dom.has_attr(c, "data-composition-id"))
    };
    templates.iter().copied().find(|&t| is_scene(t)).or_else(|| templates.first().copied())
}

/// A standalone sub-composition file keeps its whole scene in a `<template>`: moves it into the page,
/// preserving source spans so that it stays editable.
fn unwrap_root_template(dom: &mut Dom) {
    let mut stack = vec![0];
    while let Some(n) = stack.pop() {
        if n != 0 && dom.is_element(n) && !is_skipped_tag(dom.tag(n)) {
            return;
        }
        if dom.tag(n) != "template" {
            stack.extend(dom.children(n));
        }
    }
    let Some(template) = scene_template(dom) else { return };
    let Some(parent) = dom.parent(template) else { return };
    for child in dom.children(template).to_vec() {
        dom.insert_before(parent, child, Some(template));
    }
    dom.detach(template);
}

struct SubSource {
    /// Identifies the source for cycle detection.
    identity: String,
    html: String,
    declarations: Option<String>,
    /// Directory of the file relative to the project, with a trailing slash (or empty).
    prefix: String,
    /// In-document template whose nodes have not been mounted yet.
    template: Option<NodeId>,
}

fn in_template(dom: &Dom, n: NodeId) -> bool {
    dom.closest(n, "template").is_some()
}

fn composition_src(dom: &Dom, n: NodeId) -> Option<String> {
    ["data-composition-src", "data-composition-file"]
        .iter()
        .find_map(|a| dom.attr(n, a))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `used` holds the markup of templates whose nodes already moved into a host.
fn load_sub(
    dom: &Dom,
    host: NodeId,
    base: Option<&Path>,
    io: &rattlefx_engine::io_policy::IoPolicy,
    used: &HashMap<NodeId, String>,
) -> Option<Result<SubSource, (bool, String)>> {
    if let Some(src) = composition_src(dom, host) {
        let read = || -> Result<SubSource, (bool, String)> {
            let path = assets::resolve_src(&src, base).map_err(|e| (false, e))?;
            if io.is_confined() {
                io.check_read(&path).map_err(|e| (true, e))?;
            }
            let text = std::fs::read_to_string(&path).map_err(|e| (false, format!("{}: {e}", path.display())))?;
            let sub = Dom::parse(&text);
            let mut html = String::new();
            let body = sub.body();
            let content = scene_template(&sub).or(body).unwrap_or(0);
            if sub.tag(content) != "template" {
                for n in sub.descendants(0) {
                    if matches!(sub.tag(n), "style" | "script") && !is_inside(&sub, n, content) {
                        html.push_str(&sub.outer_html(n));
                    }
                }
            }
            html.push_str(&sub.inner_html(content));
            let declarations = sub
                .descendants(0)
                .into_iter()
                .find(|&n| sub.tag(n) == "html")
                .and_then(|n| sub.attr(n, "data-composition-variables"))
                .map(str::to_string);
            let prefix = match src.rfind('/') {
                Some(i) if !has_scheme(&src) => src.get(..=i).unwrap_or("").to_string(),
                _ => String::new(),
            };
            Ok(SubSource { identity: path.to_string_lossy().into_owned(), html, declarations, prefix, template: None })
        };
        return Some(read());
    }
    let id = dom.attr(host, "data-composition-id")?;
    if !dom.child_elements(host).is_empty() {
        return None;
    }
    let ids = [format!("{id}-template"), id.to_string()];
    let template = ids.iter().find_map(|want| {
        dom.descendants(0).into_iter().find(|&n| dom.tag(n) == "template" && dom.attr(n, "id") == Some(want))
    });
    let template = template.or_else(|| {
        dom.descendants(0).into_iter().find(|&n| dom.tag(n) == "template" && dom.attr(n, "data-composition-id") == Some(id))
    })?;
    Some(Ok(SubSource {
        identity: format!("template#{id}"),
        html: used.get(&template).cloned().unwrap_or_else(|| dom.inner_html(template)),
        declarations: dom.attr(template, "data-composition-variables").map(str::to_string),
        prefix: String::new(),
        template: (!used.contains_key(&template)).then_some(template),
    }))
}

fn has_scheme(s: &str) -> bool {
    s.starts_with('/') || s.starts_with('#') || s.split_once(':').is_some_and(|(p, _)| p.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Inlines external files and `<template>`s into their hosts, breadth first.
fn expand_sub_compositions(
    dom: &mut Dom,
    root: NodeId,
    base: Option<&Path>,
    io: &rattlefx_engine::io_policy::IoPolicy,
    diags: &mut Vec<HfDiagnostic>,
) -> Result<(), BridgeError> {
    let hosts = |dom: &Dom, under: NodeId| -> Vec<NodeId> {
        let is_host = |n: &NodeId| dom.has_attr(*n, "data-composition-id") || composition_src(dom, *n).is_some();
        dom.descendants(under).into_iter().filter(is_host).filter(|&n| !in_template(dom, n)).collect()
    };
    let mut queue: std::collections::VecDeque<(NodeId, Vec<String>)> =
        std::iter::once(root).chain(hosts(dom, root)).map(|n| (n, Vec::new())).collect();
    let mut mounted = 0usize;
    let mut used = HashMap::new();
    while let Some((host, chain)) = queue.pop_front() {
        let source = match load_sub(dom, host, base, io, &used) {
            None => continue,
            Some(Err((true, e))) => {
                return Err(BridgeError::new("access-denied", format!("Sub-composition blocked by I/O policy: {e}")));
            }
            Some(Err((false, e))) => {
                let message = format!("cannot load sub-composition: {e}");
                let sev = DiagnosticSeverity::Error;
                diags.push(diag(dom, host, sev, "composition-load-failed", "data-composition-src", message));
                continue;
            }
            Some(Ok(s)) => s,
        };
        if chain.contains(&source.identity) || chain.len() >= MAX_SUB_DEPTH || mounted >= MAX_SUB_COMPOSITIONS {
            let message = format!("sub-composition `{}` is recursive or nested too deeply", source.identity);
            let sev = DiagnosticSeverity::Error;
            diags.push(diag(dom, host, sev, "composition-cycle", "data-composition-src", message));
            continue;
        }
        mount(dom, host, &source, mounted, base);
        mounted += 1;
        let mut chain = chain;
        chain.push(source.identity);
        if let Some(t) = source.template {
            used.insert(t, source.html);
        }
        queue.extend(hosts(dom, host).into_iter().map(|n| (n, chain.clone())));
    }
    Ok(())
}

fn mount(dom: &mut Dom, host: NodeId, source: &SubSource, index: usize, base: Option<&Path>) {
    for c in dom.children(host).to_vec() {
        dom.detach(c);
    }
    // The first mount takes the authored nodes, so they keep their ids and source spans.
    let top = match source.template {
        Some(t) => {
            let nodes = dom.children(t).to_vec();
            for &c in &nodes {
                dom.append_child(host, c);
            }
            nodes
        }
        None => dom.append_fragment(host, &source.html),
    };
    let scope = index.to_string();
    dom.set_attr(host, SCOPE_ATTR, &scope);
    let inner = top.iter().copied().find(|&n| dom.has_attr(n, "data-composition-id"));
    if let Some(decls) = &source.declarations {
        let owner = inner.unwrap_or(host);
        if !dom.has_attr(owner, "data-composition-variables") {
            dom.set_attr(owner, "data-composition-variables", decls);
        }
    }
    if let Some(inner) = inner {
        // The scene lives exactly as long as its host.
        if let Some(d) = dom.attr(host, "data-duration").map(str::to_string) {
            dom.set_attr(inner, "data-duration", &d);
        }
        let size = |a: &str| num_attr(dom, inner, a).map_or_else(|| "100%".to_string(), |v| format!("{v}px"));
        let style = format!(
            "{};width:{};height:{}",
            dom.attr(inner, "style").unwrap_or("").trim_end_matches(';'),
            size("data-width"),
            size("data-height")
        );
        dom.set_attr(inner, "style", style.trim_start_matches(';'));
    }
    for (attr, prop) in [("data-width", "width"), ("data-height", "height")] {
        let style = dom.attr(host, "style").unwrap_or("").to_string();
        let authored = crate::css::parser::parse_declarations(&style).iter().any(|d| d.name == prop);
        if let Some(v) = num_attr(dom, host, attr).filter(|_| !authored && composition_src(dom, host).is_some()) {
            dom.set_attr(host, "style", format!("{style};{prop}:{v}px").trim_start_matches(';'));
        }
    }
    let host_id = dom.attr(host, "data-composition-id").unwrap_or("").to_string();
    let vars = {
        let mut v = variables::collect_variables(dom, inner.unwrap_or(host)).0;
        if let Some(Value::Object(o)) = dom.attr(host, "data-variable-values").and_then(|s| serde_json::from_str(s).ok()) {
            v.extend(o);
        }
        serde_json::to_string(&v).unwrap_or_else(|_| "{}".into())
    };
    let mut scripts = Vec::new();
    for n in dom.descendants(host) {
        match dom.tag(n) {
            "style" => {
                let mut css = rewrite_css_urls(&dom.text_content(n), &source.prefix, base).replace(":root", "&");
                if inner.is_none() && !host_id.is_empty() {
                    for q in ['"', '\''] {
                        css = css.replace(&format!("[data-composition-id={q}{host_id}{q}]"), "&");
                    }
                }
                // Native CSS nesting confines the sheet to this instance.
                dom.set_text_content(n, &format!("[{SCOPE_ATTR}=\"{scope}\"] {{\n{css}\n}}"));
            }
            "script" => scripts.push(n),
            _ => {
                for a in ["src", "href", "poster", "data-lottie-src", "data-aep-src", "data-composition-src", "data-composition-file"] {
                    if let Some(v) = dom.attr(n, a).map(|v| rebase(v, &source.prefix, base)) {
                        dom.set_attr(n, a, &v);
                    }
                }
                if let Some(s) = dom.attr(n, "style").filter(|s| s.contains("url(")) {
                    let s = rewrite_css_urls(s, &source.prefix, base);
                    dom.set_attr(n, "style", &s);
                }
            }
        }
    }
    if let (Some(&first), Some(&last)) = (scripts.first(), scripts.last()) {
        // Each instance's scripts see its own variables.
        let enter = format!(
            "window.__hfOuter = window.__hyperframes; \
             window.__hyperframes = Object.assign({{}}, window.__hfOuter, {{ getVariables: function () {{ return {vars}; }} }});"
        );
        for (at, after, js) in [(first, false, enter.as_str()), (last, true, "window.__hyperframes = window.__hfOuter;")] {
            let Some(parent) = dom.parent(at) else { continue };
            let script = dom.create_element("script");
            dom.set_text_content(script, js);
            let before = if after {
                let next = dom.children(parent).iter().position(|&c| c == at).map_or(usize::MAX, |i| i.saturating_add(1));
                dom.children(parent).get(next).copied()
            } else {
                Some(at)
            };
            dom.insert_before(parent, script, before);
        }
    }
}

/// Makes a URL authored relative to a sub-composition file relative to the project; URLs that only exist
/// from the project root (upstream accepts both) stay as they are.
fn rebase(url: &str, prefix: &str, base: Option<&Path>) -> String {
    let url = url.trim();
    if prefix.is_empty() || url.is_empty() || has_scheme(url) {
        return url.to_string();
    }
    let joined = format!("{prefix}{url}");
    if assets::resolve_src(&joined, base).is_err() && assets::resolve_src(url, base).is_ok() {
        return url.to_string();
    }
    joined
}

fn rewrite_css_urls(css: &str, prefix: &str, base: Option<&Path>) -> String {
    let (mut out, mut rest) = (String::with_capacity(css.len()), css);
    while !prefix.is_empty() && let Some((head, tail)) = rest.split_once("url(") {
        let Some((arg, after)) = tail.split_once(')') else { break };
        let url = arg.trim().trim_matches(['"', '\'']);
        out.push_str(head);
        out.push_str(&format!("url(\"{}\")", rebase(url, prefix, base)));
        rest = after;
    }
    out.push_str(rest);
    out
}

fn is_inside(dom: &Dom, mut n: NodeId, ancestor: NodeId) -> bool {
    while n != ancestor {
        let Some(p) = dom.parent(n) else { return false };
        n = p;
    }
    true
}

// ---- cascade + layout ----

/// Cascade and layout of one DOM state. `dom` includes materialised pseudo-elements; ids of the
/// source DOM stay valid in it.
struct Solved {
    dom: Dom,
    sheets: Vec<Stylesheet>,
    styles: StyleMap,
    layout: LayoutTree,
}

struct Styler {
    root: NodeId,
    root_vars: BTreeMap<String, String>,
    viewport: (f64, f64),
    base_dir: Option<PathBuf>,
    io: rattlefx_engine::io_policy::IoPolicy,
    media_cache: Option<crate::frame_stream::MediaCache>,
    naturals: RefCell<HashMap<String, Option<(f64, f64)>>>,
    cache: RefCell<Option<(u64, Rc<Solved>)>>,
}

fn dom_hash(dom: &Dom) -> u64 {
    let mut h = DefaultHasher::new();
    for node in &dom.nodes {
        node.parent.hash(&mut h);
        node.children.hash(&mut h);
        match &node.kind {
            NodeKind::Element(e) => {
                e.tag.hash(&mut h);
                for a in &e.attrs {
                    a.name.hash(&mut h);
                    a.value.hash(&mut h);
                }
            }
            NodeKind::Text(t) => t.hash(&mut h),
            _ => {}
        }
    }
    h.finish()
}

impl Styler {
    fn solve(&self, dom: &Dom) -> Rc<Solved> {
        let key = dom_hash(dom);
        if let Some((k, s)) = &*self.cache.borrow()
            && *k == key
        {
            return Rc::clone(s);
        }
        let mut dom = dom.clone();
        let sheets = collect_stylesheets(&dom, self.viewport);
        for sheet in &sheets {
            if !sheet.font_faces.is_empty() {
                crate::media::resvg_render::register_stylesheet_font_faces(
                    &sheet.font_faces,
                    self.base_dir.as_deref(),
                );
            }
        }
        materialize_pseudo_elements(&mut dom, &sheets);
        let styles = cascade(&dom, &sheets, &self.root_vars, self.viewport);
        let layout = layout(&dom, &styles, self.root, self.viewport, &|n| self.natural(&dom, n));
        let solved = Rc::new(Solved { dom, sheets, styles, layout });
        *self.cache.borrow_mut() = Some((key, Rc::clone(&solved)));
        solved
    }

    fn solve_with_text_hints(&self, dom: &Dom, text_hints: &HashMap<NodeId, String>) -> Rc<Solved> {
        if text_hints.is_empty() {
            return self.solve(dom);
        }
        let mut dom = dom.clone();
        let sheets = collect_stylesheets(&dom, self.viewport);
        materialize_pseudo_elements(&mut dom, &sheets);
        let styles = cascade(&dom, &sheets, &self.root_vars, self.viewport);
        let mut layout_dom = dom.clone();
        for (&n, text) in text_hints {
            layout_dom.set_text_content(n, text);
        }
        let mut layout = layout(&layout_dom, &styles, self.root, self.viewport, &|n| self.natural(&layout_dom, n));
        for &n in text_hints.keys() {
            if let Some(Some(b)) = layout.boxes.get_mut(n) {
                for line in &mut b.lines {
                    line.text.clear();
                }
            }
        }
        Rc::new(Solved { dom, sheets, styles, layout })
    }

    fn natural(&self, dom: &Dom, n: NodeId) -> Option<(f64, f64)> {
        let attr_size = || num_attr(dom, n, "width").zip(num_attr(dom, n, "height"));
        match dom.tag(n) {
            "svg" => {
                let view = dom.attr(n, "viewBox").and_then(|v| {
                    let p: Vec<f64> = v.split([' ', ',']).filter_map(|s| s.trim().parse().ok()).collect();
                    p.get(2).copied().zip(p.get(3).copied()).filter(|(w, h)| *w > 0.0 && *h > 0.0)
                });
                let px = |a: &str| num_attr(dom, n, a).filter(|_| !dom.attr(n, a).is_some_and(|v| v.contains('%')));
                match (px("width"), px("height"), view) {
                    (Some(w), Some(h), _) => Some((w, h)),
                    (Some(w), None, Some((vw, vh))) => Some((w, w * vh / vw)),
                    (None, Some(h), Some((vw, vh))) => Some((h * vw / vh, h)),
                    (_, _, view) => view.or(Some((300.0, 150.0))),
                }
            }
            "canvas" => attr_size().or(Some((300.0, 150.0))),
            "img" | "video" => {
                let from_file = media_src(dom, n).and_then(|src| {
                    if let Some(hit) = self.naturals.borrow().get(&src) {
                        return *hit;
                    }
                    let allowed = !self.io.is_confined()
                        || src.trim().split_once(':').is_some_and(|(sc, _)| sc.eq_ignore_ascii_case("data"))
                        || assets::resolve_src(&src, self.base_dir.as_deref())
                            .ok()
                            .is_some_and(|p| self.io.check_read(&p).is_ok());
                    let size = if allowed {
                        self.media_cache
                            .as_ref()
                            .and_then(|c| c.natural_size(&src, self.base_dir.as_deref()))
                            .or_else(|| assets::natural_size(&src, self.base_dir.as_deref()))
                    } else {
                        None
                    };
                    self.naturals.borrow_mut().insert(src, size);
                    size
                });
                from_file.or_else(attr_size).or_else(|| (dom.tag(n) == "video").then_some((300.0, 150.0)))
            }
            _ => None,
        }
    }
}

fn canvas_size(dom: &Dom, root: NodeId, root_vars: &BTreeMap<String, String>) -> (u32, u32) {
    let int = |v: f64| (v >= 1.0).then(|| v.round().min(16384.0) as u32);
    let attr = |a| num_attr(dom, root, a).and_then(int);
    let (w, h) = (attr("data-width"), attr("data-height"));
    if let (Some(w), Some(h)) = (w, h) {
        return (w, h);
    }
    let html = dom.descendants(0).into_iter().find(|&n| dom.tag(n) == "html");
    let preset = [Some(root), html]
        .into_iter()
        .flatten()
        .find_map(|n| dom.attr(n, "data-resolution").and_then(dims::resolve_resolution));
    let css = || {
        let viewport = (f64::from(DEFAULT_SIZE.0), f64::from(DEFAULT_SIZE.1));
        let styles = cascade(dom, &collect_stylesheets(dom, viewport), root_vars, viewport);
        let px = |d: Dim| match d {
            Dim::Len(l) if l.pct == 0.0 => int(l.px),
            _ => None,
        };
        [Some(root), dom.body()].into_iter().flatten().find_map(|n| {
            let s = styles.get(n)?;
            px(s.width).zip(px(s.height))
        })
    };
    let (dw, dh) = preset.or_else(css).unwrap_or(DEFAULT_SIZE);
    (w.unwrap_or(dw), h.unwrap_or(dh))
}

/// Used `left` / `top` in px relative to the containing block (rest value for animation).
fn inset_px(s: &Solved, n: NodeId, vertical: bool) -> Option<f64> {
    let style = s.styles.get(n)?;
    let side = if vertical { 0 } else { 3 };
    if !matches!(style.position, Position::Absolute | Position::Fixed) {
        return Some(match style.inset.get(side) {
            Some(Dim::Len(l)) => l.px,
            _ => 0.0,
        });
    }
    let pick = |r: &HfRect| if vertical { r.y } else { r.x };
    let own = pick(&s.layout.get(n)?.rect);
    let mut cb = s.dom.parent(n);
    while let Some(p) = cb {
        let positioned = s.styles.get(p).is_some_and(|c| c.position != Position::Static);
        if positioned && s.layout.get(p).is_some() {
            break;
        }
        cb = s.dom.parent(p);
    }
    let origin = cb.map_or(0.0, |p| {
        let border = s.styles.get(p).and_then(|c| c.border_width.get(side).copied()).unwrap_or(0.0);
        s.layout.get(p).map_or(0.0, |b| pick(&b.rect)) + border
    });
    let margin = match style.margin.get(side) {
        Some(Dim::Len(l)) => l.px,
        _ => 0.0,
    };
    Some(own - origin - margin)
}

fn kebab(name: &str) -> String {
    if name.starts_with("--") {
        return name.to_string();
    }
    let mut out = String::with_capacity(name.len() + 4);
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn computed_value(s: &Solved, n: NodeId, name: &str) -> Option<String> {
    let style = s.styles.get(n)?;
    let t = &style.transform;
    let number = match name {
        "x" => Some(t.x),
        "y" => Some(t.y),
        "z" => Some(t.z),
        "xPercent" => Some(t.x_percent),
        "yPercent" => Some(t.y_percent),
        "scaleX" => Some(t.scale_x),
        "scaleY" => Some(t.scale_y),
        "rotation" => Some(t.rotation),
        "rotationX" => Some(t.rotation_x),
        "rotationY" => Some(t.rotation_y),
        "skewX" => Some(t.skew_x),
        "skewY" => Some(t.skew_y),
        "opacity" => Some(style.opacity),
        "visible" => Some(f64::from(u8::from(style.visible))),
        _ => None,
    };
    if let Some(v) = number {
        return Some(v.to_string());
    }
    let prop = kebab(name);
    let px = |v: f64| Some(format!("{v}px"));
    let boxed = s.layout.get(n);
    match prop.as_str() {
        "width" if boxed.is_some() => px(boxed.map_or(0.0, |b| if style.border_box { b.rect.width } else { b.content.width })),
        "height" if boxed.is_some() => px(boxed.map_or(0.0, |b| if style.border_box { b.rect.height } else { b.content.height })),
        "left" => inset_px(s, n, false).and_then(px),
        "top" => inset_px(s, n, true).and_then(px),
        "font-size" => px(style.font_size),
        "letter-spacing" => px(style.letter_spacing),
        "line-height" => px(style.line_height),
        "color" => Some(crate::css::color::format_color(style.color)),
        "background-color" => Some(crate::css::color::format_color(style.background_color)),
        "font-weight" => Some(style.font_weight.to_string()),
        "font-family" => Some(style.font_family.clone()),
        "display" if style.display == Display::None => Some("none".into()),
        "border-radius" => style.raw.get(&prop).cloned().or_else(|| px(0.0)),
        _ => style.raw.get(&prop).cloned(),
    }
}

fn script_env(styler: &Rc<Styler>, dom: &Dom, fps: f64, duration: f64, vars: BTreeMap<String, Value>) -> ScriptEnv {
    // Clip starts do not depend on natural media lengths unless referenced; those references are
    // resolved again, exactly, after the scripts ran.
    let (clips, _) = resolve_timings(dom, styler.root, &|_| None);
    let mut offsets: HashMap<String, f64> = HashMap::new();
    for c in &clips {
        if let Some(id) = dom.attr(c.node, "data-composition-id") {
            offsets.entry(id.to_string()).or_insert(c.start);
        }
    }
    if let Some(id) = dom.attr(styler.root, "data-composition-id") {
        offsets.insert(id.to_string(), 0.0);
    }
    let (for_style, for_rect) = (Rc::clone(styler), Rc::clone(styler));
    ScriptEnv {
        viewport: styler.viewport,
        fps,
        duration,
        variables: vars,
        computed: Rc::new(move |dom, n, p| computed_value(&for_style.solve(dom), n, p)),
        rect: Rc::new(move |dom, n| for_rect.solve(dom).layout.get(n).map(|b| b.rect.clone())),
        timeline_offset: Rc::new(move |id| offsets.get(id).copied().unwrap_or(0.0)),
    }
}

/// `display: none` boxes that an animation shows need a layout box; their visibility moves into a
/// `visible` track.
fn reveal_animated_display(dom: &mut Dom, styler: &Styler, tracks: &mut TrackMap) {
    let shown: Vec<NodeId> = tracks.keys().filter(|(_, p)| p == "display").map(|(n, _)| *n).collect();
    let solved = styler.solve(dom);
    for n in shown {
        let Some(mut keys) = tracks.remove(&(n, "display".to_string())) else { continue };
        let mode = keys.iter().filter_map(|k| k.value.as_str()).find(|v| *v != "none").unwrap_or("block").to_string();
        for k in &mut keys {
            k.value = Value::from(u8::from(k.value.as_str() != Some("none")));
            k.easing = "hold".into();
        }
        let hidden = solved.styles.get(n).is_some_and(|s| s.display == Display::None);
        if let Some(first) = keys.first().filter(|k| hidden && k.time > 0.0).cloned() {
            keys.insert(0, HfKeyframeSpec { time: 0.0, value: Value::from(0), ..first });
        }
        for k in &mut keys {
            k.property = "visible".into();
        }
        tracks.entry((n, "visible".to_string())).or_insert(keys);
        if hidden {
            let style = dom.attr(n, "style").unwrap_or("").to_string();
            dom.set_attr(n, "style", &format!("{style};display:{mode} !important"));
        }
    }
}

/// Elements that start empty at `t = 0` but receive text from an animated `"text"` track need
/// intrinsic measurement text during layout so flex/block siblings reserve non-overlapping boxes
/// while keeping their `t = 0` rendered text empty.
fn animated_text_hints(dom: &Dom, tracks: &mut TrackMap) -> HashMap<NodeId, String> {
    let mut hints = HashMap::new();
    for ((n, prop), keys) in tracks.iter_mut() {
        if prop != "text"
            || !dom.is_element(*n)
            || !dom.child_elements(*n).is_empty()
            || !dom.text_content(*n).trim().is_empty()
        {
            continue;
        }
        let longest = keys
            .iter()
            .filter_map(|k| match &k.value {
                Value::String(s) => Some(s.clone()),
                Value::Null => None,
                other => Some(other.to_string()),
            })
            .filter(|s| !s.trim().is_empty())
            .max_by_key(|s| s.len());
        let Some(longest) = longest else {
            continue;
        };
        if let Some(first) = keys.first().filter(|k| k.time > 0.0).cloned() {
            keys.insert(
                0,
                HfKeyframeSpec {
                    time: 0.0,
                    value: Value::String(String::new()),
                    easing: "hold".into(),
                    ..first
                },
            );
        }
        hints.insert(*n, longest);
    }
    hints
}


/// Auto-scales text with `data-fit="<max>"` (shrinking parent/own `font-size` when measured width exceeds `max`)
/// and horizontally stretches elements with `data-fill="<width>"` (`scaleX(fill / w)` from `left center`).
fn apply_data_fit_and_fill(dom: &mut Dom, root: NodeId, solved: &Solved) -> bool {
    let mut mutated = false;
    let nodes: Vec<NodeId> = std::iter::once(root).chain(dom.descendants(root)).collect();
    for n in nodes {
        if !dom.is_element(n) {
            continue;
        }
        if let Some(max_w) = num_attr(dom, n, "data-fit").filter(|v| *v > 0.0)
            && let Some(boxed) = solved.layout.get(n)
            && boxed.rect.width > max_w + 0.5
        {
            let ratio = max_w / boxed.rect.width;
            let parent = dom.parent(n).filter(|&p| p != root && dom.is_element(p) && dom.tag(p) != "body");
            let target = parent.unwrap_or(n);
            if let Some(cur_fs) = solved.styles.get(target).map(|s| s.font_size).filter(|fs| *fs > 0.0) {
                let new_fs = (cur_fs * ratio).max(1.0);
                let prev = dom.attr(target, "style").unwrap_or("").trim_end_matches(';').to_string();
                let next_style = if prev.is_empty() {
                    format!("font-size:{new_fs:.3}px")
                } else {
                    format!("{prev};font-size:{new_fs:.3}px")
                };
                dom.set_attr(target, "style", &next_style);
                if let Some(align) = dom.attr(n, "data-align").map(str::to_string) {
                    let prev_n = dom.attr(n, "style").unwrap_or("").trim_end_matches(';').to_string();
                    dom.set_attr(n, "style", &format!("{prev_n};transform-origin:{align} center"));
                }
                mutated = true;
            }
        }
        if let Some(fill_w) = num_attr(dom, n, "data-fill").filter(|v| *v > 0.0)
            && let Some(boxed) = solved.layout.get(n)
            && boxed.rect.width > 1.0
        {
            let sx = fill_w / boxed.rect.width;
            let prev = dom.attr(n, "style").unwrap_or("").trim_end_matches(';').to_string();
            let next_style = if prev.is_empty() {
                format!("transform-origin:left center;transform:scaleX({sx:.6})")
            } else {
                format!("{prev};transform-origin:left center;transform:scaleX({sx:.6})")
            };
            dom.set_attr(n, "style", &next_style);
            mutated = true;
        }
    }
    mutated
}

// ---- timing + tracks ----

fn nearest_clip<'a>(dom: &Dom, clips: &'a HashMap<NodeId, ClipTiming>, n: NodeId) -> Option<&'a ClipTiming> {
    let mut at = Some(n);
    while let Some(n) = at {
        if let Some(c) = clips.get(&n) {
            return Some(c);
        }
        at = dom.parent(n);
    }
    None
}

fn derived_duration(dom: &Dom, clips: &[ClipTiming], timelines: &[(String, f64)]) -> f64 {
    let clip_end = clips.iter().filter_map(|c| c.duration.map(|d| c.start + d));
    let timeline_end = timelines.iter().map(|(id, d)| {
        let host = clips.iter().find(|c| dom.attr(c.node, "data-composition-id") == Some(id));
        host.map_or(0.0, |c| c.start) + d
    });
    let end = clip_end.chain(timeline_end).filter(|v| v.is_finite()).fold(0.0, f64::max);
    if end > 0.0 { end } else { DEFAULT_DURATION }
}

/// `data-keyframes` replaces whole properties of script / CSS tracks.
fn apply_keyframe_overrides(dom: &Dom, root: NodeId, tracks: &mut TrackMap, diags: &mut Vec<HfDiagnostic>) {
    for n in std::iter::once(root).chain(dom.descendants(root)) {
        let Some(raw) = dom.attr(n, "data-keyframes").filter(|s| !s.trim().is_empty()) else { continue };
        let specs = match serde_json::from_str::<Vec<HfKeyframeSpec>>(raw) {
            Ok(s) => s,
            Err(e) => {
                let message = format!("data-keyframes is not a keyframe list: {e}");
                diags.push(diag(dom, n, DiagnosticSeverity::Error, "keyframes-invalid", "data-keyframes", message));
                continue;
            }
        };
        let mut own: BTreeMap<String, Vec<HfKeyframeSpec>> = BTreeMap::new();
        for k in specs.into_iter().filter(|k| k.time.is_finite()) {
            for property in canonical_property(&k.property) {
                own.entry(property.clone()).or_default().push(HfKeyframeSpec { property, ..k.clone() });
            }
        }
        for (property, mut keys) in own {
            keys.sort_by(|a, b| a.time.total_cmp(&b.time));
            tracks.insert((n, property), keys);
        }
    }
}

// ---- identity ----

/// [`Dom::element_key`] of every element at or below `root`, computed before attributes are added.
fn element_keys(dom: &Dom, root: NodeId) -> HashMap<NodeId, String> {
    std::iter::once(root)
        .chain(dom.descendants(root))
        .filter(|&n| dom.is_element(n))
        .map(|n| (n, dom.element_key(n)))
        .collect()
}

/// FNV-1a over UTF-16 code units, as upstream hashes JS strings.
fn hf_hash(key: &str) -> String {
    let mut h = key.encode_utf16().fold(0x811c_9dc5_u32, |h, u| (h ^ u32::from(u)).wrapping_mul(0x0100_0193));
    let mut id = [b'0'; 4];
    for d in id.iter_mut().rev() {
        *d = b"0123456789abcdefghijklmnopqrstuvwxyz".get((h % 36) as usize).copied().unwrap_or(b'0');
        h /= 36;
    }
    format!("hf-{}", String::from_utf8_lossy(&id))
}

fn direct_text(dom: &Dom, n: NodeId) -> String {
    let texts = dom.children(n).iter().filter_map(|&c| match dom.nodes.get(c).map(|n| &n.kind) {
        Some(NodeKind::Text(t)) => Some(t.as_str()),
        _ => None,
    });
    texts.collect()
}

/// Content-hash ids of `hfIdAssignment.ts`; authored `data-hf-id`s are kept and reserved.
fn mint_hf_ids(dom: &Dom) -> HashMap<NodeId, String> {
    let body = dom.body().unwrap_or(0);
    let nodes: Vec<NodeId> = dom.descendants(body).into_iter().filter(|&n| dom.is_element(n)).collect();
    let pinned = |n: NodeId| dom.attr(n, "data-hf-id").filter(|v| !v.is_empty());
    let mut used: HashSet<String> = nodes.iter().filter_map(|&n| pinned(n)).map(str::to_string).collect();
    let mut twins: HashMap<String, usize> = HashMap::new();
    let mut out = HashMap::new();
    for n in nodes {
        if let Some(id) = pinned(n) {
            out.insert(n, id.to_string());
            continue;
        }
        let Some(e) = dom.element(n) else { continue };
        if matches!(e.tag.as_str(), "script" | "style" | "template" | "meta" | "link" | "noscript" | "base") {
            continue;
        }
        let mut parts: Vec<String> = e
            .attrs
            .iter()
            .map(|a| (a.name.to_ascii_lowercase(), &a.value))
            .filter(|(name, _)| !name.starts_with("data-hf-"))
            .map(|(name, value)| format!("{name}\0{value}"))
            .collect();
        parts.sort();
        let key = format!("{}|{}|{}", e.tag, parts.join("\u{1}"), direct_text(dom, n).trim());
        let dup = twins.entry(key.clone()).or_insert(0);
        let id = loop {
            let id = match *dup {
                0 => hf_hash(&key),
                d if d > 10_000 => format!("hf-{n}-{d}"),
                d => hf_hash(&format!("{key}#{d}")),
            };
            if used.insert(id.clone()) {
                break id;
            }
            *dup += 1;
        };
        out.insert(n, id);
    }
    out
}

/// Marks addressable elements inside `<svg>`s with `data-hf-key`; returns them.
fn tag_svg_inner(
    dom: &mut Dom,
    root: NodeId,
    keys: &HashMap<NodeId, String>,
    animated: &HashSet<NodeId>,
) -> HashSet<NodeId> {
    const RESOURCES: &str = "defs, clippath, mask, pattern, lineargradient, radialgradient, filter, symbol, marker";
    let mut out = HashSet::new();
    for n in dom.descendants(root) {
        if !dom.is_element(n) || !dom.parent(n).is_some_and(|p| dom.closest(p, "svg").is_some()) {
            continue;
        }
        let resource = RESOURCES.split(", ").any(|t| dom.closest(n, t).is_some());
        let addressable = dom.attr(n, "id").is_some_and(|v| !v.is_empty()) && !resource;
        if (addressable || animated.contains(&n))
            && let Some(key) = keys.get(&n)
        {
            dom.set_attr(n, "data-hf-key", key);
            out.insert(n);
        }
    }
    out
}

// ---- emission ----

fn media_src(dom: &Dom, n: NodeId) -> Option<String> {
    let own = ["src", "data-lottie-src", "data-aep-src"].iter().find_map(|a| dom.attr(n, a).filter(|s| !s.trim().is_empty()));
    own.or_else(|| {
        dom.child_elements(n).into_iter().filter(|&c| dom.tag(c) == "source").find_map(|c| dom.attr(c, "src"))
    })
    .map(|s| s.trim().to_string())
}

fn element_kind(dom: &Dom, n: NodeId, src: Option<&str>, has_text: bool) -> HfElementKind {
    let path = src.unwrap_or("").split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
    match dom.tag(n) {
        "rfx-camera" => return HfElementKind::Camera,
        "rfx-light" => return HfElementKind::Light,
        "rfx-adjustment" => return HfElementKind::Adjustment,
        "rfx-null" => return HfElementKind::Null,
        "audio" => return HfElementKind::Audio,
        "video" => return HfElementKind::Video,
        "svg" => return HfElementKind::Svg,
        _ => {}
    }
    if flag_attr(dom, n, "data-adjustment") == Some(true) {
        HfElementKind::Adjustment
    } else if dom.has_attr(n, "data-aep-src") {
        HfElementKind::Composition
    } else if dom.has_attr(n, "data-lottie-src") || path.ends_with(".json") || path.ends_with(".lottie") {
        HfElementKind::Lottie
    } else if dom.tag(n) == "img" {
        HfElementKind::Image
    } else if dom.attr(n, "data-type") == Some("composition") || dom.has_attr(n, "data-composition-id") {
        HfElementKind::Composition
    } else if has_text {
        HfElementKind::Text
    } else {
        HfElementKind::Shape
    }
}

fn css_background(style: &ComputedStyle) -> Option<String> {
    let get = |p: &str| style.raw.get(p).map(|s| s.trim()).filter(|s| !matches!(*s, "" | "none" | "transparent" | "initial"));
    if let Some(shorthand) = get("background") {
        return Some(shorthand.to_string());
    }
    let color = get("background-color");
    let Some(image) = get("background-image").filter(|i| *i != "none") else { return color.map(str::to_string) };
    let mut out = image.to_string();
    if crate::css::values::split_top_level(image, ',').len() == 1 {
        if let Some(size) = get("background-size") {
            out = format!("{out} {} / {size}", get("background-position").unwrap_or("0% 0%"));
        }
        if let Some(repeat) = get("background-repeat") {
            out = format!("{out} {repeat}");
        }
    }
    Some(color.map_or_else(|| out.clone(), |c| format!("{out} {c}")))
}

/// The canvas paints the root's background, else what the page behind it shows.
fn document_background(dom: &Dom, root: NodeId, styles: &StyleMap) -> String {
    let mut at = Some(root);
    while let Some(n) = at {
        if let Some(bg) = styles.get(n).and_then(css_background) {
            return bg;
        }
        at = dom.parent(n);
    }
    "#000000".to_string()
}

fn element_style(dom: &Dom, s: &Solved, n: NodeId, style: &ComputedStyle, tracks: &[HfKeyframeSpec]) -> HfElementStyle {
    let mut css_raw = style.raw.clone();
    css_raw.insert("font-size".into(), format!("{}px", style.font_size));
    for (name, vertical) in [("left", false), ("top", true)] {
        if tracks.iter().any(|k| k.property == name)
            && let Some(v) = inset_px(s, n, vertical)
        {
            css_raw.insert(name.into(), format!("{v}px"));
        }
    }
    let radius = style.border_radius.first().map_or(0.0, |r| {
        r.resolve(s.layout.get(n).map_or(0.0, |b| b.rect.width))
    });
    let align = match style.text_align {
        TextAlignCss::Left => "left",
        TextAlignCss::Center => "center",
        TextAlignCss::Right => "right",
        TextAlignCss::Justify => "justify",
    };
    HfElementStyle {
        background: css_background(style),
        color: Some(crate::css::color::format_color(style.color)),
        font_family: Some(style.font_family.clone()).filter(|f| !f.is_empty()),
        font_size: Some(style.font_size),
        font_weight: Some(style.font_weight),
        text_align: Some(align.to_string()),
        border_radius: Some(radius),
        opacity: Some(style.opacity),
        rotation: Some(style.transform.rotation),
        scale_x: Some(style.transform.scale_x),
        scale_y: Some(style.transform.scale_y),
        blend_mode: dom
            .attr(n, "data-blend-mode")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| Some(style.mix_blend_mode.clone()).filter(|m| !matches!(m.as_str(), "" | "normal"))),
        css_raw,
    }
}

struct Emitter<'a> {
    dom: &'a Dom,
    state: &'a Solved,
    tracks: &'a TrackMap,
    clips: &'a HashMap<NodeId, ClipTiming>,
    keys: &'a HashMap<NodeId, String>,
    hf_ids: &'a HashMap<NodeId, String>,
    svg_inner: &'a HashSet<NodeId>,
    duration: f64,
    elements: Vec<HfElement>,
    diagnostics: Vec<HfDiagnostic>,
}

/// What a node passes down: the nearest emitted ancestor, the inherited window, and the enclosing svg.
#[derive(Clone)]
struct Inherited {
    parent: Option<String>,
    window: (f64, f64),
    svg_rect: Option<HfRect>,
}

impl Emitter<'_> {
    fn walk(&mut self, root: NodeId) {
        let top = Inherited { parent: None, window: (0.0, self.duration), svg_rect: None };
        let mut stack: Vec<(NodeId, Inherited)> = self.dom.children(root).iter().rev().map(|&c| (c, top.clone())).collect();
        while let Some((n, inherited)) = stack.pop() {
            let tag = self.dom.tag(n);
            if is_skipped_tag(tag) {
                continue;
            }
            let mut down = inherited;
            if let Some(clip) = self.clips.get(&n) {
                let end = clip.duration.map_or(down.window.1, |d| clip.start + d);
                down.window = (clip.start, end.min(self.duration).max(clip.start));
            }
            let in_svg = down.svg_rect.is_some();
            // Sound and scene objects have no CSS box of their own to hide.
            let boxless = tag == "audio" || tag.starts_with("rfx-");
            let rendered = if in_svg { self.svg_inner.contains(&n) } else { self.state.layout.get(n).is_some() || boxless };
            if rendered {
                let e = self.element(n, &down);
                down.parent = Some(e.id.clone());
                self.elements.push(e);
            } else if !in_svg && self.state.styles.get(n).is_some_and(|s| s.display == Display::None) {
                // Sound plays even inside hidden wrappers.
                if !self.dom.descendants(n).iter().any(|&d| self.dom.tag(d) == "audio") {
                    continue;
                }
            }
            if tag == "svg" && !in_svg {
                down.svg_rect = Some(self.state.layout.get(n).map(|b| b.rect.clone()).unwrap_or_default());
            }
            stack.extend(self.dom.children(n).iter().rev().map(|&c| (c, down.clone())));
        }
    }

    fn warn(&mut self, n: NodeId, code: &str, attribute: &str, message: String) {
        self.diagnostics.push(diag(self.dom, n, DiagnosticSeverity::Warning, code, attribute, message));
    }

    fn effects(&mut self, n: NodeId) -> Vec<HfEffectSpec> {
        let dom = self.dom;
        let mut out = Vec::new();
        if let Some(fx) = dom.attr(n, "data-fx") {
            let (list, warnings) = effects::parse_fx_shorthand(fx);
            out.extend(list);
            for w in warnings {
                self.warn(n, "unknown-effect", "data-fx", w);
            }
        }
        if let Some(json) = dom.attr(n, "data-effect").filter(|s| !s.trim().is_empty()) {
            match effects::parse_effect_json(json) {
                Ok((list, warnings)) => {
                    out.extend(list);
                    for w in warnings {
                        self.warn(n, "unknown-effect", "data-effect", w);
                    }
                }
                Err(e) => self.warn(n, "effect-invalid", "data-effect", e),
            }
        }
        out
    }

    fn element(&mut self, n: NodeId, at: &Inherited) -> HfElement {
        let (dom, state) = (self.dom, self.state);
        let attr = |a: &str| dom.attr(n, a).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let num = |a: &str| num_attr(dom, n, a);
        let default_style = ComputedStyle::default();
        let style = state.styles.get(n).unwrap_or(&default_style);
        let boxed = state.layout.get(n);
        let keyframes: Vec<HfKeyframeSpec> = self
            .tracks
            .range((n, String::new())..(n + 1, String::new()))
            .flat_map(|((_, p), keys)| keys.iter().map(|k| HfKeyframeSpec { property: p.clone(), ..k.clone() }))
            .collect();
        let lines: Vec<HfTextLine> = boxed
            .into_iter()
            .flat_map(|b| &b.lines)
            .map(|l| HfTextLine { text: l.text.clone(), x: l.x, baseline: l.baseline, width: l.width })
            .collect();
        let own_text = direct_text(dom, n).split_whitespace().collect::<Vec<_>>().join(" ");
        let src = media_src(dom, n);
        let kind = if at.svg_rect.is_some() {
            HfElementKind::Shape
        } else {
            element_kind(dom, n, src.as_deref(), !lines.is_empty())
        };
        let vfx_effects = self.effects(n);
        let layer_styles = match attr("data-layer-style").map(|s| styles::parse_layer_styles(&s)) {
            Some(Ok(v)) => v,
            Some(Err(e)) => {
                self.warn(n, "layer-style-invalid", "data-layer-style", e);
                Vec::new()
            }
            None => Vec::new(),
        };
        let t = &style.transform;
        let rot_xyz = [
            num("data-rot-x").unwrap_or(t.rotation_x),
            num("data-rot-y").unwrap_or(t.rotation_y),
            num("data-rot-z").unwrap_or(0.0),
        ];
        let pos_z = num("data-pos-z").unwrap_or(t.z);
        let tilted = [t.z, t.rotation_x, t.rotation_y].iter().any(|v| *v != 0.0)
            || ["data-pos-z", "data-rot-x", "data-rot-y"].iter().any(|a| dom.has_attr(n, a))
            || keyframes.iter().any(|k| matches!(k.property.as_str(), "z" | "rotationX" | "rotationY"));
        let clip = self.clips.get(&n);
        let id = self.keys.get(&n).cloned().unwrap_or_else(|| dom.element_key(n));
        let attrs = dom.element(n).into_iter().flat_map(|e| &e.attrs);
        HfElement {
            hf_id: self.hf_ids.get(&n).cloned().unwrap_or_else(|| id.clone()),
            tag: dom.tag(n).to_string(),
            kind,
            name: ["data-name", "data-label", "aria-label", "id"]
                .iter()
                .find_map(|a| attr(a))
                .unwrap_or_else(|| dom.tag(n).to_string()),
            start: at.window.0,
            duration: at.window.1 - at.window.0,
            track_index: clip.map_or(0, |c| c.track_index),
            track_kind: attr("data-track-kind"),
            trim_start: clip.map_or(0.0, |c| c.trim_start),
            playback_rate: clip.map_or(1.0, |c| c.playback_rate),
            volume: clip.map_or(1.0, |c| c.volume),
            rect: boxed.map(|b| b.rect.clone()).or_else(|| at.svg_rect.clone()).unwrap_or_default(),
            style: element_style(dom, state, n, style, &keyframes),
            vfx_effects,
            keyframes,
            expressions: attrs
                .clone()
                .filter_map(|a| Some((a.name.to_ascii_lowercase().strip_prefix("data-expr-")?.to_string(), a.value.clone())))
                .filter(|(_, v)| !v.trim().is_empty())
                .collect(),
            mask_path: attr("data-mask-path").or_else(|| attr("data-mask")),
            mask_mode: attr("data-mask-mode"),
            track_matte: attr("data-track-matte"),
            is_3d: flag_attr(dom, n, "data-3d").unwrap_or(tilted),
            pos_z,
            rot_xyz,
            casts_shadows: flag_attr(dom, n, "data-casts-shadows").unwrap_or(false),
            accepts_shadows: flag_attr(dom, n, "data-accepts-shadows").unwrap_or(true),
            text: Some(own_text).filter(|t| !t.is_empty()),
            src,
            svg_markup: (kind == HfElementKind::Svg).then(|| dom.outer_html(n)),
            html_span: dom.nodes.get(n).and_then(|n| n.span).unwrap_or((0, 0)),
            parent: at.parent.clone(),
            timed: ["data-start", "data-duration", "data-end"].iter().any(|a| dom.has_attr(n, a)),
            lines,
            layer_styles,
            attrs: attrs
                .filter(|a| !matches!(a.name.as_str(), "style" | "data-hf-key"))
                .map(|a| (a.name.clone(), a.value.clone()))
                .collect(),
            id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(html: &str) -> CompositionDocument {
        parse_document(html, None).unwrap()
    }

    fn el<'a>(doc: &'a CompositionDocument, id: &str) -> &'a HfElement {
        doc.elements.iter().find(|e| e.id == id).unwrap_or_else(|| panic!("no element {id}"))
    }

    fn page(body: &str) -> String {
        format!(
            "<html><body><div id=\"stage\" data-composition-id=\"main\" data-width=\"800\" data-height=\"600\" \
             data-duration=\"10\" style=\"position:relative;width:800px;height:600px\">{body}</div></body></html>"
        )
    }

    #[test]
    fn blank_input_is_an_error() {
        assert_eq!(parse_document(" \n", None).unwrap_err().code, "empty-html");
        assert_eq!(parse_document("<style>a{}</style>", None).unwrap_err().code, "empty-html");
    }

    #[test]
    fn rects_lines_and_parents() {
        let html = page(
            "<div id=\"box\" style=\"position:absolute;left:40px;top:50px;width:300px;height:100px\">\
             <span id=\"t\" style=\"font-size:20px\">Hello world</span></div>",
        );
        let doc = parse(&html);
        assert_eq!((doc.width, doc.height, doc.duration), (800, 600, 10.0));
        let b = el(&doc, "box");
        assert_eq!((b.rect.x, b.rect.y, b.rect.width, b.rect.height), (40.0, 50.0, 300.0, 100.0));
        assert_eq!((b.parent.as_deref(), b.kind), (None, HfElementKind::Shape));
        let t = el(&doc, "t");
        assert_eq!((t.parent.as_deref(), t.kind), (Some("box"), HfElementKind::Text));
        assert_eq!(t.lines.first().map(|l| (l.text.as_str(), l.x)), Some(("Hello world", 40.0)));
        assert_eq!(html.get(t.html_span.0..t.html_span.1).map(|s| s.starts_with("<span id=\"t\"")), Some(true));
    }

    #[test]
    fn timing_references_and_inheritance() {
        let doc = parse(&page(
            "<div id=\"a\" data-start=\"1\" data-duration=\"2\"><p id=\"in\">x</p></div>\
             <div id=\"b\" data-start=\"a + 0.5\" data-duration=\"4\" data-track-index=\"3\"></div><div id=\"c\"></div>",
        ));
        let window = |id| (el(&doc, id).start, el(&doc, id).duration, el(&doc, id).timed);
        assert_eq!(window("a"), (1.0, 2.0, true));
        assert_eq!(window("in"), (1.0, 2.0, false));
        assert_eq!(window("b"), (3.5, 4.0, true));
        assert_eq!(window("c"), (0.0, 10.0, false));
        assert_eq!(el(&doc, "b").track_index, 3);
    }

    #[test]
    fn template_sub_composition_is_mounted_scoped_and_offset() {
        let doc = parse(&page(
            "<p id=\"out\" class=\"t\">out</p>\
             <div id=\"host\" data-composition-id=\"card\" data-start=\"2\" data-duration=\"3\" \
             data-variable-values='{\"title\":\"Hi\"}'></div>\
             <template id=\"card-template\"><div data-composition-id=\"card\" \
             data-composition-variables='[{\"id\":\"title\",\"type\":\"string\",\"label\":\"T\",\"default\":\"D\"}]'>\
             <style>.t{opacity:.5}</style><p id=\"in\" class=\"t\" data-var-text=\"title\">x</p></div></template>",
        ));
        let inner = el(&doc, "in");
        assert_eq!((inner.start, inner.duration), (2.0, 3.0));
        assert_eq!(inner.text.as_deref(), Some("Hi"));
        assert_eq!((inner.style.opacity, el(&doc, "out").style.opacity), (Some(0.5), Some(1.0)));
        assert_eq!(el(&doc, "host").kind, HfElementKind::Composition);
        assert!(doc.diagnostics.iter().all(|d| d.severity != DiagnosticSeverity::Error), "{:?}", doc.diagnostics);
    }

    #[test]
    fn external_files_load_and_cycles_stop() {
        let dir = std::env::temp_dir().join(format!("hf-doc-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(
            dir.join("sub/a.html"),
            "<html><body><div data-composition-id=\"a\"><i id=\"leaf\">x</i>\
             <div id=\"again\" data-composition-src=\"a.html\"></div></div></body></html>",
        )
        .unwrap();
        let html = page("<div id=\"h\" data-composition-src=\"sub/a.html\" data-start=\"1\" data-duration=\"2\"></div>");
        let doc = parse_document(&html, Some(&dir)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(el(&doc, "leaf").start, 1.0);
        assert!(doc.diagnostics.iter().any(|d| d.code == "composition-cycle"), "{:?}", doc.diagnostics);
    }

    #[test]
    fn root_template_file_keeps_source_spans() {
        let html = "<template id=\"x-template\"><div data-composition-id=\"x\" data-width=\"100\" data-height=\"50\">\
                    <p id=\"p\">t</p></div></template>";
        let doc = parse(html);
        assert_eq!((doc.composition_id.as_str(), doc.width, doc.height), ("x", 100, 50));
        let span = el(&doc, "p").html_span;
        assert_eq!(html.get(span.0..span.1), Some("<p id=\"p\">t</p>"));
    }

    #[test]
    fn composition_id_on_html_uses_the_inner_scene() {
        let doc = parse(
            "<html data-composition-id=\"x\"><head></head><body><template><div id=\"root\" data-composition-id=\"x\" \
             data-duration=\"4\"><p id=\"p\">t</p></div></template></body></html>",
        );
        assert_eq!((doc.composition_id.as_str(), doc.duration), ("x", 4.0));
        assert_eq!(doc.elements.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["p"]);
    }

    #[test]
    fn repeated_template_hosts_get_distinct_ids_and_offsets() {
        let doc = parse(&page(
            "<div id=\"h1\" data-composition-id=\"c\" data-start=\"0\" data-duration=\"2\"></div>\
             <div id=\"h2\" data-composition-id=\"c\" data-start=\"4\" data-duration=\"2\"></div>\
             <template id=\"c-template\"><b id=\"k\">x</b></template>",
        ));
        let bold: Vec<&HfElement> = doc.elements.iter().filter(|e| e.tag == "b").collect();
        assert_eq!(bold.iter().map(|e| e.start).collect::<Vec<_>>(), [0.0, 4.0]);
        assert_eq!(bold.first().map(|e| e.id.as_str()), Some("k"));
        assert_ne!(bold.first().map(|e| &e.id), bold.last().map(|e| &e.id));
    }

    #[test]
    fn data_keyframes_replace_css_tracks() {
        let doc = parse(&page(
            "<style>@keyframes f{from{opacity:0;transform:translateX(0)}to{opacity:1;transform:translateX(9px)}}\
             #a{animation:f 1s linear}</style>\
             <div id=\"a\" data-keyframes='[{\"property\":\"opacity\",\"time\":3,\"value\":1},\
             {\"property\":\"opacity\",\"time\":2,\"value\":0.2}]'></div>",
        ));
        let keys = &el(&doc, "a").keyframes;
        let opacity: Vec<f64> = keys.iter().filter(|k| k.property == "opacity").map(|k| k.time).collect();
        assert_eq!(opacity, [2.0, 3.0]);
        assert!(keys.iter().any(|k| k.property == "x"), "{keys:?}");
    }

    #[test]
    fn svg_is_one_element_with_keyed_inner_elements() {
        let doc = parse(&page(
            "<svg id=\"s\" width=\"100\" height=\"80\"><defs><path id=\"d\" d=\"M0 0\"/></defs>\
             <g><circle id=\"c\" r=\"5\"/><rect width=\"3\"/></g></svg>",
        ));
        let s = el(&doc, "s");
        assert_eq!((s.kind, s.rect.width, s.rect.height), (HfElementKind::Svg, 100.0, 80.0));
        assert!(s.svg_markup.as_deref().is_some_and(|m| m.contains("data-hf-key=\"c\"")));
        assert_eq!((el(&doc, "c").kind, el(&doc, "c").parent.as_deref()), (HfElementKind::Shape, Some("s")));
        assert_eq!(doc.elements.len(), 2);
    }

    #[test]
    fn vfx_and_3d_attributes() {
        let doc = parse(&page(
            "<div id=\"a\" data-fx=\"glow(radius=24); no-such-fx(1)\" data-effect='[{\"effect_id\":\"gaussian-blur\"}]' \
             data-rot-y=\"30\" data-casts-shadows data-blend-mode=\"screen\" data-expr-opacity=\"time*10\"></div>\
             <rfx-camera id=\"cam\" data-pos-z=\"-900\"></rfx-camera>",
        ));
        let a = el(&doc, "a");
        assert_eq!(a.vfx_effects.len(), 3);
        assert!(a.is_3d && a.casts_shadows && a.accepts_shadows);
        assert_eq!((a.rot_xyz, a.style.blend_mode.as_deref()), ([0.0, 30.0, 0.0], Some("screen")));
        assert_eq!(a.expressions.get("opacity").map(String::as_str), Some("time*10"));
        assert!(doc.diagnostics.iter().any(|d| d.code == "unknown-effect" && d.span.is_some()));
        assert_eq!((el(&doc, "cam").kind, el(&doc, "cam").pos_z), (HfElementKind::Camera, -900.0));
    }

    #[test]
    fn examples_parse_cleanly() {
        let dir = Path::new("/root/hyperrattle/examples/hyperframes");
        for name in ["data-chart", "launch-intro", "lottie-hybrid", "social-vertical", "vfx-3d-showcase"] {
            let Ok(html) = std::fs::read_to_string(dir.join(name).join("index.html")) else { continue };
            let doc = parse_document(&html, Some(&dir.join(name))).unwrap();
            let errors: Vec<_> = doc.diagnostics.iter().filter(|d| d.severity == DiagnosticSeverity::Error).collect();
            assert!(errors.is_empty(), "{name}: {errors:?}");
            eprintln!(
                "{name}: {}x{} {}s, {} elements, {} lines, {} keys, bg {}",
                doc.width,
                doc.height,
                doc.duration,
                doc.elements.len(),
                doc.elements.iter().map(|e| e.lines.len()).sum::<usize>(),
                doc.elements.iter().map(|e| e.keyframes.len()).sum::<usize>(),
                doc.background
            );
            assert!(doc.elements.iter().any(|e| !e.lines.is_empty()), "{name}: no text");
            assert!(doc.elements.iter().any(|e| !e.keyframes.is_empty()), "{name}: no keyframes");
        }
    }

    #[test]
    fn flex_column_animated_text_reserves_intrinsic_height_without_overlap() {
        let html = r#"<!doctype html><html><head><style>
            html, body { margin: 0; }
            #root { width: 1080px; height: 1920px; position: relative; }
            .notes-body { display: flex; flex-direction: column; gap: 28px; padding: 96px 64px 0; }
            .note-title { font-size: 58px; font-weight: 700; line-height: 1.18; color: #fff; }
            .note-line { font-size: 42px; font-weight: 400; line-height: 1.38; color: #e5e5ea; }
        </style></head><body>
            <div id="root" data-composition-id="main" data-width="1080" data-height="1920" data-duration="4" data-fps="30">
                <div id="notes-body" class="notes-body">
                    <div id="note-p-0" class="note-title"></div>
                    <div id="note-p-1" class="note-line"></div>
                </div>
            </div>
            <script>
                const p0 = document.getElementById("note-p-0");
                const p1 = document.getElementById("note-p-1");
                const t0 = "Cook4 HyperRattle Smoke";
                const t1 = "Pure-Rust native rendering";
                const tl = gsap.timeline({ paused: true });
                const st = { f: 0 };
                function paint(f) {
                    p0.textContent = f >= 10 ? t0.slice(0, Math.min(t0.length, f - 9)) : "";
                    p1.textContent = f >= 60 ? t1.slice(0, Math.min(t1.length, f - 59)) : "";
                }
                paint(0);
                tl.to(st, { f: 120, duration: 4, ease: "none", onUpdate() { paint(Math.round(st.f)); } }, 0);
                window.__timelines = { main: tl };
            </script>
        </body></html>"#;
        let doc = parse(html);
        let n0 = el(&doc, "note-p-0");
        let n1 = el(&doc, "note-p-1");
        assert!(n0.rect.height >= 58.0, "expected title intrinsic height >= 58px, got {}", n0.rect.height);
        assert!(n1.rect.height >= 42.0, "expected line intrinsic height >= 42px, got {}", n1.rect.height);
        assert!(
            n1.rect.y >= n0.rect.y + n0.rect.height + 28.0 - 0.5,
            "note-p-1 ({}) must sit below note-p-0 ({} + {} + 28)",
            n1.rect.y,
            n0.rect.y,
            n0.rect.height
        );
        assert_eq!(n0.text, None, "t=0 static text must remain empty");
        assert_eq!(n1.text, None, "t=0 static text must remain empty");
        let first_t0 = n0.keyframes.iter().find(|k| k.property == "text").unwrap();
        assert_eq!(first_t0.time, 0.0);
        assert_eq!(first_t0.value.as_str(), Some(""));
    }
}
