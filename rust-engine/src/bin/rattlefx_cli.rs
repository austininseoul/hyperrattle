//! RattleFX Command-Line Interface (`rattlefx-cli`).
//!
//! Subcommands:
//! - `new`           Create a new `.ecproj` project
//! - `showcase`      Build a flagship showcase (`title|particles|3d|lottie`) with optional still render
//! - `info`          Inspect a project file (comps, layers, effects, render queue)
//! - `commands`      List all 450+ registered commands
//! - `effects`       List/search all 308 built-in 32-bit float HDR effects
//! - `set`           Set a layer property value (optionally keyframed at `--time`)
//! - `get`           Read a layer property value at `--time`
//! - `exec`          Execute any engine command by ID with JSON `--params`
//! - `render`        Render a single frame (PNG/JPEG/EXR/TIFF/TGA/BMP/HDR) or execute render queue
//! - `export-lottie` Export a composition to Lottie JSON (`.json`) or dotLottie (`.lottie`)
//! - `import-lottie` Import a Lottie JSON or dotLottie file into a new `.ecproj`
//! - `script`        Run ExtendScript (`.jsx`) inline or from file
//! - `control`       Start the loopback-only authenticated TCP JSON-lines control server
//! - `mcp`           Start the JSON-RPC 2.0 MCP server over stdio
//!
//! Global confinement flags:
//! - `--automation-read-root <DIR>` (repeatable)
//! - `--automation-write-root <DIR>` (repeatable)
//! - `--json`

#![forbid(unsafe_code)]

use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use rattlefx_engine::commands::command_catalog_slice;
use rattlefx_engine::compositor::{RenderBackend, RenderOptions, RenderQuality};
use rattlefx_engine::control::start_control_server;
use rattlefx_engine::effects::effect_catalog;
use rattlefx_engine::export::{
    ExrWriteOptions, encode_bmp, encode_jpeg, encode_png, encode_radiance_hdr, encode_tga,
    encode_tiff, write_exr_frame,
};
use rattlefx_engine::io_policy::IoPolicy;
use rattlefx_engine::lottie::{
    export_comp_to_dotlottie, export_comp_to_lottie, import_dotlottie, import_lottie_json,
};
use rattlefx_engine::mcp::McpServer;
use rattlefx_engine::model::{FrameRate, OutputFormat, Project, RenderQueueItem};
use rattlefx_engine::session::{StudioSession, scale_image_max_side};
use rattlefx_engine::showcase::ShowcaseKind;


macro_rules! outln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        if let Err(e) = writeln!(std::io::stdout(), $($arg)*) {
            if e.kind() == std::io::ErrorKind::BrokenPipe {
                std::process::exit(0);
            }
            let _ = writeln!(std::io::stderr(), "error: failed to write stdout: {e}");
            std::process::exit(1);
        }
    }};
}

fn main() -> ExitCode {
    match run_cli(env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}

struct GlobalOpts {
    read_roots: Vec<PathBuf>,
    write_roots: Vec<PathBuf>,
    json_out: bool,
    unrestricted_mcp: bool,
}

fn parse_globals(raw: Vec<String>) -> Result<(GlobalOpts, Vec<String>), String> {
    let mut g = GlobalOpts {
        read_roots: Vec::new(),
        write_roots: Vec::new(),
        json_out: false,
        unrestricted_mcp: false,
    };
    let mut rest = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        match raw[i].as_str() {
            "--automation-read-root" | "--read-root" => {
                i += 1;
                let v = raw.get(i).ok_or("--automation-read-root requires a directory path")?;
                g.read_roots.push(PathBuf::from(v));
            }
            "--automation-write-root" | "--write-root" => {
                i += 1;
                let v = raw.get(i).ok_or("--automation-write-root requires a directory path")?;
                g.write_roots.push(PathBuf::from(v));
            }
            "--json" => g.json_out = true,
            "--unrestricted" => g.unrestricted_mcp = true,
            _ => rest.push(raw[i].clone()),
        }
        i += 1;
    }
    Ok((g, rest))
}

