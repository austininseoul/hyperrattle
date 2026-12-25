//! `frame.md` / `DESIGN.md` design-token loader.
use std::collections::BTreeMap;
use std::path::Path;

const MAX_FILE_BYTES: u64 = 1 << 20;
const MAX_DEPTH: usize = 16;

/// `(section prefix, name, value)` in document order.
type Entry = (Option<&'static str>, String, String);

fn slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.trim().trim_matches(['*', '`', '_']).chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(out.trim_end_matches('-').len());
    out
}

fn section_prefix(title: &str) -> Option<&'static str> {
    let t = title.to_ascii_lowercase();
    [
        ("color", "color"),
        ("colour", "color"),
        ("palette", "color"),
        ("safe", "safe-area"),
        ("spacing", "spacing"),
        ("type scale", "type"),
        ("type-scale", "type"),
        ("font", "font"),
        ("typograph", "font"),
        ("radi", "radius"),
        ("rounded", "radius"),
    ]
    .iter()
    .find(|(needle, _)| t.contains(needle))
    .map(|&(_, prefix)| prefix)
}

/// Strips a trailing `# comment` that is outside quotes and follows whitespace.
fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    let mut previous = ' ';
    for (i, c) in line.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if (c == '"' || c == '\'') && !previous.is_alphanumeric() => quote = Some(c),
            None if c == '#' && previous.is_whitespace() => return line.get(..i).unwrap_or(line),
            None => {}
        }
        previous = c;
    }
    line
}

fn unquote(value: &str) -> &str {
    let v = value.trim();
    ['"', '\'', '`']
        .iter()
        .find_map(|&q| v.strip_prefix(q)?.strip_suffix(q))
        .unwrap_or(v)
}

/// Splits on commas outside quotes, brackets and parentheses.
fn split_flow(body: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut quote, mut from) = (0usize, None, 0);
    for (i, c) in body.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                '"' | '\'' => quote = Some(c),
                '{' | '[' | '(' => depth += 1,
                '}' | ']' | ')' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    parts.extend(body.get(from..i));
                    from = i + 1;
                }
                _ => {}
            },
        }
    }
    parts.extend(body.get(from..));
    parts
}

fn flow(path: &str, value: &str, depth: usize, out: &mut Vec<(String, String)>) {
    let v = value.trim();
    if depth < MAX_DEPTH
        && let Some(body) = v.strip_prefix('{').and_then(|b| b.strip_suffix('}'))
        && body.contains(':')
    {
        for part in split_flow(body) {
            if let Some((k, v)) = part.split_once(':') {
                flow(&format!("{path}.{}", unquote(k)), v, depth + 1, out);
            }
        }
        return;
    }
    let text = match v.strip_prefix('[').and_then(|b| b.strip_suffix(']')) {
        Some(body) => split_flow(body)
            .into_iter()
            .map(unquote)
            .collect::<Vec<_>>()
            .join(", "),
        None => unquote(v).to_string(),
    };
    out.push((path.to_string(), text));
}

/// Block-style YAML subset; returns dotted paths.
fn yaml(lines: &[&str]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut block: Option<(usize, String, Vec<&str>)> = None;
    for &line in lines {
        let indent = line.len() - line.trim_start().len();
        if let Some((level, _, text)) = &mut block {
            if line.trim().is_empty() || indent > *level {
                text.push(line.trim());
                continue;
            }
            if let Some((_, path, text)) = block.take() {
                out.push((path, text.join(" ").trim().to_string()));
            }
        }
        let body = strip_comment(line).trim();
        if body.is_empty() {
            continue;
        }
        while stack
            .last()
            .is_some_and(|(level, _)| *level > indent || (*level == indent && !body.starts_with('-')))
        {
            stack.pop();
        }
        let parent = stack.last().map(|(_, p)| p.as_str()).unwrap_or("");
        if let Some(item) = body.strip_prefix("- ") {
            let item = unquote(item);
            match out.last_mut() {
                Some((path, list)) if path == parent => {
                    list.push_str(", ");
                    list.push_str(item);
                }
                _ => out.push((parent.to_string(), item.to_string())),
            }
            continue;
        }
        let Some((key, value)) = body.split_once(':') else {
            continue;
        };
        let key = unquote(key);
        let path = if parent.is_empty() {
            key.to_string()
        } else {
            format!("{parent}.{key}")
        };
        match value.trim() {
            "" => {
                if stack.len() < MAX_DEPTH {
                    stack.push((indent, path));
                }
            }
            ">" | "|" | ">-" | "|-" => block = Some((indent, path, Vec::new())),
            value => flow(&path, value, 0, &mut out),
        }
    }
    if let Some((_, path, text)) = block {
        out.push((path, text.join(" ").trim().to_string()));
    }
    out
}

