//! The open HyperFrames project: HTML source of truth, compiled RattleFX session, one undo history.
//!
//! Every edit, whether an [`HtmlPatchOp`], an engine command or a whole new document, goes
//! through [`ProjectStore`], which writes the HTML back to disk before it reports success.

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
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

use crate::compare::first_unsaved;
use crate::css::css_urls;
use crate::error::HfError;
use crate::guard::{guard_outputs, html_path, lock_project, write_output};

const HISTORY_LIMIT: usize = 100;
/// For undo and redo together; the newest step is always kept.
const HISTORY_BYTES: usize = 256 << 20;
const DISK_EDIT: &str = "Edit on disk";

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

pub const UNREAD_HTML: &str = "This build's HTML bridge does not read HTML elements; its facts about the document are placeholders";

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
    bytes: usize,
}

impl Snapshot {
    fn new(label: &str, html: String, project: Project) -> Self {
        let mut size = ByteCount(html.len());
        // The serialized size stands in for the size in memory; it only has to grow with it.
        let _ = serde_json::to_writer(&mut size, &project);
        Self { label: label.to_string(), html, project, bytes: size.0 }
    }
}

struct ByteCount(usize);

impl Write for ByteCount {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The state right after an external edit, which another edit may have replaced since.
pub struct DiskEdit {
    pub revision: u64,
    pub label: &'static str,
    pub html: String,
    pub doc: CompositionDocument,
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
    disk_edit: Option<DiskEdit>,
}

impl ProjectStore {
    /// Opens a project directory or HTML file. Reads and later write-backs obey `io`.
    pub fn open(path: &Path, io: IoPolicy) -> Result<Self, HfError> {
        io.check_read(path).map_err(denied)?;
        // A confined policy looks for relative paths in its roots.
        let named = io.read_roots().iter().map(|root| root.join(path)).find(|p| p.exists());
        let named = html_path(&named.unwrap_or_else(|| path.to_path_buf()))?;
        let html_path = canonical(&io.check_read(&named).map_err(denied)?)?;
        let html = read_text(&io, &html_path)?;
        // Assets belong to the directory the user named, also if the file in it is a link.
        let base_dir = io.check_read(project_dir(&named)?).map_err(denied)?;
        Self::build(html, Some(html_path), Some(base_dir), io)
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
        Ok(Self { session, html, doc, path, base_dir, undo: Vec::new(), redo: Vec::new(), revision: 1, disk_edit: None })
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

    /// The external edit that the store took in since the last call. An operation takes in at most
    /// one, before its own change.
    pub fn take_disk_edit(&mut self) -> Option<DiskEdit> {
        self.disk_edit.take()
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
        if self.ingest_disk().is_ok() {
            return self.replace(html, label);
        }
        // A document that no longer compiles, or is gone, must not block its own replacement.
        let compiled = if html == self.html { None } else { Some(self.compile(&html)?) };
        let backup = self.back_up_disk()?;
        if let Err(e) = self.write_disk(&html) {
            if let Some(backup) = backup {
                let _ = fs::remove_file(backup);
            }
            return Err(e);
        }
        let mut change = match compiled {
            Some(compiled) => self.install(html, compiled, label),
            None => {
                self.revision += 1;
                Change { changed: true, html_changed: true, ..self.unchanged(label) }
            }
        };
        change.warnings.extend(backup.map(|b| {
            format!("The file on disk was not a readable project; its old content is saved as {}", b.display())
        }));
        Ok(change)
    }

    /// Copies the file to a new name next to it. `None` if there is no file.
    fn back_up_disk(&self) -> Result<Option<PathBuf>, HfError> {
        let Some(path) = &self.path else { return Ok(None) };
        let failed = |e: std::io::Error| {
            HfError::new("backup-failed", format!("{} is not a readable project and cannot be backed up: {e}", path.display()))
                .with_hint("Move the file away, then try again")
        };
        let source = self.session.io.check_read(path).map_err(denied)?;
        let bytes = match fs::read(&source) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(failed(e)),
        };
        let mode = fs::metadata(&source).map_err(failed)?.permissions();
        let mut number = 1;
        loop {
            let mut name = path.clone().into_os_string();
            name.push(format!(".backup-{number}"));
            let backup = self.session.io.check_write(PathBuf::from(name)).map_err(denied)?;
            let mut file = match File::options().write(true).create_new(true).open(&backup) {
                Ok(file) => file,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    number += 1;
                    continue;
                }
                Err(e) => return Err(failed(e)),
            };
            let copied = file.set_permissions(mode).and_then(|()| file.write_all(&bytes)).and_then(|()| file.sync_all());
            if let Err(e) = copied {
                let _ = fs::remove_file(&backup);
                return Err(failed(e));
            }
            return Ok(Some(backup));
        }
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
        let value = result.map_err(command_error)?;
        Ok((value, change))
    }

