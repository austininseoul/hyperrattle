//! GSAP runtime + DOM bindings hosted on the sandboxed JS interpreter.

pub mod dom_host;
pub mod ease;
pub mod timeline;

use std::collections::BTreeMap;
use std::rc::Rc;

use crate::anim::TrackMap;
use crate::api::{DiagnosticSeverity, HfDiagnostic, HfRect};
use crate::dom::{Dom, NodeId};
use crate::js::{Interp, JsError};
use dom_host::DomHost;

pub type ComputedFn = Rc<dyn Fn(&Dom, NodeId, &str) -> Option<String>>;
pub type RectFn = Rc<dyn Fn(&Dom, NodeId) -> Option<HfRect>>;
pub type OffsetFn = Rc<dyn Fn(&str) -> f64>;

/// Read-only environment handed to composition scripts (owned, because interpreter closures are `'static`).
#[derive(Clone)]
pub struct ScriptEnv {
    pub viewport: (f64, f64),
    pub fps: f64,
    /// Composition duration when authored (`0.0` = unknown; use the longest timeline).
    pub duration: f64,
    /// Resolved composition variables, exposed as `window.__hyperframes.getVariables()`.
    pub variables: BTreeMap<String, serde_json::Value>,
    /// Computed style value (canonical or kebab-case property) for the current DOM state.
    pub computed: ComputedFn,
    /// Untransformed border box for the current DOM state.
    pub rect: RectFn,
    /// Absolute start seconds of a composition root (sub-composition timelines are offset by it).
    pub timeline_offset: OffsetFn,
}

#[derive(Clone, Debug, Default)]
pub struct ScriptOutcome {
    pub tracks: TrackMap,
    /// `(window.__timelines key, duration seconds)`.
    pub timelines: Vec<(String, f64)>,
    pub diagnostics: Vec<HfDiagnostic>,
}

fn diagnostic(code: &str, message: String) -> HfDiagnostic {
    let severity = DiagnosticSeverity::Warning;
    HfDiagnostic { severity, code: code.into(), message, element_id: None, attribute: None, span: None }
}

/// Interpreter step budget shared by all scripts and callback sampling of one composition.
const STEP_BUDGET: u64 = 50_000_000;

/// Inline JavaScript blocks in document order.
fn collect_scripts(dom: &Dom) -> Vec<(NodeId, String)> {
    let mut out = Vec::new();
    for n in dom.descendants(0) {
        if dom.tag(n) != "script" || dom.has_attr(n, "src") || dom.closest(n, "template").is_some() {
            continue;
        }
        let ty = dom.attr(n, "type").unwrap_or("").trim().to_ascii_lowercase();
        if matches!(ty.as_str(), "" | "module" | "text/javascript" | "application/javascript" | "text/ecmascript") {
            out.push((n, dom.text_content(n)));
        }
    }
    out
}

/// Drops `import` declarations and `export` prefixes (blank lines keep line numbers intact).
fn strip_modules(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut importing = false;
    for line in src.lines() {
        let t = line.trim_start();
        importing |= t.starts_with("import ") || t.starts_with("import{") || t.starts_with("import\"") || t.starts_with("import'");
        if importing {
            importing = !(t.trim_end().ends_with([';', '"', '\'']));
        } else if let Some(rest) = t.strip_prefix("export default ").or_else(|| t.strip_prefix("export ")) {
            out.push_str(if rest.starts_with('{') { "" } else { rest });
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// Executes every inline classic/module `<script>` in document order, letting scripts mutate `dom`,
/// then lowers the registered timelines to canonical tracks.
pub fn run_scripts(dom: &mut Dom, env: ScriptEnv) -> ScriptOutcome {
    let scripts = collect_scripts(dom);
    if scripts.is_empty() {
        return ScriptOutcome::default();
    }
    let host = DomHost::new(std::mem::replace(dom, Dom { nodes: Vec::new() }), env);
    let mut it = Interp::new(STEP_BUDGET);
    dom_host::install(&mut it, &host);
    let rt = timeline::Runtime::new(host.clone());
    timeline::install(&mut it, &rt);
    if it.global("__timelines").is_nullish() {
        let reg = it.new_object();
        it.set_global("__timelines", reg);
    }
    let report = |n: Option<NodeId>, e: JsError| {
        let mut d = diagnostic("script-error", e.message);
        if let Some(n) = n {
            let dom = host.dom.borrow();
            d.element_id = Some(dom.element_key(n));
            d.span = dom.nodes.get(n).and_then(|x| x.span);
        }
        host.diagnostics.borrow_mut().push(d);
    };
    for (n, src) in scripts {
        let module = host.dom.borrow().attr(n, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("module"));
        let src = if module { strip_modules(&src) } else { src };
        host.current_script.set((!module).then_some(n));
        let ran = it.eval_script(&src);
        host.current_script.set(None);
        if let Err(e) = ran.and_then(|_| it.drain_jobs()) {
            report(Some(n), e);
        }
    }
    for event in ["DOMContentLoaded", "load"] {
        dom_host::fire_event(&mut it, &host, event);
        if let Err(e) = it.drain_jobs() {
            report(None, e);
        }
    }
    let (tracks, timelines) = timeline::lower(&rt, &mut it);
    *dom = host.dom.replace(Dom { nodes: Vec::new() });
    let diagnostics = host.diagnostics.take();
    ScriptOutcome { tracks, timelines, diagnostics }
}
