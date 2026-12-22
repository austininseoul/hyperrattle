//! Render Source Protection & Duplicate Destination Detection.
//!
//! Enforces EffectCraft / RattleFX's non-overridable render safety rules:
//! - Normalizes paths lexically (absolute, `.` / `..` resolved, forward & backslash separators,
//!   Windows verbatim `\\?\` prefix stripped, optional case-insensitive matching).
//! - Compares against all protected project sources (footage, attached proxies, project file)
//!   without opening source files; falls back to cached parent-directory canonicalization when
//!   a filename matches a protected source (catching directory symlinks/junctions).
//! - Refuses any output module, image-sequence frame, or render log that would replace a
//!   protected source file.
//! - Refuses dynamic-folder image sequences exceeding 100,000 frames.
//! - Detects duplicate output destinations across queued items/modules BEFORE writing a byte.
//! - Auto-numbers default output paths (`Main.mp4` -> `Main_1.mp4`) to avoid protected or
//!   existing/queued files.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::model::{OutputFormat, Project, RenderQueueItem, RenderStatus, TimeSpan};

/// Maximum frame count allowed when a sequence frame-number token appears inside a folder name.
pub const MAX_DYNAMIC_FOLDER_SEQUENCE_FRAMES: u64 = 100_000;

/// Default platform case-sensitivity for path comparison (case-insensitive on Windows & macOS).
pub const fn default_case_insensitive() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

/// Lexically normalizes a path without touching disk:
/// - strips Windows verbatim prefixes (`\\?\`, `\\?\UNC\`)
/// - normalizes `\` and `/` separators
/// - resolves relative paths against `base_dir` (or current working directory)
/// - collapses `.` and `..` segments cleanly.
pub fn normalize_path_lexical(path: &Path, base_dir: Option<&Path>) -> PathBuf {
    let raw = path.to_string_lossy();
    let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.into_owned()
    };

    // Unify backslashes to forward slashes for cross-platform lexical normalization.
    let unified = stripped.replace('\\', "/");
    let candidate = PathBuf::from(&unified);

    let abs = if candidate.is_absolute() || is_windows_drive_abs(&unified) {
        candidate
    } else if let Some(base) = base_dir {
        base.join(candidate)
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(candidate)
    } else {
        PathBuf::from("/").join(candidate)
    };

    let mut stack: Vec<std::ffi::OsString> = Vec::new();
    let mut has_root = false;
    let mut prefix: Option<std::ffi::OsString> = None;

    for comp in abs.components() {
        match comp {
            Component::Prefix(p) => prefix = Some(p.as_os_str().to_os_string()),
            Component::RootDir => has_root = true,
            Component::CurDir => {}
            Component::ParentDir => {
                if !stack.is_empty() {
                    stack.pop();
                }
            }
            Component::Normal(s) => stack.push(s.to_os_string()),
        }
    }

    let mut out = PathBuf::new();
    if let Some(p) = prefix {
        out.push(p);
    }
    if has_root {
        out.push(std::path::MAIN_SEPARATOR_STR);
    }
    for seg in stack {
        out.push(seg);
    }
    out
}

fn is_windows_drive_abs(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\')
}

/// Returns a canonical comparison key string for a path.
pub fn path_comparison_key(path: &Path, base_dir: Option<&Path>, case_insensitive: bool) -> String {
    let norm = normalize_path_lexical(path, base_dir);
    let s = norm.to_string_lossy().replace('\\', "/");
    if case_insensitive { s.to_ascii_lowercase() } else { s }
}

fn file_name_key(path: &Path, case_insensitive: bool) -> Option<String> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    Some(if case_insensitive { name.to_ascii_lowercase() } else { name })
}

/// Cached folder canonicalizer so each folder is resolved on disk at most once per check.
struct FolderCanonCache {
    cache: HashMap<PathBuf, Option<PathBuf>>,
}

impl FolderCanonCache {
    fn new() -> Self {
        Self { cache: HashMap::new() }
    }

    fn canonical_parent(&mut self, path: &Path) -> Option<PathBuf> {
        let parent = path.parent()?.to_path_buf();
        if let Some(cached) = self.cache.get(&parent) {
            return cached.clone();
        }
        let resolved = fs::canonicalize(&parent).ok();
        self.cache.insert(parent, resolved.clone());
        resolved
    }
}

