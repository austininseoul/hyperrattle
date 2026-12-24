use hyperframes_server::inspect;
use serde_json::Value;

use crate::cli::{CommandsArgs, EffectsArgs};
use crate::output::{CmdResult, Report};

pub fn effects(a: &EffectsArgs) -> CmdResult {
    let (category, search) = (a.category.as_deref(), a.search.as_deref());
    let (body, key, column) = if a.presets {
        (inspect::presets_json(category, search), "presets", "category")
    } else {
        (inspect::effects_json(category, search), "effects", "category")
    };
    Ok(table(body, key, column, "name"))
}

pub fn commands(a: &CommandsArgs) -> CmdResult {
    let body = inspect::commands_json(a.menu.as_deref(), a.search.as_deref());
    Ok(table(body, "commands", "menu", "label"))
}

fn table(body: Value, key: &str, group: &str, label: &str) -> Report {
    let rows: Vec<[&str; 3]> = body[key]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| ["id", group, label].map(|k| row[k].as_str().unwrap_or_default()))
        .collect();
    let width = |i: usize| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0);
    let (w0, w1) = (width(0), width(1));
    let mut text: String = rows.iter().map(|[id, g, l]| format!("{id:<w0$}  {g:<w1$}  {l}\n")).collect();
    text.push_str(&format!("{} of {} {key}", body["count"], body["total"]));
    Report::new(body, text)
}