fn run_cli(raw_args: Vec<String>) -> Result<(), String> {
    let (globals, args) = parse_globals(raw_args)?;
    let Some(sub) = args.first().map(|s| s.as_str()) else {
        print_usage();
        return Ok(());
    };
    if matches!(sub, "-h" | "--help" | "help") {
        print_usage();
        return Ok(());
    }
    if matches!(sub, "-V" | "--version") {
        outln!("rattlefx-cli {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let io = IoPolicy::from_cli_roots(&globals.read_roots, &globals.write_roots)?;
    let rest = &args[1..];

    match sub {
        "new" => cmd_new(rest, &io, globals.json_out),
        "showcase" => cmd_showcase(rest, &io, globals.json_out),
        "info" => cmd_info(rest, &io, globals.json_out),
        "commands" => cmd_commands(rest, globals.json_out),
        "effects" => cmd_effects(rest, globals.json_out),
        "set" => cmd_set(rest, &io, globals.json_out),
        "get" => cmd_get(rest, &io, globals.json_out),
        "exec" => cmd_exec(rest, &io, globals.json_out),
        "render" => cmd_render(rest, &io, globals.json_out),
        "export-lottie" => cmd_export_lottie(rest, &io, globals.json_out),
        "import-lottie" => cmd_import_lottie(rest, &io, globals.json_out),
        "script" => cmd_script(rest, &io, globals.json_out),
        "control" => cmd_control(rest, &io),
        "mcp" => cmd_mcp(rest, &globals),
        "gpu" => cmd_gpu(globals.json_out),
        other => Err(format!("Unknown subcommand '{other}'. Run `rattlefx-cli --help` for usage.")),
    }
}

fn print_usage() {
    outln!(
        "RattleFX Engine CLI v{}\n\n\
         USAGE:\n  rattlefx-cli [GLOBAL FLAGS] <SUBCOMMAND> [ARGS]\n\n\
         GLOBAL FLAGS:\n  \
           --automation-read-root <DIR>   Confine file reads to DIR (repeatable)\n  \
           --automation-write-root <DIR>  Confine file writes to DIR (repeatable)\n  \
           --json                         Emit machine-readable JSON output\n\n\
         SUBCOMMANDS:\n  \
           new <OUT.ecproj> [--name N] [--width W] [--height H] [--fps F] [--duration S]\n  \
           showcase <title|particles|3d|lottie> --out <OUT.ecproj> [--render <IMG>] [--time S] [--max-side PX]\n  \
           info <PROJECT.ecproj>\n  \
           commands [--menu M] [--filter Q]\n  \
           effects [--category C] [--filter Q]\n  \
           set <PROJECT.ecproj> --layer L --prop PATH --value JSON [--time S] [--out OUT]\n  \
           get <PROJECT.ecproj> --layer L --prop PATH [--time S]\n  \
           exec <PROJECT.ecproj> <CMD_ID> [--params JSON] [--out OUT]\n  \
           render <PROJECT.ecproj> --out <PATH> [--comp C] [--time S] [--format FMT] [--max-side PX] [--queue]\n  \
           export-lottie <PROJECT.ecproj> --out <OUT.json|.lottie> [--comp C]\n  \
           import-lottie <IN.json|.lottie> --out <OUT.ecproj>\n  \
           script <PROJECT.ecproj> (--code JSX | --file SCRIPT.jsx) [--out OUT]\n  \
           control [--project FILE] [--port PORT] [--token-file PATH]\n  \
           mcp [--project FILE] [--read-root DIR] [--write-root DIR] [--unrestricted]",
        env!("CARGO_PKG_VERSION")
    );
}

fn flag_val<'a>(args: &'a [String], names: &[&str]) -> Option<&'a str> {
    let mut i = 0;
    while i < args.len() {
        if names.contains(&args[i].as_str()) {
            return args.get(i + 1).map(|s| s.as_str());
        }
        i += 1;
    }
    None
}

fn has_flag(args: &[String], names: &[&str]) -> bool {
    args.iter().any(|a| names.contains(&a.as_str()))
}

fn positional_args(args: &[String], value_flags: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if value_flags.contains(&a) {
            i += 2;
            continue;
        }
        if a.starts_with("--") {
            i += 1;
            continue;
        }
        out.push(args[i].clone());
        i += 1;
    }
    out
}

fn load_session(path: &str, io: &IoPolicy) -> Result<StudioSession, String> {
    let raw = io.read_to_string(path)?;
    let p = PathBuf::from(path);
    let mut proj = Project::load_ecproj_str_with_io(&raw, p.parent(), None, io)?;
    proj.file_path = Some(PathBuf::from(path));
    let mut sess = StudioSession::with_io(io.clone());
    sess.project = proj;
    Ok(sess)
}

