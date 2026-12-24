//! Checks shared by every way to edit a project or write a file: CLI, MCP and HTTP.

use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hyperframes_bridge::HtmlPatchOp;
use rattlefx_engine::io_policy::IoPolicy;
use serde_json::Value;

use crate::error::HfError;
use crate::store::{denied, resolve_html_path};

const LOCK_TIMEOUT: Duration = Duration::from_secs(10);

/// Parameter names under which engine commands and tools take a file to write.
const OUTPUT_PARAMS: &[&str] = &["path", "output", "output_path", "outputPath"];

/// Like [`resolve_html_path`], but refuses files that are not HTML, such as `.ecproj`.
pub fn html_path(path: &Path) -> Result<PathBuf, HfError> {
    let path = resolve_html_path(path)?;
    let is_html = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
    if is_html {
        return Ok(path);
    }
    Err(HfError::new("unsupported-input", format!("{} is not an .html file", path.display()))
        .with_hint("Pass a project directory or an .html file; `hyperframes convert` turns .ecproj into .html"))
}

/// Accepts one operation, an array of them, or `{"ops": ...}`.
pub fn parse_ops(mut value: Value) -> Result<Vec<HtmlPatchOp>, HfError> {
    if let Some(ops) = value.get_mut("ops") {
        value = ops.take();
    }
    let raw = match value {
        Value::Array(items) => items,
        one => vec![one],
    };
    raw.into_iter().enumerate().map(|(i, raw)| parse_op(raw).map_err(|e| invalid_op(i, &e))).collect()
}

fn parse_op(raw: Value) -> Result<HtmlPatchOp, String> {
    let op: HtmlPatchOp = serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
    // Serde drops unknown keys, so a misspelt optional field would do nothing without a word.
    let known = serde_json::to_value(&op).map_err(|e| e.to_string())?;
    match unknown_key(&raw, &known) {
        Some(key) => Err(format!("unknown field `{key}`")),
        None => Ok(op),
    }
}

fn invalid_op(index: usize, message: &str) -> HfError {
    HfError::new("invalid-patch", format!("ops[{index}]: {message}"))
        .with_hint(r#"Example: {"op":"set_text","element_id":"title","text":"Hi"}"#)
}

fn unknown_key<'a>(raw: &'a Value, known: &Value) -> Option<&'a str> {
    raw.as_object()?.iter().find_map(|(key, value)| match known.get(key) {
        None => Some(key.as_str()),
        Some(known) => unknown_key(value, known),
    })
}

/// Refuses parameters, at any depth, that would write other output over the open project file.
/// `project` must be canonical.
pub fn guard_outputs(io: &IoPolicy, project: &Path, params: &Value) -> Result<(), HfError> {
    let nested: Vec<&Value> = match params {
        Value::Object(map) => map.values().collect(),
        Value::Array(items) => items.iter().collect(),
        _ => return Ok(()),
    };
    for value in nested {
        guard_outputs(io, project, value)?;
    }
    // A denied path is reported by the write itself.
    for path in OUTPUT_PARAMS.iter().filter_map(|k| io.check_write(params.get(*k)?.as_str()?).ok()) {
        if fs::canonicalize(&path).is_ok_and(|p| p == project) {
            return Err(HfError::new("output-is-project", format!("{} is the open project", project.display()))
                .with_hint("Edits are saved to it automatically; choose another path for other output"));
        }
        // The engine would replace a device or pipe with a regular file. A directory may be an input.
        if fs::metadata(&path).is_ok_and(|m| !m.is_file() && !m.is_dir()) {
            return Err(not_a_file(&path, "not a regular file"));
        }
    }
    Ok(())
}

/// Writes a file atomically without replacing what is not a plain, writable file.
///
/// The engine writes by renaming over the target, which would turn a device or symlink into a
/// regular file, ignore a read-only bit and reset the file mode.
pub fn write_output(io: &IoPolicy, path: &Path, bytes: &[u8]) -> Result<PathBuf, HfError> {
    let target = io.check_write(path).map_err(denied)?;
    let target = match fs::canonicalize(&target) {
        Ok(target) => target,
        Err(_) if target.is_symlink() => return Err(not_a_file(&target, "a link to a missing file")),
        Err(_) => target,
    };
    let existing = fs::metadata(&target).ok();
    if let Some(meta) = &existing {
        if !meta.is_file() {
            let kind = if meta.is_dir() { "a directory" } else { "not a regular file" };
            return Err(not_a_file(&target, kind));
        }
        if meta.permissions().readonly() {
            return Err(HfError::new("io-error", format!("{} is read-only", target.display())));
        }
    }
    let written = io.write_bytes(&target, bytes).map_err(denied)?;
    if let Some(meta) = existing {
        // The content is saved; losing a mode bit is no reason to report a failure.
        let _ = fs::set_permissions(&written, meta.permissions());
    }
    Ok(written)
}

fn not_a_file(path: &Path, kind: &str) -> HfError {
    HfError::new("invalid-output", format!("{} is {kind}", path.display())).with_hint("Name a file to create or replace")
}

/// Serializes read-modify-write cycles between processes; the lock ends when the file is dropped.
///
/// `file` itself cannot carry the lock, because an atomic write replaces its inode.
pub fn lock_project(file: &Path) -> Result<File, HfError> {
    let lock = open_lock(file).map_err(|e| lock_error(file, &e))?;
    let deadline = Instant::now() + LOCK_TIMEOUT;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Err(TryLockError::WouldBlock) => {
                return Err(HfError::new("lock-timeout", format!("Another process is still editing {}", file.display()))
                    .with_hint("Try again when the other edit is complete"));
            }
            Err(TryLockError::Error(e)) => return Err(lock_error(file, &e)),
        }
    }
}

fn lock_error(file: &Path, e: &std::io::Error) -> HfError {
    HfError::new("lock-failed", format!("Cannot lock {}: {e}", file.display()))
}

/// The directory needs no extra file, and whoever may read the project may lock it.
#[cfg(unix)]
fn open_lock(file: &Path) -> std::io::Result<File> {
    let dir = file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    File::open(dir)
}

#[cfg(not(unix))]
fn open_lock(file: &Path) -> std::io::Result<File> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf()).hash(&mut hasher);
    let name = format!("hyperframes-{:016x}.lock", hasher.finish());
    File::options().create(true).append(true).open(std::env::temp_dir().join(name))
}
