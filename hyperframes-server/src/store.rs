//! The open HyperFrames project: HTML source of truth, compiled RattleFX session, one undo history.
//!
//! Every edit, whether an [`HtmlPatchOp`], an engine command or a whole new document, goes
//! through [`ProjectStore`], which writes the HTML back to disk before it reports success.

use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use hyperframes_bridge::{
    CompositionDocument, HtmlPatchOp, apply_patch_to_html, compile_to_rattlefx, parse_html, project_to_html,
};
use rattlefx_engine::io_policy::IoPolicy;
use rattlefx_engine::model::Project;
use rattlefx_engine::session::StudioSession;
use serde::Serialize;
use serde_json::Value;

use crate::error::HfError;

const HISTORY_LIMIT: usize = 100;

/// Engine commands that swap the whole project. Run against an HTML project they would replace
/// `index.html` with an unrelated document.
pub const PROJECT_REPLACING_COMMANDS: &[&str] = &[
    "app.openShowcase",
    "file.close",
    "file.closeAll",
    "file.importAep",
    "file.importAepx",
    "file.new",
    "file.open",
    "file.openRecent",
    "file.revert",
];

/// Parameter names under which engine commands and tools take a file to write.
const OUTPUT_PARAMS: &[&str] = &["path", "output", "output_path", "outputPath"];

/// Resolves a project argument to its HTML file: a directory means its `index.html`.
pub fn resolve_html_path(path: &Path) -> Result<PathBuf, HfError> {
    let meta = fs::metadata(path).map_err(|e| {
        HfError::new("not-found", format!("Cannot open {}: {e}", path.display()))
            .with_hint("Pass a project directory or an .html file, or create one with `hyperframes init <dir>`")
    })?;
    if !meta.is_dir() {
        return Ok(path.to_path_buf());
    }
    let index = path.join("index.html");
    if index.is_file() {
        Ok(index)
    } else {
        Err(HfError::new("not-found", format!("No index.html in {}", path.display()))
            .with_hint("Create a project with `hyperframes init <dir>`"))
    }
}

/// Whether the linked `hyperframes-bridge` edits HTML at all.
///
/// The bridge is developed separately; a build that carries only its frozen API returns every
/// document unchanged. Reporting that as a successful edit would mislead the caller.
pub fn bridge_can_patch() -> bool {
    static PROBE: OnceLock<bool> = OnceLock::new();
    *PROBE.get_or_init(|| {
        let html = "<!doctype html><html><body><div id=\"root\" data-composition-id=\"main\" data-width=\"64\" \
                    data-height=\"64\" data-duration=\"1\"><h1 id=\"t\" class=\"clip\" data-start=\"0\" \
                    data-duration=\"1\" data-track-index=\"0\">a</h1></div></body></html>";
        let op = HtmlPatchOp::SetText { element_id: "t".into(), text: "b".into() };
        apply_patch_to_html(html, &op).is_ok_and(|out| out != html)
    })
}

/// What an operation did to the project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub label: String,
    pub revision: u64,
    /// The project (HTML or compiled) differs from before the operation.
    pub changed: bool,
    pub html_changed: bool,
    pub warnings: Vec<String>,
}

struct Snapshot {
    label: String,
    html: String,
    project: Project,
}

pub struct ProjectStore {
    session: StudioSession,
    html: String,
    doc: CompositionDocument,
    path: Option<PathBuf>,
    base_dir: Option<PathBuf>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    revision: u64,
}

impl ProjectStore {
    /// Opens a project directory or HTML file. Reads and later write-backs obey `io`.
    pub fn open(path: &Path, io: IoPolicy) -> Result<Self, HfError> {
        let checked = io.check_read(path).map_err(denied)?;
        let html_path = io.check_read(resolve_html_path(&checked)?).map_err(denied)?;
        let html_path = fs::canonicalize(&html_path)
            .map_err(|e| HfError::new("not-found", format!("Cannot open {}: {e}", html_path.display())))?;
        let html = read_text(&io, &html_path)?;
        let base_dir = html_path.parent().map(Path::to_path_buf);
        Self::build(html, Some(html_path), base_dir, io)
    }

    /// Opens an in-memory document; edits are not written anywhere.
    pub fn from_html(html: String, base_dir: Option<PathBuf>, io: IoPolicy) -> Result<Self, HfError> {
        Self::build(html, None, base_dir, io)
    }