fn save_session(sess: &StudioSession, path: &str) -> Result<PathBuf, String> {
    let content = sess.project.save_ecproj_str()?;
    sess.io.write_string(path, &content)
}

fn encode_still(frame: &rattlefx_engine::model::RenderFrame, ext: &str) -> Result<Vec<u8>, String> {
    match ext.to_ascii_lowercase().as_str() {
        "png" | "" => encode_png(&frame.color),
        "jpg" | "jpeg" => encode_jpeg(&frame.color, 92),
        "exr" => write_exr_frame(frame, &ExrWriteOptions::default()),
        "tif" | "tiff" => encode_tiff(&frame.color),
        "tga" => encode_tga(&frame.color, true),
        "bmp" => encode_bmp(&frame.color),
        "hdr" => encode_radiance_hdr(&frame.color),
        other => Err(format!("Unsupported still format '.{other}'")),
    }
}

fn cmd_new(args: &[String], io: &IoPolicy, json_out: bool) -> Result<(), String> {
    let pos = positional_args(args, &["--out", "-o", "--name", "--width", "--height", "--fps", "--duration"]);
    let out_path = flag_val(args, &["--out", "-o"])
        .map(String::from)
        .or_else(|| pos.first().cloned())
        .ok_or("new requires an output .ecproj path")?;
    let name = flag_val(args, &["--name"]).unwrap_or("Untitled Project");
    let width: u32 = flag_val(args, &["--width"]).map(|s| s.parse().map_err(|_| "Invalid --width")).transpose()?.unwrap_or(1920);
    let height: u32 = flag_val(args, &["--height"]).map(|s| s.parse().map_err(|_| "Invalid --height")).transpose()?.unwrap_or(1080);
    let fps: f64 = flag_val(args, &["--fps"]).map(|s| s.parse().map_err(|_| "Invalid --fps")).transpose()?.unwrap_or(30.0);
    let duration: f64 = flag_val(args, &["--duration"]).map(|s| s.parse().map_err(|_| "Invalid --duration")).transpose()?.unwrap_or(10.0);
    if !(1..=16_384).contains(&width)
        || !(1..=16_384).contains(&height)
        || (width as u64).saturating_mul(height as u64) > 67_108_864
    {
        return Err(format!("Invalid dimensions {width}x{height} (expected 1..=16384 and <=67M pixels)"));
    }
    if !fps.is_finite() || !(1.0..=240.0).contains(&fps) {
        return Err(format!("Invalid --fps {fps} (expected finite 1..=240)"));
    }
    if !duration.is_finite() || duration <= 0.0 || duration > 86_400.0 {
        return Err(format!("Invalid --duration {duration} (expected finite 0 < d <= 86400)"));
    }

    let mut sess = StudioSession::with_io(io.clone());
    sess.project = Project::new(name);
    sess.project.create_comp("Main", width, height, FrameRate::from_f64(fps), duration);
    sess.project.file_path = Some(PathBuf::from(&out_path));
    let written = save_session(&sess, &out_path)?;

    if json_out {
        outln!("{}", json!({ "path": written.display().to_string(), "summary": sess.summary_json() }));
    } else {
        outln!("Created {} ({}x{} @ {}fps, {}s)", written.display(), width, height, fps, duration);
    }
    Ok(())
}

fn parse_render_opts(args: &[String]) -> Result<RenderOptions, String> {
    let scale: f32 = flag_val(args, &["--scale"])
        .map(|s| s.parse().map_err(|_| "Invalid --scale (expected e.g. 1.0, 0.5, 0.25)"))
        .transpose()?
        .unwrap_or(1.0);
    let quality = match flag_val(args, &["--quality"]) {
        Some(q) => RenderQuality::from_str_name(q)
            .ok_or_else(|| format!("Unknown --quality '{q}' (expected: full, draft)"))?,
        None => RenderQuality::Full,
    };
    let backend = match flag_val(args, &["--backend"]) {
        Some(b) => RenderBackend::from_str_name(b)
            .ok_or_else(|| format!("Unknown --backend '{b}' (expected: auto, gpu, cpu)"))?,
        None => RenderBackend::Auto,
    };
    Ok(RenderOptions {
        resolution_scale: scale,
        quality,
        backend,
        ..RenderOptions::default()
    })
}