fn front_matter(lines: &[&str], entries: &mut Vec<Entry>) {
    let pairs = yaml(lines);
    let raw: BTreeMap<&str, &str> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    for (path, value) in &pairs {
        // `{colors.primary}` aliases another token.
        let value = value
            .strip_prefix('{')
            .and_then(|v| v.strip_suffix('}'))
            .and_then(|p| raw.get(p))
            .map_or(value.as_str(), |v| v);
        let (head, rest) = path.split_once('.').unwrap_or(("", path));
        let prefix = match head {
            "colors" | "colours" | "palette" => Some("color"),
            "spacing" => Some("spacing"),
            "radii" | "rounded" => Some("radius"),
            "safeArea" | "safe_area" | "safe-area" => Some("safe-area"),
            "fonts" => Some("font"),
            _ => None,
        };
        match prefix {
            Some(prefix) => entries.push((Some(prefix), rest.replace('.', "-"), value.to_string())),
            None => entries.push((None, path.replace('.', "-"), value.to_string())),
        }
        if head == "typography"
            && let Some(role) = rest.strip_suffix(".fontFamily")
        {
            entries.push((Some("font"), role.replace('.', "-"), value.to_string()));
        }
    }
}

/// Whether a value outside a recognised section is a token rather than prose.
fn looks_like_value(v: &str) -> bool {
    v.starts_with('#')
        || ["rgb", "hsl", "oklch", "var(", "linear-gradient("]
            .iter()
            .any(|p| v.starts_with(p))
        || (v.starts_with(|c: char| c.is_ascii_digit()) && !v.contains(' ') && v.len() < 16)
}

/// Value of a list item or table cell: the first code span, else the text without a parenthetical note.
fn cell_value(raw: &str) -> &str {
    let raw = raw.trim();
    if let Some((_, rest)) = raw.split_once('`')
        && let Some((code, _)) = rest.split_once('`')
    {
        return code.trim();
    }
    let raw = raw.split_once(" (").map_or(raw, |(v, _)| v);
    let raw = raw.split_once(" — ").map_or(raw, |(v, _)| v);
    unquote(raw.trim_matches('*').trim_end_matches([';', '.']))
}

fn token(section: Option<&'static str>, name: &str, value: &str, entries: &mut Vec<Entry>) {
    let name = slug(name);
    let value = cell_value(value);
    if !name.is_empty()
        && name.len() <= 40
        && !value.is_empty()
        && value.len() <= 120
        && (section.is_some() || looks_like_value(value))
    {
        entries.push((section, name, value.to_string()));
    }
}