    /// Refuses parameters, at any depth, that would write other output over the project's HTML.
    pub fn guard_outputs(&self, params: &Value) -> Result<(), HfError> {
        self.path.as_ref().map_or(Ok(()), |project| guard_outputs(&self.session.io, project, params))
    }

    /// Runs `f` against the compiled session and writes any project change back to the HTML.
    ///
    /// If the HTML cannot express all of the change, a warning says so; the next HTML edit
    /// recompiles the rest away. The composition of the HTML always stays the active one, because
    /// the bridge writes the active one.
    pub fn with_session<R>(
        &mut self,
        label: &str,
        f: impl FnOnce(&mut StudioSession) -> R,
    ) -> Result<(R, Change), HfError> {
        let _lock = self.lock()?;
        self.ingest_disk()?;
        let mut before = self.session.project.clone();
        let html_comp = before.active_comp().map(|c| c.id);
        let result = f(&mut self.session);
        // The store has its own history; the engine's would only use memory.
        self.session.history.clear();
        let project = &mut self.session.project;
        if html_comp.is_some_and(|id| project.comp_by_id(id).is_none()) {
            *project = before;
            return Err(HfError::new("command-refused", format!("'{label}' would delete the composition of the HTML project"))
                .with_hint("Delete elements instead, or open another project"));
        }
        let mut warnings = Vec::new();
        if project.active_comp().map(|c| c.id) != html_comp {
            warnings.push("The composition of the HTML project stays the active one".to_string());
        }
        project.active_comp_id = before.active_comp_id;
        // Saving a copy sets the path, and a counter alone is no change either.
        before.file_path.clone_from(&project.file_path);
        before.next_uid = project.next_uid;
        if *project == before {
            return Ok((result, Change { warnings, ..self.unchanged(label) }));
        }
        let written = project_to_html(&self.session.project, Some(&self.html)).map_err(HfError::from).and_then(|html| {
            let compiled = self.compile(&html)?;
            if html != self.html {
                self.write_disk(&html)?;
            }
            Ok((compiled, html))
        });
        let ((doc, compiled), html) = match written {
            Ok(v) => v,
            Err(e) => {
                self.session.project = before;
                return Err(e);
            }
        };
        let html_changed = html != self.html;
        if let Some(place) = first_unsaved(&self.session.project, &doc, &compiled) {
            warnings.push(if html_changed {
                format!("'{label}' changed the HTML, but the HTML does not hold all of the project; not saved, at least: {place}")
            } else {
                format!("'{label}' changed the compiled project, but the HTML did not capture the change; it is not saved ({place})")
            });
        }
        let old_html = std::mem::replace(&mut self.html, html);
        self.doc = doc;
        self.record(Snapshot::new(label, old_html, before));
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
        let current = Snapshot::new(
            &target.label,
            std::mem::replace(&mut self.html, target.html),
            std::mem::replace(&mut self.session.project, target.project),
        );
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
        let compiled = self.compile(&disk)?;
        let change = self.install(disk, compiled, DISK_EDIT);
        self.disk_edit =
            Some(DiskEdit { revision: self.revision, label: DISK_EDIT, html: self.html.clone(), doc: self.doc.clone() });
        Ok(Some(change))
    }

    fn replace(&mut self, html: String, label: &str) -> Result<Change, HfError> {
        if html == self.html {
            return Ok(self.unchanged(label));
        }
        // Compile first: a document the bridge rejects must never reach the disk.
        let compiled = self.compile(&html)?;
        self.write_disk(&html)?;
        Ok(self.install(html, compiled, label))
    }

    fn compile(&self, html: &str) -> Result<(CompositionDocument, Project), HfError> {
        compile(html, self.base_dir.as_deref(), &self.session.io)
    }