fn cmd_gpu(json_out: bool) -> Result<(), String> {
    let info = rattlefx_engine::gpu::adapter_info();
    let active = rattlefx_engine::gpu::active_backend();
    if json_out {
        outln!("{}", json!({
            "activeBackend": active.as_str(),
            "adapter": info,
        }));
    } else if let Some(a) = info {
        outln!(
            "GPU adapter: {} ({}, {}, hardware={})\nActive backend preference: {}",
            a.name, a.backend, a.device_type, a.is_hardware, active.as_str()
        );
    } else {
        outln!("GPU adapter: none detected (using CPU backend)\nActive backend preference: {}", active.as_str());
    }
    Ok(())
}

fn cmd_showcase(args: &[String], io: &IoPolicy, json_out: bool) -> Result<(), String> {
    let pos = positional_args(
        args,
        &["--out", "-o", "--render", "--time", "--max-side", "--scale", "--quality", "--backend"],
    );
    let kind_str = pos.first().map(|s| s.as_str()).ok_or("showcase requires kind: title|particles|3d|lottie")?;
    let kind = ShowcaseKind::from_name(kind_str)
        .ok_or_else(|| format!("Unknown showcase '{kind_str}' (expected: title, particles, 3d, lottie)"))?;
    let out_path = flag_val(args, &["--out", "-o"]).ok_or("showcase requires --out <OUT.ecproj>")?;
    let render_path = flag_val(args, &["--render"]);
    let time: f64 = flag_val(args, &["--time"])
        .map(|s| s.parse().map_err(|_| "Invalid --time"))
        .transpose()?
        .unwrap_or_else(|| kind.default_preview_time());
    let max_side: u32 = flag_val(args, &["--max-side"])
        .map(|s| s.parse().map_err(|_| "Invalid --max-side"))
        .transpose()?
        .unwrap_or(0);
    let render_opts = parse_render_opts(args)?;

    let mut sess = StudioSession::with_showcase(kind);
    sess.io = io.clone();
    sess.project.file_path = Some(PathBuf::from(out_path));
    let written = save_session(&sess, out_path)?;

    let mut rendered_info = Value::Null;
    if let Some(rpath) = render_path {
        let comp_id = sess.active_comp().ok_or("Showcase has no active comp")?.id;
        let mut frame = sess.render_frame_at(comp_id, time, &render_opts)?;
        if max_side > 0 {
            frame.color = scale_image_max_side(&frame.color, max_side);
        }
        let ext = Path::new(rpath).extension().and_then(|e| e.to_str()).unwrap_or("png");
        let bytes = encode_still(&frame, ext)?;
        let img_written = sess.io.write_bytes(rpath, &bytes)?;
        rendered_info = json!({
            "path": img_written.display().to_string(),
            "width": frame.color.width,
            "height": frame.color.height,
            "bytes": bytes.len(),
            "time": time,
        });
    }

    if json_out {
        outln!("{}", json!({
            "showcase": kind.slug(),
            "name": kind.display_name(),
            "projectPath": written.display().to_string(),
            "render": rendered_info,
        }));
    } else {
        outln!("Built showcase '{}' -> {}", kind.display_name(), written.display());
        if let Some(rp) = rendered_info.get("path").and_then(|v| v.as_str()) {
            outln!("Rendered frame at t={time:.2}s -> {rp}");
        }
    }
    Ok(())
}

fn cmd_info(args: &[String], io: &IoPolicy, json_out: bool) -> Result<(), String> {
    let path = args.first().ok_or("info requires <PROJECT.ecproj>")?;
    let sess = load_session(path, io)?;
    let summary = sess.summary_json();
    if json_out {
        outln!("{}", serde_json::to_string_pretty(&summary).unwrap_or_default());
    } else {
        outln!("Project: {} ({} bpc, {})", sess.project.name, sess.project.bits_per_channel, sess.project.color_space.name());
        for c in sess.project.comps() {
            outln!("  Comp [{}] '{}': {}x{} @ {}fps, {:.2}s, {} layers", c.id, c.name, c.width, c.height, c.frame_rate.as_f64(), c.duration, c.layers.len());
            for (i, l) in c.layers.iter().enumerate() {
                outln!("    #{} [uid={}] '{}' ({}, 3D={}, effects={}, masks={})", i + 1, l.uid, l.name, l.kind.name(), l.is_3d, l.effects.len(), l.masks.len());
            }
        }
    }
    Ok(())
}