/// Checks if two paths refer to the same destination, using lexical normalization first and
/// falling back to parent-directory symlink canonicalization when their file names match.
pub fn paths_conflict(a: &Path, b: &Path, base_dir: Option<&Path>, case_insensitive: bool) -> bool {
    let mut cache = FolderCanonCache::new();
    paths_conflict_cached(a, b, base_dir, case_insensitive, &mut cache)
}

fn paths_conflict_cached(
    a: &Path,
    b: &Path,
    base_dir: Option<&Path>,
    case_insensitive: bool,
    cache: &mut FolderCanonCache,
) -> bool {
    let na = normalize_path_lexical(a, base_dir);
    let nb = normalize_path_lexical(b, base_dir);
    let ka = key_from_norm(&na, case_insensitive);
    let kb = key_from_norm(&nb, case_insensitive);
    if ka == kb {
        return true;
    }
    // Same filename in potentially symlinked/junctioned parent folders -> canonicalize folders once.
    if let (Some(fa), Some(fb)) = (file_name_key(&na, case_insensitive), file_name_key(&nb, case_insensitive))
        && fa == fb
        && let (Some(pa), Some(pb)) = (cache.canonical_parent(&na), cache.canonical_parent(&nb))
    {
        return key_from_norm(&pa, case_insensitive) == key_from_norm(&pb, case_insensitive);
    }
    false
}

fn key_from_norm(p: &Path, case_insensitive: bool) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    if case_insensitive { s.to_ascii_lowercase() } else { s }
}

/// Returns `true` if a frame-number placeholder (`[####]`, `####`, `%04d`) appears in a parent folder segment.
pub fn sequence_has_frame_token_in_folder(pattern: &Path) -> bool {
    let Some(parent) = pattern.parent() else { return false };
    let s = parent.to_string_lossy();
    s.contains('#') || s.contains("%0") || s.contains("%d")
}

/// Formats an image-sequence frame path for `frame_index`.
///
/// Supports `[####]` (AE bracket syntax), `####` hash runs, `%0Nd` printf tokens, or appends
/// `_0000` before the file extension when no token is present.
pub fn format_sequence_frame_path(pattern: &Path, frame_index: u64) -> PathBuf {
    let raw = pattern.to_string_lossy();
    // 1. AE bracket token `[####]`
    if let Some(open) = raw.find('[')
        && let Some(rel_close) = raw[open + 1..].find(']')
    {
        let inner = &raw[open + 1..open + 1 + rel_close];
        if !inner.is_empty() && inner.bytes().all(|b| b == b'#') {
            let width = inner.len();
            let formatted = format!("{frame_index:0width$}");
            let mut s = String::with_capacity(raw.len());
            s.push_str(&raw[..open]);
            s.push_str(&formatted);
            s.push_str(&raw[open + 1 + rel_close + 1..]);
            return PathBuf::from(s);
        }
    }
    // 2. Printf-style `%0Nd` or `%d`
    if let Some(pct) = raw.find('%') {
        let rest = &raw[pct + 1..];
        if let Some(d_pos) = rest.find('d') {
            let spec = &rest[..d_pos];
            if spec.is_empty() || spec.bytes().all(|b| b.is_ascii_digit()) {
                let width: usize = spec.parse().unwrap_or(1);
                let formatted = format!("{frame_index:0width$}");
                let mut s = String::with_capacity(raw.len());
                s.push_str(&raw[..pct]);
                s.push_str(&formatted);
                s.push_str(&rest[d_pos + 1..]);
                return PathBuf::from(s);
            }
        }
    }
    // 3. Bare `#` run
    if let Some(hash_start) = raw.find('#') {
        let hash_end = raw[hash_start..]
            .find(|c| c != '#')
            .map(|off| hash_start + off)
            .unwrap_or(raw.len());
        let width = hash_end - hash_start;
        let formatted = format!("{frame_index:0width$}");
        let mut s = String::with_capacity(raw.len());
        s.push_str(&raw[..hash_start]);
        s.push_str(&formatted);
        s.push_str(&raw[hash_end..]);
        return PathBuf::from(s);
    }
    // 4. Default: insert `_0000` before extension
    let stem = pattern.file_stem().and_then(|s| s.to_str()).unwrap_or("frame");
    let ext = pattern.extension().and_then(|s| s.to_str());
    let file = match ext {
        Some(e) if !e.is_empty() => format!("{stem}_{frame_index:04}.{e}"),
        _ => format!("{stem}_{frame_index:04}"),
    };
    match pattern.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.join(file),
        _ => PathBuf::from(file),
    }
}