    fn build(
        html: String,
        path: Option<PathBuf>,
        base_dir: Option<PathBuf>,
        io: IoPolicy,
    ) -> Result<Self, HfError> {
        let (doc, project) = compile(&html, base_dir.as_deref(), &io)?;
        let mut session = StudioSession::with_io(io);
        session.project = project;
        Ok(Self { session, html, doc, path, base_dir, undo: Vec::new(), redo: Vec::new(), revision: 1 })
    }

    pub fn html(&self) -> &str {
        &self.html
    }

    pub fn doc(&self) -> &CompositionDocument {
        &self.doc
    }

    pub fn project(&self) -> &Project {
        &self.session.project
    }

    pub fn session(&self) -> &StudioSession {
        &self.session
    }

    pub fn io(&self) -> &IoPolicy {
        &self.session.io
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn base_dir(&self) -> Option<&Path> {
        self.base_dir.as_deref()
    }

    /// Increases with every change, so clients can order updates.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|s| s.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|s| s.label.as_str())
    }

    /// The project's `frame.md`, if it has one.
    pub fn frame_md(&self) -> Option<String> {
        let path = self.base_dir.as_ref()?.join("frame.md");
        self.session.io.read_to_string(path).ok()
    }

    /// Applies `ops` in order as one undo step. If one fails, none is applied.
    pub fn patch(&mut self, ops: &[HtmlPatchOp]) -> Result<Change, HfError> {
        if ops.is_empty() {
            return Err(HfError::new("invalid-patch", "No patch operations given"));
        }
        let _lock = self.lock()?;
        self.ingest_disk()?;
        let mut html = self.html.clone();
        for (i, op) in ops.iter().enumerate() {
            html = apply_patch_to_html(&html, op).map_err(|e| {
                let e = HfError::from(e);
                if ops.len() == 1 { e } else { HfError::new(e.code, format!("Patch {i}: {}", e.message)) }
            })?;
        }
        if html == self.html && !bridge_can_patch() {
            return Err(HfError::new("bridge-unavailable", "This build's hyperframes-bridge does not edit HTML")
                .with_hint("Rebuild with the full hyperframes-bridge; `hyperframes doctor` reports its status"));
        }
        self.replace(html, "Patch HTML")
    }

    /// Replaces the whole document.
    pub fn set_html(&mut self, html: String, label: &str) -> Result<Change, HfError> {
        let _lock = self.lock()?;
        // A document that no longer compiles, or is gone, must not block its own replacement.
        if self.ingest_disk().is_err() && html == self.html {
            self.write_disk(&html)?;
            return Ok(self.unchanged(label));
        }
        self.replace(html, label)
    }

    /// Runs one engine command and writes its result back to the HTML.
    ///
    /// `edit.undo` and `edit.redo` act on the store's own history.
    pub fn command(&mut self, id: &str, params: Value) -> Result<(Value, Change), HfError> {
        match id {
            "edit.undo" => return self.undo().map(|c| (Value::Null, c)),
            "edit.redo" => return self.redo().map(|c| (Value::Null, c)),
            _ => guard_command(id)?,
        }
        self.guard_outputs(&params)?;
        let (result, change) = self.with_session(id, |s| s.dispatch(id, params))?;
        let value = result.map_err(|e| HfError::new("command-failed", e))?;
        Ok((value, change))
    }

    /// Refuses parameters, at any depth, that would write other output over the project's HTML.
    pub fn guard_outputs(&self, params: &Value) -> Result<(), HfError> {
        let Some(project) = &self.path else { return Ok(()) };
        let nested: Vec<&Value> = match params {
            Value::Object(map) => map.values().collect(),
            Value::Array(items) => items.iter().collect(),
            _ => return Ok(()),
        };
        for value in nested {
            self.guard_outputs(value)?;
        }
        let hit = OUTPUT_PARAMS.iter().filter_map(|k| params.get(*k)?.as_str()).any(|p| {
            // A denied path is reported by the write itself.
            self.session.io.check_write(p).is_ok_and(|p| fs::canonicalize(&p).unwrap_or(p) == *project)
        });
        if hit {
            return Err(HfError::new("output-is-project", format!("{} is the open HTML project", project.display()))
                .with_hint("Edits are saved to it automatically; choose another path for other output"));
        }
        Ok(())
    }

