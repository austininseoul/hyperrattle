use std::path::Path;

use hyperframes_bridge::HtmlPatchOp;
use hyperframes_server::store::{self, denied};
use hyperframes_server::{Change, HfError, ProjectStore};
use rattlefx_engine::commands::command_catalog_slice;
use rattlefx_engine::io_policy::IoPolicy;
use rattlefx_engine::model::Project;
use rattlefx_engine::session::StudioSession;
use serde_json::{Value, json};

use crate::blocks::{self, Placement};
use crate::cli::{AddArgs, ExecArgs, PatchArgs};
use crate::output::{CmdResult, Report, usage_error};

const OP_NAMES: &str = "set_timing, set_transform, set_text, set_style, add_effect, update_effect_param, \
    remove_effect, set_blend_mode, add_keyframe, remove_keyframe, set_expression, add_element, delete_element, \
    set_variable, set_composition_meta";

fn open(path: &Path) -> Result<ProjectStore, HfError> {
    ProjectStore::open(path, IoPolicy::unrestricted())
}

fn summary(path: &str, what: &str, changed: bool, warnings: &[String]) -> String {
    let mut text = format!("{path}: {what}: {}", if changed { "changed" } else { "no change" });
    for w in warnings {
        text.push_str(&format!("\nwarning: {w}"));
    }
    text
}

pub fn exec(a: &ExecArgs) -> CmdResult {
    let params: Value = serde_json::from_str(&a.params)
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| usage_error("--params must be a JSON object").with_hint(r#"Example: --params '{"name":"x"}'"#))?;
    let id = a.command_id.as_str();
    if let "edit.undo" | "edit.redo" = id {
        let verb = id.trim_start_matches("edit.");
        return Err(HfError::new(
            format!("nothing-to-{verb}"),
            format!("Nothing to {verb}: each `exec` is a new process with no edit history"),
        )
        .with_hint("Undo and redo work in a running `preview` or MCP server"));
    }
    let is_ecproj = a.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ecproj"));
    let run = if is_ecproj { exec_ecproj(&a.path, id, params) } else { exec_html(&a.path, id, params) };
    let (path, result, change) = run.map_err(|e| suggest(id, e))?;
    let mut text = summary(&path, id, change.changed, &change.warnings);
    if !result.is_null() {
        text.push_str(&format!("\n{result}"));
    }
    let body = json!({
        "path": path, "command": id, "result": result, "changed": change.changed,
        "htmlChanged": change.html_changed, "revision": change.revision, "warnings": change.warnings,
    });
    Ok(Report::new(body, text))
}

fn exec_html(path: &Path, id: &str, params: Value) -> Result<(String, Value, Change), HfError> {
    let mut project = open(path)?;
    let (result, change) = project.command(id, params)?;
    let path = project.path().unwrap_or(path).display().to_string();
    Ok((path, result, change))
}

fn exec_ecproj(path: &Path, id: &str, params: Value) -> Result<(String, Value, Change), HfError> {
    store::guard_command(id)?;
    let io = IoPolicy::unrestricted();
    let text = io.read_to_string(path).map_err(denied)?;
    let mut session = StudioSession::with_io(io);
    session.project = Project::load_ecproj_str(&text)
        .map_err(|e| HfError::new("invalid-project", format!("Cannot load {}: {e}", path.display())))?;
    let before = session.project.clone();
    let result = session.dispatch(id, params).map_err(|e| HfError::new("command-failed", e))?;
    let changed = session.project != before;
    if changed {
        // An atomic write renames over the file, which would ignore its read-only bit.
        if std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
            return Err(HfError::new("io-error", format!("{} is read-only", path.display())));
        }
        let saved = session
            .project
            .save_ecproj_str()
            .map_err(|e| HfError::new("io-error", format!("Cannot serialize the project: {e}")))?;
        session.io.write_string(path, &saved).map_err(denied)?;
    }
    let change = Change {
        label: id.to_string(),
        revision: 1 + u64::from(changed),
        changed,
        html_changed: false,
        warnings: Vec::new(),
    };
    Ok((path.display().to_string(), result, change))
}

