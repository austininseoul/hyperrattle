use std::path::{Path, PathBuf};
use std::process::Command;

use hyperframes_bridge::{ExportFormat, compile_html_to_project};
use hyperframes_server::render::{RenderRequest, render_options, render_project};
use hyperframes_server::{HfError, store};
use rattlefx_engine::gpu::adapter_info;
use serde_json::{Value, json};

use crate::cli::{BrowserArgs, VerifyArgs};
use crate::output::{CmdResult, Report};

/// Longest tail of a failed step's output that is reported.
const OUTPUT_LIMIT: usize = 4000;

fn on_path(name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(&file)).find(|p| p.is_file())
}

/// The nearest ancestor of the working directory, else of the binary, that has `verification/`.
fn find_repo() -> Option<PathBuf> {
    [std::env::current_dir().ok(), std::env::current_exe().ok()]
        .iter()
        .flatten()
        .flat_map(|p| p.ancestors())
        .find(|p| p.join("verification").is_dir())
        .map(Path::to_path_buf)
}

/// `antt` and the Rattle checkout, looked up the way `tools/verify-antt.sh` does.
fn antt(repo: Option<&Path>) -> (Option<PathBuf>, Option<PathBuf>) {
    let upstream = std::env::var_os("RATTLE_UPSTREAM")
        .map(PathBuf::from)
        .or_else(|| repo.map(|r| r.join("../rattle-upstream")))
        .filter(|p| p.is_dir());
    let program = match std::env::var_os("ANTT") {
        Some(p) => Some(PathBuf::from(p)).filter(|p| p.is_file()),
        None => upstream
            .as_ref()
            .map(|u| u.join("antt/target/release/antt"))
            .filter(|p| p.is_file())
            .or_else(|| on_path("antt")),
    };
    (program, upstream)
}

/// Public non-`abbrev` declarations of the suites; `All` and `Lib` only re-export.
fn count_theorems(repo: &Path) -> Option<usize> {
    let mut count = 0;
    for entry in std::fs::read_dir(repo.join("verification/src")).ok()?.flatten() {
        let name = entry.file_name();
        if name == "All.antt" || name == "Lib.antt" || !name.to_string_lossy().ends_with(".antt") {
            continue;
        }
        let text = std::fs::read_to_string(entry.path()).ok()?;
        count += text.lines().filter(|l| l.starts_with("pub ")).count();
    }
    Some(count)
}

/// What can be observed about verification without running a checker.
pub fn verification_status() -> (Value, String) {
    let repo = find_repo();
    let theorems = repo.as_deref().and_then(count_theorems);
    let checker = if antt(repo.as_deref()).0.is_some() {
        Some("antt")
    } else {
        on_path("rattle").map(|_| "rattle")
    };
    let status = if repo.is_some() { "not-checked" } else { "unavailable" };
    let text = match theorems {
        Some(n) => format!(
            "not checked: {n} theorems declared, checker {}; run `hyperframes verify`",
            checker.unwrap_or("not installed")
        ),
        None => "unavailable: no checkout with verification/ found".to_string(),
    };
    let mut body = json!({ "status": status, "checker": checker });
    if let Some(n) = theorems {
        body["theorems"] = json!(n);
    }
    (body, text)
}

struct Check {
    name: String,
    ok: bool,
    required: bool,
    detail: String,
    hint: Option<&'static str>,
}

fn check(name: impl Into<String>, required: bool, result: Result<String, String>) -> Check {
    let (ok, detail) = match result {
        Ok(d) => (true, d),
        Err(d) => (false, d),
    };
    Check { name: name.into(), ok, required, detail, hint: None }
}