fn cmd_commands(args: &[String], json_out: bool) -> Result<(), String> {
    let menu = flag_val(args, &["--menu"]).map(|s| s.to_ascii_lowercase());
    let filter = flag_val(args, &["--filter", "--query"]).map(|s| s.to_ascii_lowercase());
    let list: Vec<_> = command_catalog_slice()
        .iter()
        .filter(|c| {
            if let Some(ref m) = menu
                && !c.menu.to_ascii_lowercase().contains(m)
            {
                return false;
            }
            if let Some(ref f) = filter
                && !c.id.to_ascii_lowercase().contains(f)
                && !c.label.to_ascii_lowercase().contains(f)
            {
                return false;
            }
            true
        })
        .collect();
    let mut out = std::io::stdout().lock();
    let write_res = (|| -> std::io::Result<()> {
        use std::io::Write;
        if json_out {
            writeln!(out, "{}", serde_json::to_string_pretty(&list).unwrap_or_default())?;
        } else {
            writeln!(out, "RattleFX Commands ({} shown / {} total):", list.len(), command_catalog_slice().len())?;
            for c in list {
                writeln!(out, "  {:34} [{}] {}", c.id, c.menu, c.label)?;
            }
        }
        Ok(())
    })();
    if let Err(e) = write_res
        && e.kind() != std::io::ErrorKind::BrokenPipe
    {
        return Err(format!("stdout error: {e}"));
    }
    Ok(())
}

fn cmd_effects(args: &[String], json_out: bool) -> Result<(), String> {
    let cat = flag_val(args, &["--category"]).map(|s| s.to_ascii_lowercase());
    let filter = flag_val(args, &["--filter", "--query"]).map(|s| s.to_ascii_lowercase());
    let list: Vec<_> = effect_catalog()
        .iter()
        .filter(|e| {
            if let Some(ref c) = cat
                && !e.category.to_ascii_lowercase().contains(c)
            {
                return false;
            }
            if let Some(ref f) = filter
                && !e.id.to_ascii_lowercase().contains(f)
                && !e.name.to_ascii_lowercase().contains(f)
            {
                return false;
            }
            true
        })
        .collect();
    let mut out = std::io::stdout().lock();
    let write_res = (|| -> std::io::Result<()> {
        use std::io::Write;
        if json_out {
            let arr: Vec<Value> = list.iter().map(|e| json!({"id": e.id, "name": e.name, "category": e.category, "isAudio": e.is_audio, "params": e.params.len()})).collect();
            writeln!(out, "{}", serde_json::to_string_pretty(&arr).unwrap_or_default())?;
        } else {
            writeln!(out, "RattleFX Effects ({} shown / {} total):", list.len(), effect_catalog().len())?;
            for e in list {
                writeln!(out, "  {:34} [{}] {}", e.id, e.category, e.name)?;
            }
        }
        Ok(())
    })();
    if let Err(e) = write_res
        && e.kind() != std::io::ErrorKind::BrokenPipe
    {
        return Err(format!("stdout error: {e}"));
    }
    Ok(())
}

fn cmd_set(args: &[String], io: &IoPolicy, json_out: bool) -> Result<(), String> {
    let pos = positional_args(args, &["--layer", "--prop", "--value", "--time", "--out", "-o", "--comp"]);
    let proj_path = pos.first().ok_or("set requires <PROJECT.ecproj>")?;
    let layer = flag_val(args, &["--layer"]).ok_or("set requires --layer <LAYER>")?;
    let prop = flag_val(args, &["--prop"]).ok_or("set requires --prop <PATH>")?;
    let val_raw = flag_val(args, &["--value"]).ok_or("set requires --value <JSON>")?;
    let value: Value = serde_json::from_str(val_raw).unwrap_or_else(|_| Value::String(val_raw.to_string()));
    let time: Option<f64> = flag_val(args, &["--time"]).map(|s| s.parse().map_err(|_| "Invalid --time")).transpose()?;
    let out_path = flag_val(args, &["--out", "-o"]).unwrap_or(proj_path);

    let mut sess = load_session(proj_path, io)?;
    let mut p = json!({ "layer": layer, "path": prop, "value": value });
    if let Some(c) = flag_val(args, &["--comp"]) {
        p["comp"] = json!(c);
    }
    if let Some(t) = time {
        p["time"] = json!(t);
    }
    let res = sess.dispatch("prop.set", p)?;
    save_session(&sess, out_path)?;
    if json_out {
        outln!("{res}");
    } else {
        outln!("Updated {prop} on '{layer}' -> {out_path}");
    }
    Ok(())
}