/// Computes the inclusive-start / exclusive-end `(start_frame, end_frame)` for a render queue item.
pub fn compute_item_frame_range(project: &Project, item: &RenderQueueItem) -> (u64, u64) {
    let Some(comp) = project.comp_by_id(item.comp_id) else {
        return (0, 1);
    };
    let fps = item.render_settings.frame_rate_override.unwrap_or(comp.frame_rate).as_f64().max(1.0);
    let (start_s, end_s) = match item.render_settings.time_span {
        TimeSpan::WorkArea => (comp.work_area_start, comp.work_area_start + comp.work_area_duration),
        TimeSpan::LengthOfComp => (0.0, comp.duration),
        TimeSpan::Custom { start, end } => (start.max(0.0), end.max(start)),
    };
    let start_f = (start_s * fps).round().max(0.0) as u64;
    let end_f = (end_s * fps).round().max((start_f + 1) as f64) as u64;
    (start_f, end_f)
}

/// Validates a single [`RenderQueueItem`] against Render Source Protection (all footage,
/// attached proxies, and project file) for every output module and render log.
pub fn check_item_source_protection(
    project: &Project,
    item: &RenderQueueItem,
    frame_range: (u64, u64),
    base_dir: Option<&Path>,
) -> Result<(), String> {
    let protected = project.protected_source_paths();
    let case_insensitive = default_case_insensitive();
    let mut cache = FolderCanonCache::new();
    check_item_against_sources(item, &protected, frame_range, base_dir, case_insensitive, &mut cache)
}

fn check_item_against_sources(
    item: &RenderQueueItem,
    protected: &[PathBuf],
    frame_range: (u64, u64),
    base_dir: Option<&Path>,
    case_insensitive: bool,
    cache: &mut FolderCanonCache,
) -> Result<(), String> {
    if item.output_modules.is_empty() {
        return Err("Render queue item has no output modules".to_string());
    }
    let frame_count = frame_range.1.saturating_sub(frame_range.0);

    for om in &item.output_modules {
        if om.output_path.as_os_str().is_empty() {
            return Err(format!("Output module '{}' has no output path configured", om.name));
        }
        if om.format.is_sequence() {
            if sequence_has_frame_token_in_folder(&om.output_path) && frame_count > MAX_DYNAMIC_FOLDER_SEQUENCE_FRAMES {
                return Err(format!(
                    "Refused image sequence '{}': frame number appears in a folder name and range ({frame_count} frames) exceeds limit of {MAX_DYNAMIC_FOLDER_SEQUENCE_FRAMES} frames",
                    om.output_path.display()
                ));
            }
            for f in frame_range.0..frame_range.1 {
                let frame_path = format_sequence_frame_path(&om.output_path, f);
                for src in protected {
                    if paths_conflict_cached(&frame_path, src, base_dir, case_insensitive, cache) {
                        return Err(format!(
                            "Render Source Protection refused output '{}': would overwrite protected source '{}'",
                            frame_path.display(),
                            src.display()
                        ));
                    }
                }
            }
        } else {
            for src in protected {
                if paths_conflict_cached(&om.output_path, src, base_dir, case_insensitive, cache) {
                    return Err(format!(
                        "Render Source Protection refused output '{}': would overwrite protected source '{}'",
                        om.output_path.display(),
                        src.display()
                    ));
                }
            }
        }
    }

    // Check render log path against protected sources as well!
    if let Some(ref log_path) = item.log_path
        && !log_path.as_os_str().is_empty()
    {
        for src in protected {
            if paths_conflict_cached(log_path, src, base_dir, case_insensitive, cache) {
                return Err(format!(
                    "Render Source Protection refused render log '{}': would overwrite protected source '{}'",
                    log_path.display(),
                    src.display()
                ));
            }
        }
    }

    Ok(())
}

