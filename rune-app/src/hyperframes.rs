//! HyperFrames HTML open, save and live sync over `hyperframes_wasm::bridge`.
//!
//! Invariants: `synced_hash` is the hash of the HTML last read from or written to `path`, so our
//! own writes are never reloaded; `baseline` is the HTML plus the project that matched it, so
//! reloads are never written back and saves patch only what changed. The baseline project is kept
//! rather than recompiled, so layer uids are stable. When both sides change, neither is
//! overwritten until the user saves or reopens.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use hyperframes_bridge::{BridgeError, CompositionDocument, DiagnosticSeverity, HfDiagnostic, HfElementKind};
use hyperframes_wasm::bridge::{Assets, Compiled, apply_patch_to_html, compile_document, parse_html, sync::diff_to_patches};
use rattlefx_engine::model::{Comp, Project};
use rune::Tx;

use crate::state::AppState;

/// Seconds between file checks; a local edit is written once unchanged for one interval.
const CHECK_SECS: f64 = 0.5;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HfCommand {
    Open,
    Save,
    SaveAs,
    ToggleLive,
}

impl HfCommand {
    /// Commands offered on this target; live sync needs a file system.
    pub const ALL: &[Self] = if cfg!(target_arch = "wasm32") {
        &[Self::Open, Self::Save, Self::SaveAs]
    } else {
        &[Self::Open, Self::Save, Self::SaveAs, Self::ToggleLive]
    };

    pub const fn label(self) -> &'static str {
        match self {
            Self::Open => "Open HyperFrames HTML…",
            Self::Save => "Save HyperFrames HTML",
            Self::SaveAs => "Save HyperFrames HTML As…",
            Self::ToggleLive => "Toggle HyperFrames Live Sync",
        }
    }

    pub const fn shortcut(self) -> &'static str {
        match self {
            Self::Open => "Ctrl+Shift+O",
            Self::Save => "Ctrl+S",
            Self::SaveAs => "Ctrl+Shift+S",
            Self::ToggleLive => "",
        }
    }
}

type Stamp = (u64, Option<SystemTime>);

/// Outcome of one live-sync check.
#[derive(Debug, PartialEq)]
pub enum Step {
    Idle,
    /// The file changed and there are no local edits: load this HTML.
    Reload(String),
    /// The file was patched; the list names project changes HTML cannot express.
    Wrote(Vec<String>),
    /// Local changes that leave the HTML as it is.
    Unwritten(Vec<String>),
    Conflict,
    Missing,
    /// The project no longer belongs to the file (open undone or project replaced).
    Detached,
    Error(String),
}

/// HTML (`doc.raw_html`) and the project that matched it.
struct Synced {
    project: Project,
    comp_id: u64,
    doc: CompositionDocument,
    /// `(element id, layer uid)`.
    layers: Vec<(String, u64)>,
}

impl Synced {
    /// An empty document for a project that has no HTML yet, so every layer diffs as new.
    fn skeleton(project: &Project) -> Result<Self, String> {
        let comp = project.active_comp().ok_or("no active composition")?;
        let name = comp.name.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
        let html = format!(
            "<!doctype html>\n<html>\n<body>\n<div id=\"stage\" data-composition-id=\"{name}\" data-width=\"{}\" data-height=\"{}\" data-duration=\"{}\">\n</div>\n</body>\n</html>\n",
            comp.width, comp.height, comp.duration
        );
        let doc = parse_html(&html).map_err(|e| e.to_string())?;
        let mut before = project.clone();
        let comp_id = comp.id;
        if let Some(empty) = before.comp_by_id_mut(comp_id) {
            // Settings left at their defaults here are reported by the diff if the user changed them.
            let fps = rattlefx_engine::model::FrameRate::from_f64(doc.fps);
            *empty = Comp::new(comp_id, comp.name.clone(), comp.width, comp.height, fps, comp.duration);
        }
        Ok(Self { project: before, comp_id, doc, layers: Vec::new() })
    }