fn cmd_get(args: &[String], io: &IoPolicy, json_out: bool) -> Result<(), String> {
    let pos = positional_args(args, &["--layer", "--prop", "--time", "--comp"]);
    let proj_path = pos.first().ok_or("get requires <PROJECT.ecproj>")?;
    let layer = flag_val(args, &["--layer"]).ok_or("get requires --layer <LAYER>")?;
    let prop = flag_val(args, &["--prop"]).ok_or("get requires --prop <PATH>")?;
    let time: Option<f64> = flag_val(args, &["--time"]).map(|s| s.parse().map_err(|_| "Invalid --time")).transpose()?;

    let mut sess = load_session(proj_path, io)?;
    let mut p = json!({ "layer": layer, "path": prop });
    if let Some(c) = flag_val(args, &["--comp"]) {
        p["comp"] = json!(c);
    }
    if let Some(t) = time {
        p["time"] = json!(t);
    }
    let res = sess.dispatch("prop.get", p)?;
    if json_out {
        outln!("{}", serde_json::to_string_pretty(&res).unwrap_or_default());
    } else {
        outln!("{}", res["value"]);
    }
    Ok(())
}

fn cmd_exec(args: &[String], io: &IoPolicy, json_out: bool) -> Result<(), String> {
    let pos = positional_args(args, &["--params", "--out", "-o"]);
    if pos.len() < 2 {
        return Err("exec requires <PROJECT.ecproj> <COMMAND_ID> [--params JSON] [--out OUT]".to_string());
    }
    let proj_path = &pos[0];
    let cmd_id = &pos[1];
    let params_str = flag_val(args, &["--params"]).unwrap_or("{}");
    let params: Value = serde_json::from_str(params_str).map_err(|e| format!("Invalid --params JSON: {e}"))?;
    let out_path = flag_val(args, &["--out", "-o"]);

    let mut sess = load_session(proj_path, io)?;
    let res = sess.dispatch(cmd_id, params)?;
    if let Some(op) = out_path {
        save_session(&sess, op)?;
    } else if sess.dirty {
        save_session(&sess, proj_path)?;
    }
    if json_out {
        outln!("{}", serde_json::to_string_pretty(&res).unwrap_or_default());
    } else {
        outln!("{res}");
    }
    Ok(())
}