    /// Runs `f` against the compiled session and writes any project change back to the HTML.
    ///
    /// If the HTML cannot express the change, [`Change::changed`] is set without
    /// [`Change::html_changed`] and a warning says so; the next HTML edit recompiles it away.
    pub fn with_session<R>(
        &mut self,
        label: &str,
        f: impl FnOnce(&mut StudioSession) -> R,
    ) -> Result<(R, Change), HfError> {
        let _lock = self.lock()?;
        self.ingest_disk()?;
        let before = self.session.project.clone();
        let result = f(&mut self.session);
        if self.session.project == before {
            return Ok((result, self.unchanged(label)));
        }
        let written = project_to_html(&self.session.project, Some(&self.html))
            .map_err(HfError::from)
            .and_then(|html| Ok((parse_html(&html, self.base_dir.as_deref())?, html)))
            .and_then(|(doc, html)| {
                if html != self.html {
                    self.write_disk(&html)?;
                }
                Ok((doc, html))
            });
        let (doc, html) = match written {
            Ok(v) => v,
            Err(e) => {
                self.session.project = before;
                return Err(e);
            }
        };
        let html_changed = html != self.html;
        let old_html = std::mem::replace(&mut self.html, html);
        self.doc = doc;
        self.record(Snapshot { label: label.to_string(), html: old_html, project: before });
        let warnings = if html_changed {
            Vec::new()
        } else {
            vec![format!(
                "'{label}' changed the compiled project, but the HTML did not capture the change; it is not saved"
            )]
        };
        Ok((
            result,
            Change { label: label.to_string(), revision: self.revision, changed: true, html_changed, warnings },
        ))
    }

    pub fn undo(&mut self) -> Result<Change, HfError> {
        self.step(true)
    }

    pub fn redo(&mut self) -> Result<Change, HfError> {
        self.step(false)
    }

    fn step(&mut self, back: bool) -> Result<Change, HfError> {
        let _lock = self.lock()?;
        self.ingest_disk()?;
        let from = if back { &mut self.undo } else { &mut self.redo };
        let Some(target) = from.pop() else {
            let verb = if back { "undo" } else { "redo" };
            return Err(HfError::new(format!("nothing-to-{verb}"), format!("Nothing to {verb}")));
        };
        let restored = parse_html(&target.html, self.base_dir.as_deref())
            .map_err(HfError::from)
            .and_then(|doc| self.write_disk(&target.html).map(|()| doc));
        let doc = match restored {
            Ok(doc) => doc,
            Err(e) => {
                if back { self.undo.push(target) } else { self.redo.push(target) }
                return Err(e);
            }
        };
        let html_changed = target.html != self.html;
        let current = Snapshot {
            label: target.label.clone(),
            html: std::mem::replace(&mut self.html, target.html),
            project: std::mem::replace(&mut self.session.project, target.project),
        };
        self.doc = doc;
        if back { self.redo.push(current) } else { self.undo.push(current) }
        self.revision += 1;
        Ok(Change {
            label: target.label,
            revision: self.revision,
            changed: true,
            html_changed,
            warnings: Vec::new(),
        })
    }

    /// Picks up an edit another program made to the file. `None` when the file is unchanged.
    pub fn reload_from_disk(&mut self) -> Result<Option<Change>, HfError> {
        let _lock = self.lock()?;
        self.ingest_disk()
    }

    fn ingest_disk(&mut self) -> Result<Option<Change>, HfError> {
        let Some(path) = &self.path else { return Ok(None) };
        let disk = read_text(&self.session.io, path)?;
        if disk == self.html {
            return Ok(None);
        }
        self.adopt(disk, "Edit on disk").map(Some)
    }

    fn replace(&mut self, html: String, label: &str) -> Result<Change, HfError> {
        if html == self.html {
            return Ok(self.unchanged(label));
        }
        // Compile first: a document the bridge rejects must never reach the disk.
        let compiled = compile(&html, self.base_dir.as_deref(), &self.session.io)?;
        self.write_disk(&html)?;
        Ok(self.install(html, compiled, label))
    }

    fn adopt(&mut self, html: String, label: &str) -> Result<Change, HfError> {
        let compiled = compile(&html, self.base_dir.as_deref(), &self.session.io)?;
        Ok(self.install(html, compiled, label))
    }

    fn install(&mut self, html: String, compiled: (CompositionDocument, Project), label: &str) -> Change {
        let (doc, project) = compiled;
        let before = Snapshot {
            label: label.to_string(),
            html: std::mem::replace(&mut self.html, html),
            project: std::mem::replace(&mut self.session.project, project),
        };
        self.doc = doc;
        // The old selection names layers of the replaced project.
        self.session.selected_layers.clear();
        self.session.selected_properties.clear();
        self.record(before);
        Change {
            label: label.to_string(),
            revision: self.revision,
            changed: true,
            html_changed: true,
            warnings: Vec::new(),
        }
    }