    /// Patches this HTML so that it describes `project`.
    fn render(&self, project: &Project) -> Result<(Synced, Vec<String>), String> {
        let plan = diff_to_patches(&self.project, project, self.comp_id, &self.doc, &self.layers);
        let mut unsynced = plan.unsynced;
        let others = |p: &Project| p.comps().filter(|c| c.id != self.comp_id).cloned().collect::<Vec<_>>();
        if others(&self.project) != others(project) {
            unsynced.push("Changes to other compositions were not written to HTML".into());
        }
        let mut html = self.doc.raw_html.clone();
        for op in &plan.ops {
            html = apply_patch_to_html(&html, op).map_err(|e| e.to_string())?;
        }
        let doc = parse_html(&html).map_err(|e| e.to_string())?;

        let comp = project.comp_by_id(self.comp_id);
        let layers = comp
            .into_iter()
            .flat_map(|c| &c.layers)
            .filter_map(|layer| {
                let id = match self.layers.iter().find(|(_, uid)| *uid == layer.uid) {
                    Some((id, _)) => id.clone(),
                    // Elements added by this patch are named `layer-<uid>`, plus `x` on collision.
                    None => {
                        let name = format!("layer-{}", layer.uid);
                        doc.elements
                            .iter()
                            .find(|e| {
                                e.id.trim_end_matches('x') == name && self.doc.elements.iter().all(|old| old.id != e.id)
                            })?
                            .id
                            .clone()
                    }
                };
                Some((id, layer.uid))
            })
            .collect();
        Ok((Synced { project: project.clone(), comp_id: self.comp_id, doc, layers }, unsynced))
    }
}