/// Renders a 64x64, two-frame composition in every pure-Rust format.
fn engine_checks(checks: &mut Vec<Check>) {
    let html = "<!doctype html><html><body><div id=\"root\" data-composition-id=\"main\" data-width=\"64\" \
                data-height=\"64\" data-duration=\"1\" data-fps=\"30\"></div></body></html>";
    let project = compile_html_to_project(html, None).map_err(|e| e.message).and_then(|(_, mut p)| {
        let comp = p.active_comp_mut().ok_or("The compiled project has no composition")?;
        (comp.width, comp.height, comp.duration) = (64, 64, 2.0 / 30.0);
        Ok(p)
    });
    for (name, format) in [
        ("engine-render", ExportFormat::Png),
        ("encoder-jpeg", ExportFormat::Jpeg),
        ("encoder-exr", ExportFormat::Exr),
        ("encoder-h264", ExportFormat::Mp4H264),
        ("encoder-hevc", ExportFormat::Mp4Hevc),
        ("encoder-av1", ExportFormat::Mp4Av1),
        ("encoder-prores", ExportFormat::MovProRes),
        ("encoder-webm", ExportFormat::WebmVp9),
        ("encoder-gif", ExportFormat::Gif),
    ] {
        let result = project.clone().and_then(|p| {
            let mut req = RenderRequest::new(format);
            req.options = render_options(1.0, "draft", "cpu").map_err(|e| e.message)?;
            let out = render_project(&p, &req).map_err(|e| e.message)?;
            if out.bytes.is_empty() {
                return Err("The encoder returned no data".to_string());
            }
            Ok(format!("{} frame(s), {} bytes", out.frames, out.bytes.len()))
        });
        checks.push(check(name, true, result));
    }
}

pub fn browser(_a: &BrowserArgs) -> CmdResult {
    Ok(Report::new(
        json!({
            "browser": "native",
            "required": false,
            "path": Value::Null,
            "engine": "hyperrattle",
        }),
        "native (no browser required)",
    ))
}

pub fn doctor() -> CmdResult {
    let mut checks = Vec::new();
    engine_checks(&mut checks);
    checks.push(check(
        "gpu",
        false,
        adapter_info()
            .map(|g| format!("{g:?}"))
            .ok_or_else(|| "No GPU adapter; rendering uses the CPU".to_string()),
    ));
    let mut bridge = check(
        "bridge",
        false,
        if store::bridge_can_patch() {
            Ok("hyperframes-bridge parses and patches HTML".to_string())
        } else {
            Err("This build's hyperframes-bridge is a stub: HTML is not parsed into elements, and patch and add \
                 fail with bridge-unavailable"
                .to_string())
        },
    );
    if !bridge.ok {
        bridge.hint = Some("Rebuild with the full hyperframes-bridge");
    }
    checks.push(bridge);
    let repo = find_repo();
    for (name, found) in [("antt", antt(repo.as_deref()).0), ("rattle", on_path("rattle"))] {
        let mut c = check(
            name,
            false,
            found.map(|p| p.display().to_string()).ok_or_else(|| "Not installed (optional)".to_string()),
        );
        if !c.ok {
            c.hint = Some("Only needed for `hyperframes verify`");
        }
        checks.push(c);
    }
    checks.push(check("external-tools", false, Ok("FFmpeg and Chrome are not needed".to_string())));

    let failed = checks.iter().any(|c| c.required && !c.ok);
    let text: Vec<String> = checks
        .iter()
        .map(|c| {
            let mark = match (c.ok, c.required) {
                (true, _) => "ok",
                (false, true) => "FAIL",
                (false, false) => "missing",
            };
            format!("{mark:<8}{:<16}{}", c.name, c.detail)
        })
        .collect();
    let body: Vec<Value> = checks
        .into_iter()
        .map(|c| {
            let mut v = json!({ "name": c.name, "ok": c.ok, "required": c.required, "detail": c.detail });
            if let Some(hint) = c.hint {
                v["hint"] = json!(hint);
            }
            v
        })
        .collect();
    Ok(Report::new(json!({ "checks": body }), text.join("\n")).failed_if(failed))
}