    fn record(&mut self, before: Snapshot) {
        if self.undo.len() == HISTORY_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(before);
        self.redo.clear();
        self.revision += 1;
    }

    fn unchanged(&self, label: &str) -> Change {
        Change {
            label: label.to_string(),
            revision: self.revision,
            changed: false,
            html_changed: false,
            warnings: Vec::new(),
        }
    }

    fn write_disk(&self, html: &str) -> Result<(), HfError> {
        let Some(path) = &self.path else { return Ok(()) };
        let mode = fs::metadata(path).map(|m| m.permissions()).ok();
        // An atomic write renames over the file, which would ignore its read-only bit.
        if mode.as_ref().is_some_and(fs::Permissions::readonly) {
            return Err(HfError::new("io-error", format!("{} is read-only", path.display())));
        }
        self.session.io.write_string(path, html).map_err(denied)?;
        if let Some(mode) = mode {
            // The document is saved; losing a mode bit is no reason to report a failed edit.
            let _ = fs::set_permissions(path, mode);
        }
        Ok(())
    }

    /// Serializes read-modify-write cycles between processes. The HTML file itself cannot carry
    /// the lock, because an atomic write replaces its inode.
    fn lock(&self) -> Result<Option<File>, HfError> {
        let Some(path) = &self.path else { return Ok(None) };
        let mut hasher = DefaultHasher::new();
        path.hash(&mut hasher);
        let lock_path = std::env::temp_dir().join(format!("hyperframes-{:016x}.lock", hasher.finish()));
        let io_err = |e: std::io::Error| {
            HfError::new("lock-failed", format!("Cannot lock project via {}: {e}", lock_path.display()))
        };
        let file = File::options().create(true).append(true).open(&lock_path).map_err(io_err)?;
        file.lock().map_err(io_err)?;
        Ok(Some(file))
    }
}

/// Refuses commands that would replace the open HTML project with another one.
pub fn guard_command(id: &str) -> Result<(), HfError> {
    if PROJECT_REPLACING_COMMANDS.contains(&id) {
        return Err(HfError::new("command-refused", format!("'{id}' would replace the open HTML project"))
            .with_hint("Open another project with its own path instead"));
    }
    Ok(())
}

fn compile(html: &str, base_dir: Option<&Path>, io: &IoPolicy) -> Result<(CompositionDocument, Project), HfError> {
    let doc = parse_html(html, base_dir)?;
    // First, because compiling reads the assets.
    check_assets(&doc, base_dir, io)?;
    let project = compile_to_rattlefx(&doc)?;
    Ok((doc, project))
}

/// The bridge resolves asset paths without an [`IoPolicy`], so they are checked here.
pub fn check_assets(doc: &CompositionDocument, base: Option<&Path>, io: &IoPolicy) -> Result<(), HfError> {
    let Some(base) = base.filter(|_| io.is_confined()) else { return Ok(()) };
    for e in &doc.elements {
        let styles = e.style.css_raw.values().chain(&e.style.background).flat_map(|css| css_urls(css));
        for reference in e.src.as_deref().into_iter().chain(styles) {
            let path = reference.trim();
            let lower = path.to_ascii_lowercase();
            if lower.is_empty() || ["http:", "https:", "data:", "blob:", "#"].iter().any(|s| lower.starts_with(s)) {
                continue;
            }
            let path = if lower.starts_with("file://") { &path["file://".len()..] } else { path };
            let path = path.replace("%2e", ".").replace("%2E", ".").replace("%2f", "/").replace("%2F", "/");
            io.check_read(base.join(path)).map_err(|message| {
                let cause = denied(message);
                HfError::new(cause.code, format!("Asset of #{}: {}", e.id, cause.message))
                    .with_hint("Put the file in the project's assets/ directory and reference it as assets/<name>")
            })?;
        }
    }
    Ok(())
}

fn css_urls(css: &str) -> impl Iterator<Item = &str> {
    css.split("url(").skip(1).filter_map(|rest| rest.split(')').next()).map(|u| u.trim().trim_matches(['"', '\'']))
}

fn read_text(io: &IoPolicy, path: &Path) -> Result<String, HfError> {
    io.read_to_string(path).map_err(denied)
}

/// Maps an [`IoPolicy`] message to an error code callers can branch on.
pub fn denied(message: String) -> HfError {
    if message.starts_with("Access denied") {
        HfError::new("access-denied", message).with_hint("Use a path inside the project or an allowed root")
    } else {
        HfError::new("io-error", message)
    }
}