/// A failed id that is not in the catalog is most likely a typo.
fn suggest(id: &str, error: HfError) -> HfError {
    let catalog = command_catalog_slice();
    if error.code != "command-failed" || catalog.iter().any(|c| c.id == id) {
        return error;
    }
    let lower = id.to_ascii_lowercase();
    let mut near: Vec<(usize, &str)> = catalog
        .iter()
        .map(|c| (distance(&lower, &c.id.to_ascii_lowercase()), c.id.as_str()))
        .collect();
    near.sort_unstable();
    let names: Vec<&str> = near.iter().take(3).map(|n| n.1).collect();
    HfError::new("unknown-command", format!("Unknown command '{id}'"))
        .with_hint(format!("Did you mean {}? See `hyperframes commands --search <word>`", names.join(", ")))
}

/// Levenshtein distance.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = i;
        let mut left = i + 1;
        for (cb, cell) in b.iter().zip(row.iter_mut().skip(1)) {
            let value = (diagonal + usize::from(ca != *cb)).min(left + 1).min(*cell + 1);
            diagonal = *cell;
            *cell = value;
            left = value;
        }
        if let Some(first) = row.first_mut() {
            *first = i + 1;
        }
    }
    row.last().copied().unwrap_or(0)
}

pub fn patch(a: &PatchArgs) -> CmdResult {
    let mut ops: Vec<HtmlPatchOp> = Vec::new();
    for raw in &a.op {
        let invalid = |e: serde_json::Error| {
            usage_error(format!("Invalid --op: {e}")).with_hint(format!("Valid op names: {OP_NAMES}"))
        };
        match serde_json::from_str::<Value>(raw).map_err(invalid)? {
            Value::Array(items) => {
                for item in items {
                    ops.push(serde_json::from_value(item).map_err(invalid)?);
                }
            }
            one => ops.push(serde_json::from_value(one).map_err(invalid)?),
        }
    }
    let mut project = open(&a.path)?;
    let change = project.patch(&ops)?;
    let path = project.path().unwrap_or(&a.path).display().to_string();
    let text = summary(&path, &format!("{} patch op(s)", ops.len()), change.changed, &change.warnings);
    let body = json!({
        "path": path, "ops": ops.len(), "changed": change.changed, "htmlChanged": change.html_changed,
        "revision": change.revision, "warnings": change.warnings,
    });
    Ok(Report::new(body, text))
}

pub fn add(a: &AddArgs) -> CmdResult {
    if a.list {
        let body = match blocks::catalog_json() {
            list @ Value::Array(_) => json!({ "blocks": list }),
            other => other,
        };
        let text: Vec<String> = body["blocks"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| {
                let field = |k: &str| b[k].as_str().unwrap_or_default();
                format!("{:<24}{}", field("id"), field("description"))
            })
            .collect();
        return Ok(Report::new(body, text.join("\n")));
    }
    let block = a.block.as_deref().ok_or_else(|| usage_error("Name a block, or pass --list"))?;
    let mut project = open(&a.into)?;
    let at = Placement { start: a.start, duration: a.duration, track: a.track, text: a.text.clone() };
    let plan = blocks::plan(block, project.doc(), &at)?;
    let change = project.patch(&plan.ops)?;
    let path = project.path().unwrap_or(&a.into).display().to_string();
    let text = summary(
        &path,
        &format!("add {block} at {} s for {} s on track {}", plan.start, plan.duration, plan.track_index),
        change.changed,
        &change.warnings,
    );
    let body = json!({
        "path": path, "block": block, "elementIds": plan.element_ids, "start": plan.start,
        "duration": plan.duration, "trackIndex": plan.track_index, "changed": change.changed,
    });
    Ok(Report::new(body, text))
}