/// Checks ALL queued items in `project.render_queue` BEFORE rendering a single byte:
/// 1. Render Source Protection (footage, attached proxies, project file) for all output modules and logs.
/// 2. Duplicate output destination detection across queued items and across multiple output modules.
///
/// Returns a map `item_id -> refusal_reason` for every refused item. Valid queued items are omitted
/// from the map and may proceed to render.
pub fn check_queue_conflicts(project: &Project, base_dir: Option<&Path>) -> HashMap<u64, String> {
    let protected = project.protected_source_paths();
    let case_insensitive = default_case_insensitive();
    let mut cache = FolderCanonCache::new();
    let mut failures: HashMap<u64, String> = HashMap::new();
    let mut claimed_destinations: HashMap<String, (u64, PathBuf)> = HashMap::new();

    for item in &project.render_queue {
        if item.status != RenderStatus::Queued {
            continue;
        }
        let range = compute_item_frame_range(project, item);
        if let Err(reason) = check_item_against_sources(item, &protected, range, base_dir, case_insensitive, &mut cache) {
            failures.insert(item.id, reason);
            continue;
        }

        // Collect all destinations produced by this item and check for intra-item & inter-item duplicates.
        let mut item_keys: Vec<(String, PathBuf)> = Vec::new();
        let mut item_seen: HashSet<String> = HashSet::new();
        let mut dup_err: Option<String> = None;

        for om in &item.output_modules {
            let paths = expand_module_destinations(&om.output_path, om.format, range);
            for p in paths {
                let key = canonical_destination_key(&p, base_dir, case_insensitive, &mut cache);
                if !item_seen.insert(key.clone()) {
                    dup_err = Some(format!(
                        "Duplicate output destination '{}' within render queue item {}",
                        p.display(),
                        item.id
                    ));
                    break;
                }
                if let Some((prev_item_id, _)) = claimed_destinations.get(&key) {
                    dup_err = Some(format!(
                        "Duplicate output destination '{}': already claimed by queued item {prev_item_id}",
                        p.display()
                    ));
                    break;
                }
                item_keys.push((key, p));
            }
            if dup_err.is_some() {
                break;
            }
        }

        if let Some(reason) = dup_err {
            failures.insert(item.id, reason);
        } else {
            for (k, p) in item_keys {
                claimed_destinations.insert(k, (item.id, p));
            }
        }
    }

    failures
}

fn expand_module_destinations(path: &Path, format: OutputFormat, range: (u64, u64)) -> Vec<PathBuf> {
    if format.is_sequence() {
        (range.0..range.1).map(|f| format_sequence_frame_path(path, f)).collect()
    } else {
        vec![path.to_path_buf()]
    }
}

fn canonical_destination_key(
    path: &Path,
    base_dir: Option<&Path>,
    case_insensitive: bool,
    cache: &mut FolderCanonCache,
) -> String {
    let norm = normalize_path_lexical(path, base_dir);
    if let (Some(cp), Some(fname)) = (cache.canonical_parent(&norm), norm.file_name()) {
        return key_from_norm(&cp.join(fname), case_insensitive);
    }
    key_from_norm(&norm, case_insensitive)
}