/// Writes through a temporary file and a rename, so readers never see a partial document.
#[cfg(not(target_arch = "wasm32"))]
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;

    // Replace the file a symlink points to, not the link.
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut name = std::ffi::OsString::from(".");
    name.push(target.file_name().ok_or(std::io::ErrorKind::InvalidInput)?);
    name.push(format!(".{}.tmp", std::process::id()));
    let temp = target.with_file_name(name);
    let result = (|| {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        if let Ok(meta) = std::fs::metadata(&target) {
            file.set_permissions(meta.permissions())?;
        }
        file.sync_all()?;
        std::fs::rename(&temp, &target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Saving in the browser is a download; nothing is ever written to a path.
#[cfg(target_arch = "wasm32")]
fn write_atomic(_path: &Path, _text: &str) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Loads the local images `doc` references, relative to `base`. Failures become diagnostics.
fn load_assets(doc: &mut CompositionDocument, base: Option<&Path>) -> Assets {
    let mut assets = Assets::new();
    for element in &doc.elements {
        let Some(src) = element.src.as_deref() else { continue };
        if element.kind != HfElementKind::Image || assets.contains_key(src) {
            continue;
        }
        let loaded = match base {
            _ if src.contains("://") || src.starts_with("data:") => Err("only local files are loaded".to_string()),
            None => Err("no folder to load it from".to_string()),
            Some(base) => std::fs::read(base.join(src))
                .map_err(|e| e.to_string())
                .and_then(|bytes| rattlefx_engine::export::decode_image_bytes(&bytes)),
        };
        match loaded {
            Ok(image) => {
                assets.insert(src.to_string(), image.into());
            }
            Err(e) => doc.diagnostics.push(HfDiagnostic {
                severity: DiagnosticSeverity::Warning,
                code: "asset-not-loaded".into(),
                message: format!("{src}: {e}"),
                element_id: Some(element.id.clone()),
                attribute: Some("src".into()),
                span: None,
            }),
        }
    }
    assets
}

fn compile_html(html: &str, base: Option<&Path>) -> Result<(CompositionDocument, Compiled), BridgeError> {
    let mut doc = parse_html(html)?;
    let assets = load_assets(&mut doc, base);
    let compiled = compile_document(&doc, &assets)?;
    Ok((doc, compiled))
}

/// Status suffix naming what a save could not express in HTML.
fn unsynced_note(unsynced: &[String]) -> String {
    if unsynced.is_empty() {
        return String::new();
    }
    format!(" · {} not written to HTML: {}", unsynced.len(), unsynced.join("; "))
}

#[derive(Default)]
pub struct HfState {
    /// Source file (native only).
    pub path: Option<PathBuf>,
    pub synced_hash: u64,
    pub live: bool,
    pub diagnostics: Vec<HfDiagnostic>,
    baseline: Option<Box<Synced>>,
    /// Project changes the linked HTML still lacks, reported on every save until reload.
    unsynced: Vec<String>,
    /// Project that could not be rendered; not retried until it changes.
    failed: Option<Box<Project>>,
    /// Project that opening replaced; returning to it means the open was undone.
    replaced: Option<Box<Project>>,
    pending: Option<Box<Project>>,
    stamp: Option<Stamp>,
    conflict: bool,
    /// The file on disk failed to compile: never write over it from a later local edit.
    broken: bool,
    missing: bool,
    next_check: f64,
}

fn hash(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

fn stamp(path: &Path) -> std::io::Result<Stamp> {
    let meta = std::fs::metadata(path)?;
    Ok((meta.len(), meta.modified().ok()))
}

impl HfState {
    /// Forgets the linked document; keeps the live preference off until re-enabled.
    pub fn unlink(&mut self) {
        *self = Self::default();
    }

    /// Records that the HTML and project in `synced` now agree (after open, reload or save).
    fn mark_synced(&mut self, synced: Synced) {
        self.synced_hash = hash(&synced.doc.raw_html);
        self.baseline = Some(Box::new(synced));
        self.stamp = self.path.as_deref().and_then(|p| stamp(p).ok());
        self.pending = None;
        self.failed = None;
        self.conflict = false;
        self.broken = false;
        self.missing = false;
    }

    fn detached(&self, project: &Project) -> bool {
        self.replaced.as_deref() == Some(project)
            || self.baseline.as_ref().is_some_and(|b| b.project.name != project.name)
    }

    fn render(&self, project: &Project) -> Result<(Synced, Vec<String>), String> {
        match &self.baseline {
            Some(synced) => synced.render(project),
            None => Synced::skeleton(project)?.render(project),
        }
    }

    /// Adopts a rendered document and returns everything it still lacks.
    fn commit(&mut self, synced: Synced, unsynced: Vec<String>) -> Vec<String> {
        for item in unsynced {
            if !self.unsynced.contains(&item) {
                self.unsynced.push(item);
            }
        }
        self.mark_synced(synced);
        self.unsynced.clone()
    }

    /// Patches the linked HTML to match `project`, writes it to `path` and links it there.
    /// Returns the changes HTML cannot express.
    pub fn save_to(&mut self, path: PathBuf, project: &Project) -> Result<Vec<String>, String> {
        let (synced, unsynced) = self.render(project)?;
        write_atomic(&path, &synced.doc.raw_html).map_err(|e| format!("{}: {e}", path.display()))?;
        self.path = Some(path);
        Ok(self.commit(synced, unsynced))
    }

    /// One live-sync check. Touches the file contents only when its length or mtime moved.
    pub fn check(&mut self, project: &Project) -> Step {
        let Some(path) = self.path.clone() else { return Step::Idle };
        if self.detached(project) {
            self.unlink();
            return Step::Detached;
        }
        let now = match stamp(&path) {
            Ok(s) => s,
            Err(_) if self.missing => return Step::Idle,
            Err(_) => {
                self.missing = true;
                self.stamp = None;
                return Step::Missing;
            }
        };
        self.missing = false;
        let local = self.baseline.as_ref().is_none_or(|b| b.project != *project);
        if self.stamp != Some(now) {
            let text = match std::fs::read_to_string(&path) {
                Ok(t) => t,
                Err(e) => {
                    self.stamp = Some(now);
                    return Step::Error(format!("{}: {e}", path.display()));
                }
            };
            // Editors truncate before rewriting; wait for the content.
            if text.is_empty() {
                return Step::Idle;
            }
            self.stamp = Some(now);
            if hash(&text) != self.synced_hash {
                if local || self.conflict {
                    self.conflict = true;
                    return Step::Conflict;
                }
                return Step::Reload(text);
            }
            // Disk is back to the synced content.
            self.conflict = false;
            self.broken = false;
        }
        if local && self.broken && !self.conflict {
            self.conflict = true;
            return Step::Conflict;
        }
        if !local || self.conflict {
            self.pending = None;
            return Step::Idle;
        }
        if self.pending.as_deref() != Some(project) {
            self.pending = Some(Box::new(project.clone()));
            return Step::Idle;
        }
        if self.failed.as_deref() == Some(project) {
            return Step::Idle;
        }
        let (synced, unsynced) = match self.render(project) {
            Ok(out) => out,
            Err(e) => {
                self.failed = Some(Box::new(project.clone()));
                return Step::Error(e);
            }
        };
        if hash(&synced.doc.raw_html) == self.synced_hash {
            let news = !unsynced.is_empty();
            let all = self.commit(synced, unsynced);
            return if news { Step::Unwritten(all) } else { Step::Idle };
        }
        if let Err(e) = write_atomic(&path, &synced.doc.raw_html) {
            self.pending = None;
            return Step::Error(format!("{}: {e}", path.display()));
        }
        Step::Wrote(self.commit(synced, unsynced))
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

impl AppState {
    /// Compiles `html` and swaps it in as one undo step. `reload` keeps the view and link.
    pub fn load_hyperframes(&mut self, html: String, path: Option<PathBuf>, reload: bool) {
        let name = path.as_deref().map_or_else(|| "HTML".to_string(), file_name);
        let (doc, compiled) = match compile_html(&html, path.as_deref().and_then(Path::parent)) {
            Ok(out) => out,
            Err(e) => {
                self.hyperframes.broken = reload;
                self.notify(format!("Could not load {name}: {e}"));
                return;
            }
        };
        let Compiled { project, comp_id, layers } = compiled;
        let before = std::mem::replace(&mut self.session.project, project);
        let label = if reload { "Reload HyperFrames HTML" } else { "Open HyperFrames HTML" };
        self.session.history.push_snapshot(label, before.clone());
        self.session.dirty = true;
        if !reload {
            let live = self.hyperframes.live;
            self.hyperframes = HfState { path, live, replaced: Some(Box::new(before)), ..HfState::default() };
            self.session.current_time = 0.0;
            self.session.playing = false;
            self.timeline.open_layers.clear();
            self.viewer.fit = true;
            self.viewer.pan = [0.0, 0.0];
            self.home = false;
            self.dialog = None;
        }
        let diagnostics = doc.diagnostics.clone();
        let elements = doc.elements.len();
        self.hyperframes.unsynced.clear();
        self.hyperframes.mark_synced(Synced { project: self.session.project.clone(), comp_id, doc, layers });

        let comp = self.session.active_comp();
        let layers = comp.map_or(0, |c| c.layers.len());
        let duration = comp.map_or(0.0, |c| c.duration);
        let uids: Vec<u64> = comp.map(|c| c.layers.iter().map(|l| l.uid).collect()).unwrap_or_default();
        self.session.current_time = self.session.current_time.min(duration);
        self.session.selected_layers.retain(|id| uids.contains(id));
        self.session.selected_properties.clear();
        self.mark_dirty();

        for d in &diagnostics {
            self.session.console_log.push(format!("{name}: {:?} [{}] {}", d.severity, d.code, d.message));
        }
        let verb = if reload { "Reloaded" } else { "Opened" };
        let mut msg = if elements == 0 {
            format!("{verb} {name}: no HyperFrames elements found, composition is empty")
        } else {
            format!("{verb} {name}: {layers} layers")
        };
        if let Some(first) = diagnostics.first() {
            msg.push_str(&format!(" · {} diagnostics: {}", diagnostics.len(), first.message));
        }
        self.hyperframes.diagnostics = diagnostics;
        self.notify(msg);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_hyperframes_path(&mut self, path: PathBuf, tx: &mut Tx) {
        match std::fs::read_to_string(&path) {
            Ok(html) => {
                let path = std::path::absolute(&path).unwrap_or(path);
                self.load_hyperframes(html, Some(path), false);
                if self.hyperframes.live {
                    tx.wake_after(Duration::ZERO);
                }
            }
            Err(e) => self.notify(format!("Could not open {}: {e}", path.display())),
        }
    }

    pub fn run_hyperframes(&mut self, command: HfCommand, tx: &mut Tx) {
        self.menus.close();
        // Undone opens and replaced projects must never be saved over the old file.
        if self.hyperframes.detached(&self.session.project) {
            self.hyperframes.unlink();
        }
        match command {
            HfCommand::Open => open(tx),
            HfCommand::Save => save(self, false, tx),
            HfCommand::SaveAs => save(self, true, tx),
            HfCommand::ToggleLive => {
                if cfg!(target_arch = "wasm32") || self.hyperframes.path.is_none() {
                    self.notify("Live Sync needs an opened or saved HyperFrames HTML file");
                    return;
                }
                self.hyperframes.live = !self.hyperframes.live;
                self.hyperframes.next_check = 0.0;
                if self.hyperframes.live {
                    tx.wake_after(Duration::ZERO);
                }
                self.notify(if self.hyperframes.live { "Live Sync: On" } else { "Live Sync: Off" });
            }
        }
    }
}

/// Runs a due live-sync check and schedules the next one. Returns whether the UI changed.
pub fn poll(st: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    #[cfg(target_arch = "wasm32")]
    return web::poll(st, now, tx);

    #[cfg(not(target_arch = "wasm32"))]
    {
        if !st.hyperframes.live {
            return false;
        }
        let mut changed = false;
        if now >= st.hyperframes.next_check {
            st.hyperframes.next_check = now + CHECK_SECS;
            let name = st.hyperframes.path.as_deref().map(file_name).unwrap_or_default();
            changed = true;
            match st.hyperframes.check(&st.session.project) {
                Step::Idle => changed = false,
                Step::Reload(html) => {
                    let path = st.hyperframes.path.clone();
                    st.load_hyperframes(html, path, true);
                }
                Step::Wrote(unsynced) if unsynced.is_empty() => st.status_message = format!("Live Sync: wrote {name}"),
                Step::Wrote(unsynced) => st.notify(format!("Live Sync: wrote {name}{}", unsynced_note(&unsynced))),
                Step::Unwritten(unsynced) => st.notify(format!("Live Sync: {name}{}", unsynced_note(&unsynced))),
                Step::Conflict => st.notify(format!(
                    "Live Sync conflict: {name} and the project both changed. Kept the project; Save overwrites the file, Open takes it"
                )),
                Step::Missing => st.notify(format!("Live Sync: {name} is missing; project kept")),
                Step::Detached => st.notify("Live Sync off: the project no longer comes from the HTML file"),
                Step::Error(e) => st.notify(format!("Live Sync: {e}")),
            }
        }
        if st.hyperframes.live {
            tx.wake_after(Duration::from_secs_f64((st.hyperframes.next_check - now).clamp(0.05, CHECK_SECS)));
        }
        changed
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn options(title: &str) -> rune::FileDialogOptions {
    rune::FileDialogOptions { title: title.into(), ..Default::default() }.filter("HyperFrames HTML", &["html", "htm"])
}

#[cfg(not(target_arch = "wasm32"))]
fn open(tx: &mut Tx) {
    tx.open_file(options("Open HyperFrames HTML"), |st: &mut AppState, result, tx| match result {
        Ok(Some(path)) => st.open_hyperframes_path(path, tx),
        Ok(None) => {}
        Err(e) => st.notify(format!("Open dialog failed: {e}")),
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn save(st: &mut AppState, choose: bool, tx: &mut Tx) {
    fn write(st: &mut AppState, path: PathBuf) {
        let name = file_name(&path);
        match st.hyperframes.save_to(path, &st.session.project) {
            Ok(unsynced) => st.notify(format!("Saved {name}{}", unsynced_note(&unsynced))),
            Err(e) => st.notify(format!("Save failed: {e}")),
        }
    }
    if !choose && let Some(path) = st.hyperframes.path.clone() {
        write(st, path);
        return;
    }
    let mut opts = options("Save HyperFrames HTML");
    opts.file_name = Some(st.hyperframes.path.as_deref().map_or_else(|| format!("{}.html", st.session.project.name), file_name));
    opts.directory = st.hyperframes.path.as_deref().and_then(Path::parent).map(Path::to_path_buf);
    tx.save_file(opts, |st: &mut AppState, result, _| match result {
        Ok(Some(path)) => write(st, path),
        Ok(None) => {}
        Err(e) => st.notify(format!("Save dialog failed: {e}")),
    });
}

#[cfg(target_arch = "wasm32")]
fn open(tx: &mut Tx) {
    web::pick();
    tx.wake_after(web::PICK_POLL);
}

#[cfg(target_arch = "wasm32")]
fn save(st: &mut AppState, _choose: bool, _tx: &mut Tx) {
    let (synced, unsynced) = match st.hyperframes.render(&st.session.project) {
        Ok(out) => out,
        Err(e) => return st.notify(format!("Save failed: {e}")),
    };
    let name = format!("{}.html", st.session.project.name);
    match web::download(&name, &synced.doc.raw_html) {
        Ok(()) => {
            let unsynced = st.hyperframes.commit(synced, unsynced);
            st.notify(format!("Downloaded {name}{}", unsynced_note(&unsynced)));
        }
        Err(_) => st.notify("Save failed: the browser refused the download"),
    }
}

/// Browser file input and Blob download.
#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::RefCell;
    use std::time::Duration;

    use rune::Tx;
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};

    use crate::state::AppState;

    pub const PICK_POLL: Duration = Duration::from_millis(250);

    #[derive(Default)]
    struct Pick {
        waiting: bool,
        result: Option<Result<String, String>>,
    }

    thread_local! {
        static PICK: RefCell<Pick> = RefCell::default();
    }

    fn finish(result: Option<Result<String, String>>) {
        PICK.with(|p| *p.borrow_mut() = Pick { waiting: false, result });
    }

    fn document() -> Result<web_sys::Document, JsValue> {
        web_sys::window().and_then(|w| w.document()).ok_or_else(|| JsValue::from_str("no document"))
    }

    pub fn pick() {
        PICK.with(|p| *p.borrow_mut() = Pick { waiting: true, result: None });
        if show_input().is_err() {
            finish(Some(Err("the browser refused the file picker".into())));
        }
    }

    fn show_input() -> Result<(), JsValue> {
        let input: web_sys::HtmlInputElement = document()?.create_element("input")?.dyn_into()?;
        input.set_type("file");
        input.set_accept(".html,.htm,text/html");
        let source = input.clone();
        let on_change = Closure::once_into_js(move |_: web_sys::Event| {
            let Some(file) = source.files().and_then(|f| f.get(0)) else { return finish(None) };
            let ok = Closure::once_into_js(|text: JsValue| {
                finish(Some(text.as_string().ok_or_else(|| "file is not text".to_string())));
            });
            let err = Closure::once_into_js(|_: JsValue| finish(Some(Err("could not read the file".into()))));
            let promise = file.text();
            // `then` with both handlers; the chained promise is owned by the browser.
            let _ = js_sys::Reflect::get(&promise, &"then".into())
                .and_then(|then| then.dyn_into::<js_sys::Function>())
                .and_then(|then| then.call2(&promise, &ok, &err));
        });
        input.add_event_listener_with_callback("change", on_change.unchecked_ref())?;
        let on_cancel = Closure::once_into_js(|_: web_sys::Event| finish(None));
        input.add_event_listener_with_callback("cancel", on_cancel.unchecked_ref())?;
        input.click();
        Ok(())
    }

    pub fn poll(st: &mut AppState, _now: f64, tx: &mut Tx) -> bool {
        let (waiting, result) = PICK.with(|p| {
            let mut p = p.borrow_mut();
            (p.waiting, p.result.take())
        });
        if waiting {
            tx.wake_after(PICK_POLL);
        }
        match result {
            Some(Ok(html)) => st.load_hyperframes(html, None, false),
            Some(Err(e)) => st.notify(format!("Open failed: {e}")),
            None => return false,
        }
        true
    }

    pub fn download(name: &str, html: &str) -> Result<(), JsValue> {
        let parts = js_sys::Array::of1(&JsValue::from_str(html));
        let blob = web_sys::Blob::new_with_str_sequence(&parts)?;
        let url = web_sys::Url::create_object_url_with_blob(&blob)?;
        let link: web_sys::HtmlAnchorElement = document()?.create_element("a")?.dyn_into()?;
        link.set_href(&url);
        link.set_download(name);
        link.click();
        web_sys::Url::revoke_object_url(&url)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    use rattlefx_engine::model::{FrameRate, Layer};

    const V1: &str = "<div data-composition-id=\"main\" data-width=\"100\" data-height=\"100\" data-duration=\"5\">\n  <!-- keep -->\n  <div id=\"a\" style=\"left:0px;top:0px;width:10px;height:10px\"></div>\n</div>\n";
    const V2: &str = "<div data-composition-id=\"main\" data-width=\"100\" data-height=\"100\" data-duration=\"5\"></div>\n";

    /// Stands in for the compiler: one solid for element `a`.
    fn synced(html: &str) -> Synced {
        let mut project = Project::new("main");
        let comp_id = project.create_comp("main", 100, 100, FrameRate::from_f64(30.0), 5.0);
        let layer = Layer::new_solid(50, "a", 10, 10, [1.0; 4], 5.0);
        project.comp_by_id_mut(comp_id).expect("comp").layers.push(layer);
        let doc = parse_html(html).expect("parse");
        Synced { project, comp_id, doc, layers: vec![("a".into(), 50)] }
    }

    fn layers_mut(p: &mut Project) -> &mut Vec<Layer> {
        let id = p.active_comp().expect("comp").id;
        &mut p.comp_by_id_mut(id).expect("comp").layers
    }

    /// A linked, live document in its own temp directory.
    fn linked(tag: &str) -> (HfState, Project, PathBuf) {
        let dir = std::env::temp_dir().join(format!("rfx-hf-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("comp.html");
        std::fs::write(&path, V1).expect("write");
        let start = synced(V1);
        let project = start.project.clone();
        let mut st = HfState { path: Some(path.clone()), live: true, ..HfState::default() };
        st.mark_synced(start);
        (st, project, path)
    }

    fn edited(project: &Project) -> Project {
        let mut p = project.clone();
        layers_mut(&mut p)[0].name = "renamed".into();
        p
    }

    #[test]
    fn added_layers_keep_their_element_across_saves() {
        let (mut st, mut project, path) = linked("roundtrip");
        layers_mut(&mut project).insert(0, Layer::new_solid(60, "new", 20, 20, [1.0; 4], 5.0));
        st.save_to(path.clone(), &project).expect("save");
        let html = std::fs::read_to_string(&path).expect("read");
        assert!(html.contains("<!-- keep -->") && html.contains("id=\"layer-60\""), "{html}");

        // The second save edits that element instead of adding or losing it.
        layers_mut(&mut project)[0].name = "later".into();
        st.save_to(path.clone(), &project).expect("save");
        let html = std::fs::read_to_string(&path).expect("read");
        assert_eq!(html.matches("id=\"layer-60\"").count(), 1, "{html}");
        assert!(html.contains("data-name=\"later\""), "{html}");

        layers_mut(&mut project).remove(0);
        st.save_to(path.clone(), &project).expect("save");
        assert!(!std::fs::read_to_string(&path).expect("read").contains("layer-60"));
        let dir = path.parent().expect("dir");
        assert_eq!(std::fs::read_dir(dir).expect("dir").count(), 1, "temp file left behind");
    }

    #[test]
    fn unexpressible_changes_stay_reported() {
        let (mut st, mut project, path) = linked("unsynced");
        layers_mut(&mut project)[0].shy = true;
        let first = st.save_to(path.clone(), &project).expect("save");
        assert!(!first.is_empty());
        assert_eq!(st.save_to(path, &project).expect("save"), first);
    }

    #[test]
    fn project_without_html_saves_its_layers() {
        let path = linked("fresh").2;
        let project = synced(V1).project;
        let mut st = HfState::default();
        st.save_to(path.clone(), &project).expect("save");
        let html = std::fs::read_to_string(path).expect("read");
        assert!(html.contains("id=\"layer-50\""), "{html}");
    }

    #[test]
    fn own_writes_and_touches_are_not_reloaded() {
        let (mut st, project, path) = linked("echo");
        st.save_to(path.clone(), &project).expect("save");
        assert_eq!(st.check(&project), Step::Idle);
        // Same content, new stamp.
        st.stamp = None;
        assert_eq!(st.check(&project), Step::Idle);
    }

    #[test]
    fn external_change_reloads_without_writing_back() {
        let (mut st, project, path) = linked("external");
        std::fs::write(&path, V2).expect("write");
        assert_eq!(st.check(&project), Step::Reload(V2.to_string()));
        st.mark_synced(synced(V2));
        assert_eq!(st.check(&project), Step::Idle);
        assert_eq!(std::fs::read_to_string(&path).expect("read"), V2);
    }

    #[test]
    fn conflict_keeps_both_sides_until_saved() {
        let (mut st, project, path) = linked("conflict");
        let local = edited(&project);
        std::fs::write(&path, V2).expect("write");
        assert_eq!(st.check(&local), Step::Conflict);
        assert_eq!(st.check(&local), Step::Idle);
        assert_eq!(st.check(&local), Step::Idle);
        assert_eq!(std::fs::read_to_string(&path).expect("read"), V2);
        st.save_to(path, &local).expect("save");
        assert!(!st.conflict);
    }

    #[test]
    fn missing_file_reports_once_and_is_not_recreated() {
        let (mut st, project, path) = linked("missing");
        std::fs::remove_file(&path).expect("remove");
        let local = edited(&project);
        assert_eq!(st.check(&local), Step::Missing);
        assert_eq!(st.check(&local), Step::Idle);
        assert!(!path.exists());
        std::fs::write(&path, V1).expect("write");
        assert_eq!(st.check(&project), Step::Idle);
    }

    #[test]
    fn local_edits_are_written_once_stable() {
        let (mut st, project, path) = linked("debounce");
        let local = edited(&project);
        assert_eq!(st.check(&local), Step::Idle);
        assert_eq!(st.check(&local), Step::Wrote(Vec::new()));
        assert_eq!(st.check(&local), Step::Idle);
        assert!(std::fs::read_to_string(path).expect("read").contains("data-name=\"renamed\""));
    }

    #[test]
    fn broken_external_file_is_not_overwritten_but_a_fix_reloads() {
        let (mut st, project, path) = linked("broken");
        std::fs::write(&path, V2).expect("write");
        assert_eq!(st.check(&project), Step::Reload(V2.to_string()));
        st.broken = true;
        let fixed = "<html><body>fixed</body></html>";
        std::fs::write(&path, fixed).expect("write");
        assert_eq!(st.check(&project), Step::Reload(fixed.to_string()));
        assert_eq!(st.check(&edited(&project)), Step::Conflict);
        assert_eq!(std::fs::read_to_string(&path).expect("read"), fixed);
    }

    #[test]
    fn undone_open_or_replaced_project_detaches() {
        let (mut st, project, path) = linked("detach");
        let previous = edited(&project);
        st.replaced = Some(Box::new(previous.clone()));
        assert_eq!(st.check(&previous), Step::Detached);
        assert!(st.path.is_none());
        let (mut st, _, _) = linked("detach-name");
        assert_eq!(st.check(&Project::new("other")), Step::Detached);
        assert_eq!(std::fs::read_to_string(path).expect("read"), V1);
    }
}