fn cmd_render(args: &[String], io: &IoPolicy, json_out: bool) -> Result<(), String> {
    let pos = positional_args(
        args,
        &["--out", "-o", "--comp", "--time", "--format", "--max-side", "--scale", "--quality", "--backend"],
    );
    let proj_path = pos.first().ok_or("render requires <PROJECT.ecproj>")?;
    let out_path = flag_val(args, &["--out", "-o"]).ok_or("render requires --out <OUTPUT_PATH>")?;
    let comp_ref = flag_val(args, &["--comp"]).map(|s| json!(s));
    let time_opt: Option<f64> = flag_val(args, &["--time"]).map(|s| s.parse().map_err(|_| "Invalid --time")).transpose()?;
    let max_side: u32 = flag_val(args, &["--max-side"]).map(|s| s.parse().map_err(|_| "Invalid --max-side")).transpose()?.unwrap_or(0);
    let fmt_flag = flag_val(args, &["--format"]);
    let force_queue = has_flag(args, &["--queue"]);
    let render_opts = parse_render_opts(args)?;

    let mut sess = load_session(proj_path, io)?;
    let comp_id = sess.resolve_comp_id(comp_ref.as_ref())?;
    let ext = Path::new(out_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let is_still = !force_queue
        && fmt_flag.is_none()
        && matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "exr" | "tif" | "tiff" | "tga" | "bmp" | "hdr")
        && !out_path.contains('#');

    if is_still {
        let t = time_opt.unwrap_or(0.0);
        let mut frame = sess.render_frame_at(comp_id, t, &render_opts)?;
        if max_side > 0 {
            frame.color = scale_image_max_side(&frame.color, max_side);
        }
        let bytes = encode_still(&frame, &ext)?;
        let written = sess.io.write_bytes(out_path, &bytes)?;
        if json_out {
            outln!("{}", json!({
                "path": written.display().to_string(),
                "width": frame.color.width,
                "height": frame.color.height,
                "bytes": bytes.len(),
                "time": t,
            }));
        } else {
            outln!("Rendered {}x{} still at t={t:.2}s -> {} ({} bytes)", frame.color.width, frame.color.height, written.display(), bytes.len());
        }
        return Ok(());
    }

    // Video / sequence / audio render
    let fmt = if let Some(f) = fmt_flag {
        OutputFormat::from_name(f).ok_or_else(|| format!("Unknown --format '{f}'"))?
    } else {
        OutputFormat::from_name(&ext).unwrap_or(OutputFormat::H264Mp4)
    };
    if !force_queue && fmt == OutputFormat::H264Mp4 && max_side == 0 {
        let comp = sess
            .project
            .comp_by_id(comp_id)
            .ok_or_else(|| format!("Composition {comp_id} not found"))?;
        let fps = comp.frame_rate.as_f64().clamp(1.0, 240.0);
        let start = comp.work_area_start.max(0.0);
        let dur = comp.work_area_duration.max(1.0 / fps).min((comp.duration - start).max(1.0 / fps));
        let count = ((dur * fps - 1e-6).ceil() as usize).max(1);
        let times: Vec<f64> = (0..count).map(|i| start + i as f64 / fps).collect();
        let audio_clip = rattlefx_engine::model::AudioClip::silence(48_000, 2, dur);
        let (bytes, w, h, render_ms, encode_ms) = sess.render_mp4_h264_streaming_with_config(
            comp_id,
            &times,
            fps,
            Some(&audio_clip),
            &render_opts,
            &rattlefx_engine::export::VideoEncodeConfig::default(),
            None,
        )?;
        let written = sess.io.write_bytes(out_path, &bytes)?;
        if json_out {
            outln!("{}", json!({
                "path": written.display().to_string(),
                "width": w,
                "height": h,
                "frames": count,
                "bytes": bytes.len(),
                "renderMs": render_ms,
                "encodeMs": encode_ms,
            }));
        } else {
            outln!("Rendered {count} frames ({w}x{h}) -> {} ({} bytes, render {render_ms:.1}ms, encode {encode_ms:.1}ms)", written.display(), bytes.len());
        }
        return Ok(());
    }
    let resolved = sess.io.check_write(out_path)?;
    sess.project.render_queue.clear();
    let item_id = sess.project.alloc_uid();
    sess.project.render_queue.push(RenderQueueItem::new(item_id, comp_id, resolved, fmt));
    let summary = sess.dispatch("renderQueue.render", json!({ "allowMissing": true }))?;
    if json_out {
        outln!("{}", serde_json::to_string_pretty(&summary).unwrap_or_default());
    } else {
        outln!("Render queue finished: {summary}");
    }
    Ok(())
}

fn cmd_export_lottie(args: &[String], io: &IoPolicy, json_out: bool) -> Result<(), String> {
    let pos = positional_args(args, &["--out", "-o", "--comp"]);
    let proj_path = pos.first().ok_or("export-lottie requires <PROJECT.ecproj>")?;
    let out_path = flag_val(args, &["--out", "-o"]).ok_or("export-lottie requires --out <OUT.json|.lottie>")?;
    let sess = load_session(proj_path, io)?;
    let comp_ref = flag_val(args, &["--comp"]).map(|s| json!(s));
    let comp_id = sess.resolve_comp_id(comp_ref.as_ref())?;
    let comp = sess.project.comp_by_id(comp_id).ok_or("Composition not found")?;

    let is_dot = out_path.to_ascii_lowercase().ends_with(".lottie");
    if is_dot {
        let (bytes, warnings) = export_comp_to_dotlottie(comp, Some(&sess.project))?;
        let written = sess.io.write_bytes(out_path, &bytes)?;
        if json_out {
            outln!("{}", json!({ "path": written.display().to_string(), "bytes": bytes.len(), "warnings": warnings }));
        } else {
            outln!("Exported dotLottie -> {} ({} bytes)", written.display(), bytes.len());
        }
    } else {
        let rep = export_comp_to_lottie(comp, Some(&sess.project));
        let written = sess.io.write_string(out_path, &rep.json)?;
        if json_out {
            outln!("{}", json!({ "path": written.display().to_string(), "bytes": rep.json.len(), "warnings": rep.warnings }));
        } else {
            outln!("Exported Lottie JSON -> {} ({} bytes)", written.display(), rep.json.len());
        }
    }
    Ok(())
}