/// Auto-numbers a default output path (`Main.mp4` -> `Main_1.mp4` -> `Main_2.mp4`) so it never
/// collides with any protected source, already-reserved queued path, or existing file on disk.
pub fn next_available_output_path(
    desired: &Path,
    protected: &[PathBuf],
    reserved: &[PathBuf],
    base_dir: Option<&Path>,
) -> PathBuf {
    let case_insensitive = default_case_insensitive();
    let mut cache = FolderCanonCache::new();
    let mut collides = |candidate: &Path| -> bool {
        if protected.iter().any(|p| paths_conflict_cached(candidate, p, base_dir, case_insensitive, &mut cache)) {
            return true;
        }
        if reserved.iter().any(|r| paths_conflict_cached(candidate, r, base_dir, case_insensitive, &mut cache)) {
            return true;
        }
        normalize_path_lexical(candidate, base_dir).exists()
    };

    if !collides(desired) {
        return desired.to_path_buf();
    }

    let parent = desired.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = desired.file_stem().and_then(|s| s.to_str()).unwrap_or("Output");
    let ext = desired.extension().and_then(|s| s.to_str());

    for n in 1u64..1_000_000 {
        let fname = match ext {
            Some(e) if !e.is_empty() => format!("{stem}_{n}.{e}"),
            _ => format!("{stem}_{n}"),
        };
        let candidate = if parent.as_os_str().is_empty() { PathBuf::from(fname) } else { parent.join(fname) };
        if !collides(&candidate) {
            return candidate;
        }
    }
    desired.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FootageItem, FootageKind, FrameRate, OutputModule, ProjectItem};

    #[test]
    fn source_protection_blocks_footage_proxy_project_and_logs_and_duplicates() {
        let mut proj = Project::new("Protected");
        proj.file_path = Some(PathBuf::from("/work/show/project.ecproj"));
        let comp_id = proj.create_comp("Main", 640, 360, FrameRate::FPS_24, 1.0);
        let mut foot = FootageItem::new(10, "Plate", "/work/show/plate.mp4", FootageKind::Video);
        foot.proxy_path = Some(PathBuf::from("/work/show/proxies/plate_proxy.mov"));
        proj.add_item(ProjectItem::Footage(foot));

        // 1. Direct footage overwrite via `..` traversal -> refused
        let item1 = RenderQueueItem::new(100, comp_id, "/work/show/sub/../plate.mp4", OutputFormat::H264Mp4);
        // 2. Proxy overwrite -> refused
        let item2 = RenderQueueItem::new(101, comp_id, "/work/show/proxies/plate_proxy.mov", OutputFormat::ProResMov);
        // 3. Log overwrites project file -> refused
        let mut item3 = RenderQueueItem::new(102, comp_id, "/work/show/out/valid1.mp4", OutputFormat::H264Mp4);
        item3.log_path = Some(PathBuf::from("/work/show/project.ecproj"));
        // 4. Valid item
        let item4 = RenderQueueItem::new(103, comp_id, "/work/show/out/final.mp4", OutputFormat::H264Mp4);
        // 5. Duplicate destination with item 4 -> refused
        let item5 = RenderQueueItem::new(104, comp_id, "/work/show/out/./final.mp4", OutputFormat::H264Mp4);

        proj.render_queue = vec![item1, item2, item3, item4, item5];
        let conflicts = check_queue_conflicts(&proj, None);
        assert!(conflicts.contains_key(&100));
        assert!(conflicts.contains_key(&101));
        assert!(conflicts.contains_key(&102));
        assert!(!conflicts.contains_key(&103));
        assert!(conflicts.contains_key(&104));
    }

    #[test]
    fn auto_numbering_and_sequence_formatting() {
        let protected = vec![PathBuf::from("/tmp/rfx_auto_test/Main.mp4")];
        let reserved = vec![PathBuf::from("/tmp/rfx_auto_test/Main_1.mp4")];
        let next = next_available_output_path(Path::new("/tmp/rfx_auto_test/Main.mp4"), &protected, &reserved, None);
        assert_eq!(next, PathBuf::from("/tmp/rfx_auto_test/Main_2.mp4"));

        assert_eq!(
            format_sequence_frame_path(Path::new("/out/shot_[####].exr"), 42),
            PathBuf::from("/out/shot_0042.exr")
        );
        assert_eq!(
            format_sequence_frame_path(Path::new("/out/shot.png"), 7),
            PathBuf::from("/out/shot_0007.png")
        );

        // Dynamic folder sequence > 100,000 frames must be refused
        let mut proj = Project::new("HugeSeq");
        let comp_id = proj.create_comp("Main", 16, 16, FrameRate::FPS_30, 1.0);
        let mut om = OutputModule::lossless_png_sequence();
        om.output_path = PathBuf::from("/out/frame_[######]/img.png");
        let mut item = RenderQueueItem::new(1, comp_id, "/out/frame_[######]/img.png", OutputFormat::PngSequence);
        item.output_modules = vec![om];
        assert!(check_item_source_protection(&proj, &item, (0, 100_005), None).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_parent_directory_is_caught_by_source_protection() {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!("rfx_rq_sym_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let real_dir = base.join("real");
        let link_dir = base.join("alias");
        fs::create_dir_all(&real_dir).unwrap();
        symlink(&real_dir, &link_dir).unwrap();

        assert!(paths_conflict(&real_dir.join("clip.mp4"), &link_dir.join("clip.mp4"), None, false));
        let _ = fs::remove_dir_all(&base);
    }
}