    fn install(&mut self, html: String, compiled: (CompositionDocument, Project), label: &str) -> Change {
        let (doc, project) = compiled;
        let before = Snapshot::new(
            label,
            std::mem::replace(&mut self.html, html),
            std::mem::replace(&mut self.session.project, project),
        );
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
        self.undo.push(before);
        self.redo.clear();
        let mut bytes: usize = self.undo.iter().map(|s| s.bytes).sum();
        while self.undo.len() > 1 && (self.undo.len() > HISTORY_LIMIT || bytes > HISTORY_BYTES) {
            bytes -= self.undo.remove(0).bytes;
        }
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
        if let Some(path) = &self.path {
            write_output(&self.session.io, path, html.as_bytes())?;
        }
        Ok(())
    }

    fn lock(&self) -> Result<Option<File>, HfError> {
        self.path.as_deref().map(lock_project).transpose()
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

fn percent_decode_path(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = |c: u8| match c {
                b'0'..=b'9' => Some(c - b'0'),
                b'a'..=b'f' => Some(c - b'a' + 10),
                b'A'..=b'F' => Some(c - b'A' + 10),
                _ => None,
            };
            if let (Some(hi), Some(lo)) = (h(b[i + 1]), h(b[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn compile(html: &str, base_dir: Option<&Path>, io: &IoPolicy) -> Result<(CompositionDocument, Project), HfError> {
    let doc = hyperframes_bridge::parse_html_with_io(html, base_dir, io)?;
    // First, because compiling reads the assets.
    check_assets(&doc, base_dir, io)?;
    let project = compile_to_rattlefx(&doc)?;
    Ok((doc, project))
}

/// The bridge resolves asset paths without an [`IoPolicy`], so they are checked here.
pub fn check_assets(doc: &CompositionDocument, base: Option<&Path>, io: &IoPolicy) -> Result<(), HfError> {
    if !io.is_confined() {
        return Ok(());
    }
    let base_ref = base.unwrap_or(Path::new("."));
    for e in &doc.elements {
        let styles = e.style.css_raw.values().chain(&e.style.background).flat_map(|css| css_urls(css));
        let sub_refs = ["data-composition-src", "data-composition-file"]
            .into_iter()
            .filter_map(|k| e.style.css_raw.get(k).cloned());
        for reference in e.src.clone().into_iter().chain(styles).chain(sub_refs) {
            let path = reference.trim();
            let lower = path.to_ascii_lowercase();
            if lower.is_empty() || ["http:", "https:", "data:", "blob:", "#"].iter().any(|s| lower.starts_with(s)) {
                continue;
            }
            let mut raw = path;
            if lower.starts_with("file:") {
                raw = path.get(5..).unwrap_or_default();
                if let Some(authority) = raw.strip_prefix("//") {
                    raw = authority.strip_prefix("localhost").unwrap_or(authority);
                }
            }
            let raw = raw.split(['?', '#']).next().unwrap_or_default();
            let decoded = percent_decode_path(raw);
            let candidate = if Path::new(&decoded).is_absolute() {
                PathBuf::from(&decoded)
            } else {
                base_ref.join(&decoded)
            };
            io.check_read(&candidate).map_err(|message| {
                let cause = denied(message);
                HfError::new(cause.code, format!("Asset of #{}: {}", e.id, cause.message))
                    .with_hint("Put the file in the project's assets/ directory and reference it as assets/<name>")
            })?;
        }
    }
    Ok(())
}

/// The canonical directory that holds `file`; a link at `file` itself is not followed.
pub(crate) fn project_dir(file: &Path) -> Result<PathBuf, HfError> {
    canonical(file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")))
}

pub(crate) fn canonical(path: &Path) -> Result<PathBuf, HfError> {
    fs::canonicalize(path).map_err(|e| HfError::new("not-found", format!("Cannot open {}: {e}", path.display())))
}

fn read_text(io: &IoPolicy, path: &Path) -> Result<String, HfError> {
    io.read_to_string(path).map_err(denied)
}

/// Maps a failed engine command to an error; commands report denied paths as plain text too.
pub fn command_error(message: String) -> HfError {
    if message.starts_with("Access denied") { denied(message) } else { HfError::new("command-failed", message) }
}

/// Maps an [`IoPolicy`] message to an error code callers can branch on.
pub fn denied(message: String) -> HfError {
    if message.starts_with("Access denied") {
        HfError::new("access-denied", message).with_hint("Use a path inside the project or an allowed root")
    } else {
        HfError::new("io-error", message)
    }
}