fn cmd_import_lottie(args: &[String], io: &IoPolicy, json_out: bool) -> Result<(), String> {
    let pos = positional_args(args, &["--out", "-o"]);
    let in_path = pos.first().ok_or("import-lottie requires <IN.json|.lottie>")?;
    let out_path = flag_val(args, &["--out", "-o"]).ok_or("import-lottie requires --out <OUT.ecproj>")?;

    let bytes = io.read_bytes(in_path)?;
    let mut sess = StudioSession::with_io(io.clone());
    sess.project = Project::new("Imported Lottie");
    let rep = if in_path.to_ascii_lowercase().ends_with(".lottie") {
        import_dotlottie(&bytes, 1)?
    } else {
        let text = String::from_utf8(bytes).map_err(|e| format!("Invalid UTF-8 Lottie JSON: {e}"))?;
        import_lottie_json(&text, 1)?
    };
    let comp_name = rep.comp.name.clone();
    let layer_count = rep.comp.layers.len();
    for pc in rep.precomps {
        sess.project.add_comp(pc);
    }
    let cid = sess.project.add_comp(rep.comp);
    sess.project.active_comp_id = Some(cid);
    let written = save_session(&sess, out_path)?;
    if json_out {
        outln!("{}", json!({ "path": written.display().to_string(), "compName": comp_name, "layerCount": layer_count, "warnings": rep.warnings }));
    } else {
        outln!("Imported Lottie '{}' ({} layers) -> {}", comp_name, layer_count, written.display());
    }
    Ok(())
}

fn cmd_script(args: &[String], io: &IoPolicy, json_out: bool) -> Result<(), String> {
    let pos = positional_args(args, &["--code", "--file", "--out", "-o"]);
    let proj_path = pos.first().ok_or("script requires <PROJECT.ecproj>")?;
    let out_path = flag_val(args, &["--out", "-o"]);
    let mut sess = load_session(proj_path, io)?;

    let res = if let Some(code) = flag_val(args, &["--code"]) {
        sess.dispatch("script.run", json!({ "code": code }))?
    } else if let Some(file) = flag_val(args, &["--file"]) {
        sess.dispatch("script.runFile", json!({ "path": file }))?
    } else {
        return Err("script requires --code <JSX> or --file <SCRIPT.jsx>".to_string());
    };

    if let Some(op) = out_path {
        save_session(&sess, op)?;
    }
    if json_out {
        outln!("{}", serde_json::to_string_pretty(&res).unwrap_or_default());
    } else {
        outln!("{res}");
    }
    Ok(())
}

fn cmd_control(args: &[String], io: &IoPolicy) -> Result<(), String> {
    let port: u16 = flag_val(args, &["--port"]).map(|s| s.parse().map_err(|_| "Invalid --port")).transpose()?.unwrap_or(0);
    let token_file = flag_val(args, &["--token-file"]).map(PathBuf::from);
    let sess = if let Some(proj) = flag_val(args, &["--project"]) {
        load_session(proj, io)?
    } else {
        StudioSession::with_io(io.clone())
    };
    let handle = start_control_server(Arc::new(Mutex::new(sess)), port, token_file)?;
    outln!(
        "{}",
        json!({
            "listening": handle.addr.to_string(),
            "tokenFile": handle.token_path.as_ref().map(|p| p.display().to_string()),
        })
    );
    // Park until stdin closes
    let mut sink = String::new();
    let _ = std::io::stdin().read_line(&mut sink);
    drop(handle);
    Ok(())
}

fn cmd_mcp(args: &[String], globals: &GlobalOpts) -> Result<(), String> {
    let io = if globals.unrestricted_mcp {
        IoPolicy::unrestricted()
    } else if !globals.read_roots.is_empty() || !globals.write_roots.is_empty() {
        IoPolicy::with_roots(&globals.read_roots, &globals.write_roots)?
    } else {
        // Confined by default when running MCP without explicit roots
        IoPolicy::with_roots(&[], &[])?
    };

    let sess = if let Some(proj) = flag_val(args, &["--project"]) {
        load_session(proj, &io)?
    } else {
        StudioSession::with_io(io)
    };
    let mut server = McpServer::new(sess);
    server.run_stdio().map_err(|e| format!("MCP stdio error: {e}"))
}