/// Runs a step, or skips it with the reason it cannot run.
fn step(name: &'static str, command: Result<Command, String>) -> (&'static str, &'static str, String) {
    let mut command = match command {
        Ok(c) => c,
        Err(reason) => return (name, "skipped", reason),
    };
    match command.output() {
        Ok(out) if out.status.success() => (name, "passed", format!("{command:?}")),
        Ok(out) => {
            let all = [out.stdout, out.stderr].concat();
            let all = String::from_utf8_lossy(&all);
            let skip = all.chars().count().saturating_sub(OUTPUT_LIMIT);
            let tail: String = all.chars().skip(skip).collect();
            (name, "failed", format!("{command:?}: {}\n{tail}", out.status))
        }
        Err(e) => (name, "failed", format!("Cannot run {command:?}: {e}")),
    }
}

fn command(program: &str, args: &[&str], repo: &Path) -> Result<Command, String> {
    let found = on_path(program).ok_or_else(|| format!("{program} is not installed"))?;
    let mut c = Command::new(found);
    c.args(args).current_dir(repo);
    Ok(c)
}

pub fn verify(a: &VerifyArgs) -> CmdResult {
    let repo = a
        .repo
        .clone()
        .or_else(find_repo)
        .filter(|r| r.join("verification").is_dir())
        .ok_or_else(|| {
            HfError::new("not-found", "No HyperRattle checkout with verification/ found")
                .with_hint("Pass --repo <checkout>")
        })?;
    let has = |file: &str| repo.join(file).is_file();
    let mut steps = Vec::new();
    let absent = |file: &str| Err(format!("{file} is not in this checkout"));
    for (name, script) in [("proof-lint", "tools/check_proofs.py"), ("crate-integrity", "tools/check_crates.py")] {
        steps.push(step(name, if has(script) { command("python3", &[script], &repo) } else { absent(script) }));
    }
    let kernel = if has("tools/verify-antt.sh") {
        match antt(Some(&repo)) {
            (Some(program), Some(upstream)) if upstream.join("antt/lib/native").is_dir() => {
                let core = std::env::var_os("ANTT_CORE")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| program.with_file_name("antt-core"));
                if core.is_file() {
                    command("bash", &["tools/verify-antt.sh"], &repo).map(|mut c| {
                        c.env("ANTT", program).env("ANTT_CORE", core).env("RATTLE_UPSTREAM", upstream);
                        c
                    })
                } else {
                    Err(format!("antt-core is not installed ({})", core.display()))
                }
            }
            (None, _) => Err("antt is not installed".to_string()),
            _ => Err("No Rattle checkout with antt/lib; set RATTLE_UPSTREAM".to_string()),
        }
    } else {
        absent("tools/verify-antt.sh")
    };
    steps.push(step("antt-kernel", kernel));
    let vectors = "rust-engine/tests/verification_formulas.rs";
    let cargo_args = ["test", "-p", "rattlefx-engine", "--test", "verification_formulas"];
    steps.push(step("engine-vectors", if has(vectors) { command("cargo", &cargo_args, &repo) } else { absent(vectors) }));

    let named = |status: &str| steps.iter().filter(|s| s.1 == status).map(|s| s.0).collect::<Vec<_>>();
    let (passed, failed, unchecked) = (named("passed").len(), named("failed").len(), named("skipped"));
    let skipped = unchecked.len();
    let mut summary = format!("{passed} passed, {failed} failed, {skipped} skipped");
    if skipped > 0 {
        summary.push_str(&format!("; not verified: {}", unchecked.join(", ")));
    }
    if passed == 0 {
        summary.push_str("; nothing was verified");
    }
    let mut text: String = steps.iter().map(|(n, s, d)| format!("{s:<8}{n:<18}{d}\n")).collect();
    text.push_str(&summary);
    let steps: Vec<Value> =
        steps.iter().map(|(n, s, d)| json!({ "name": n, "status": s, "detail": d })).collect();
    let body = json!({
        "repo": repo.display().to_string(), "steps": steps,
        "passed": passed, "failed": failed, "skipped": skipped, "summary": summary,
    });
    Ok(Report::new(body, text).failed_if(failed > 0 || passed == 0))
}