/// Parses YAML front matter and markdown sections/tables/lists into flat tokens
/// (`accent`, `font-display`, `spacing-md`, `safe-area-top`, ...), without the `--` prefix.
pub fn parse_frame_md(text: &str) -> BTreeMap<String, String> {
    let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().collect();
    let mut entries = Vec::new();
    let mut body = lines.as_slice();
    if let Some((first, rest)) = lines.split_first()
        && first.trim_end() == "---"
        && let Some(end) = rest.iter().position(|l| l.trim_end() == "---")
    {
        front_matter(rest.get(..end).unwrap_or_default(), &mut entries);
        body = rest.get(end + 1..).unwrap_or_default();
    }
    let mut section = None;
    let mut fence: Option<bool> = None;
    let mut lines = body.iter().map(|l| l.trim()).peekable();
    while let Some(line) = lines.next() {
        if let Some(language) = line.strip_prefix("```") {
            fence = match fence {
                Some(_) => None,
                None => Some(language.trim().eq_ignore_ascii_case("css")),
            };
        } else if let Some(css) = fence {
            if css {
                for declaration in line.split([';', '{', '}']) {
                    if let Some((name, value)) = declaration.trim().split_once(':')
                        && let Some(name) = name.trim().strip_prefix("--")
                        && !value.trim().is_empty()
                    {
                        entries.push((None, name.to_string(), value.trim().to_string()));
                    }
                }
            }
        } else if line.starts_with('#') {
            section = section_prefix(line.trim_start_matches('#'));
        } else if let Some(row) = line.strip_prefix('|') {
            let header = lines
                .peek()
                .is_some_and(|next| next.starts_with('|') && next.contains("---"));
            let mut cells = row.split('|').map(str::trim);
            if let (false, Some(name), Some(value)) = (header, cells.next(), cells.next())
                && !name.starts_with("--:")
                && !name.starts_with(":-")
                && !name.starts_with("---")
            {
                token(section, name.trim_start_matches("`--"), value, &mut entries);
            }
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "))
            && let Some((name, value)) = item.split_once(':')
        {
            token(section, name, value, &mut entries);
        }
    }

    let mut tokens = BTreeMap::new();
    let mut short: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    for (prefix, name, value) in &entries {
        let key = match prefix {
            Some(p) if !name.starts_with(&format!("{p}-")) => format!("{p}-{name}"),
            _ => name.clone(),
        };
        tokens.entry(key).or_insert_with(|| value.clone());
        // Font families must not shadow colour names, so they stay prefixed.
        if matches!(prefix, Some("color") | None) {
            short
                .entry(name)
                .and_modify(|seen| {
                    if *seen != Some(value.as_str()) {
                        *seen = None;
                    }
                })
                .or_insert(Some(value));
        }
    }
    for (name, value) in short {
        if let Some(value) = value {
            tokens
                .entry(name.to_string())
                .or_insert_with(|| value.to_string());
        }
    }
    tokens
}

/// Loads `frame.md`, else `DESIGN.md` (case-insensitive), from `base_dir`.
pub fn load_tokens(base_dir: &Path) -> BTreeMap<String, String> {
    load_tokens_with_io(base_dir, &rattlefx_engine::io_policy::IoPolicy::unrestricted())
}

pub fn load_tokens_with_io(
    base_dir: &Path,
    io: &rattlefx_engine::io_policy::IoPolicy,
) -> BTreeMap<String, String> {
    let Ok(dir) = std::fs::read_dir(base_dir) else {
        return BTreeMap::new();
    };
    let files: Vec<_> = dir.filter_map(Result::ok).map(|e| e.path()).collect();
    ["frame.md", "design.md"]
        .iter()
        .find_map(|wanted| {
            files.iter().find(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(wanted))
                    && std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE_BYTES)
            })
        })
        .filter(|p| !io.is_confined() || io.check_read(p).is_ok())
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|text| parse_frame_md(&text))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(t: &'a BTreeMap<String, String>, k: &str) -> Option<&'a str> {
        t.get(k).map(String::as_str)
    }

    #[test]
    fn upstream_front_matter() {
        let t = parse_frame_md(
            "---\ndescription: >\n  Video: x\n  more\ncolors:\n  bg: \"#fdfae7\" # cream\n  text-muted: '#6b6b6b'\ntypography:\n  # ramp\n  display: { fontFamily: \"Space Grotesk\", cqw: 4.2 }\nspacing:\n  pad-x: \"5cqw\"\ncomponents:\n  card:\n    backgroundColor: \"{colors.bg}\"\n---\n# T\n",
        );
        assert_eq!(get(&t, "color-bg"), Some("#fdfae7"));
        assert_eq!(get(&t, "bg"), Some("#fdfae7"));
        assert_eq!(get(&t, "text-muted"), Some("#6b6b6b"));
        assert_eq!(get(&t, "font-display"), Some("Space Grotesk"));
        assert_eq!(get(&t, "typography-display-cqw"), Some("4.2"));
        assert_eq!(get(&t, "spacing-pad-x"), Some("5cqw"));
        assert_eq!(get(&t, "components-card-backgroundColor"), Some("#fdfae7"));
        assert_eq!(get(&t, "description"), Some("Video: x more"));
    }

    #[test]
    fn markdown_tables_lists_and_css() {
        let t = parse_frame_md(
            "## Colors\n| Token | Value |\n|---|---|\n| accent | #ff0 |\n- **Ink**: `#111` (text)\n## Spacing\n- md: 24px\n## Safe Areas\n- top: 80px\n## Notes\n- Squint: one headline dominates\n- accent: #ff0\n```css\n:root { --glow: rgba(0, 0, 0, 0.5); }\n```\n",
        );
        assert_eq!(get(&t, "color-accent"), Some("#ff0"));
        assert_eq!(get(&t, "accent"), Some("#ff0"));
        assert_eq!(get(&t, "ink"), Some("#111"));
        assert_eq!(get(&t, "spacing-md"), Some("24px"));
        assert_eq!(get(&t, "safe-area-top"), Some("80px"));
        assert_eq!(get(&t, "glow"), Some("rgba(0, 0, 0, 0.5)"));
        assert_eq!(get(&t, "squint"), None);
        assert_eq!(get(&t, "color-token"), None);
    }
}
