use std::io::Write;
use std::net::IpAddr;
use std::num::{NonZeroUsize, ParseFloatError};
use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;

use clap::error::ErrorKind;
use clap::{ArgAction, Args, Parser, Subcommand, ValueEnum};
use serde_json::json;

use crate::output::{EXIT_USAGE, Report, emit, exit_code, usage_error};
use crate::{commands, mcp};

/// Render, inspect and edit HyperFrames HTML video projects natively: no browser, no FFmpeg.
#[derive(Debug, Parser)]
#[command(name = "hyperframes", version, propagate_version = true, arg_required_else_help = true)]
pub struct Cli {
    /// Print one JSON document on stdout
    #[arg(long, global = true, default_value_t = false, default_missing_value = "true", num_args = 0..=1, require_equals = true, action = ArgAction::Set, hide_default_value = true, hide_possible_values = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Create a project: index.html, frame.md, assets/ and .mcp.json
    Init(InitArgs),
    /// Report composition errors with line, column and fix hint
    #[command(visible_aliases = ["lint", "validate"])]
    Check(CheckArgs),
    /// Show dimensions, timing, variables, effects and verification status
    Info(PathArg),
    /// List track lanes with their clips, keyframes and effects
    Timeline(PathArg),
    /// Render to a video, image or Lottie file
    Render(RenderArgs),
    /// Render several times to PNG files and a labelled contact sheet
    Snapshot(SnapshotArgs),
    /// Search the effect and preset catalog
    Effects(EffectsArgs),
    /// Search the engine command catalog
    Commands(CommandsArgs),
    /// Run an engine command on a project and save the result
    Exec(ExecArgs),
    /// Apply HTML patch operations to a composition
    Patch(PatchArgs),
    /// Insert a block from the built-in catalog
    Add(AddArgs),
    /// Export a composition to Lottie (.json or .lottie)
    ExportLottie(ExportLottieArgs),
    /// Convert a Lottie file to HTML or .ecproj
    ImportLottie(ConvertArgs),
    /// Convert an After Effects project (.aep, .aepx) to HTML or .ecproj
    ImportAep(ConvertArgs),
    /// Convert between .html and .ecproj
    Convert(ConvertArgs),
    /// Serve the live Web Studio for a project
    Preview(PreviewArgs),
    /// Report browser requirement (HyperRattle renders natively without a browser)
    Browser(BrowserArgs),
    /// Check the engine, GPU, encoders and optional verifiers
    Doctor,
    /// Run the formal verification and integrity checks
    Verify(VerifyArgs),
    /// Run the MCP server on stdio
    Mcp(McpArgs),
}

const MIN_DIMENSION: u32 = 16;
const MAX_DIMENSION: u32 = 16384;

const RESOLUTION_PRESETS: &[(&str, (u32, u32))] = &[
    ("landscape", (1920, 1080)),
    ("landscape-1080p", (1920, 1080)),
    ("1080p", (1920, 1080)),
    ("landscape-4k", (3840, 2160)),
    ("4k", (3840, 2160)),
    ("uhd", (3840, 2160)),
    ("portrait", (1080, 1920)),
    ("portrait-1080p", (1080, 1920)),
    ("portrait-4k", (2160, 3840)),
    ("square", (1080, 1080)),
    ("1080p-square", (1080, 1080)),
    ("square-4k", (2160, 2160)),
    ("4k-square", (2160, 2160)),
    ("720p", (1280, 720)),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolutionPreset {
    pub width: u32,
    pub height: u32,
}

impl FromStr for ResolutionPreset {
    type Err = String;

    fn from_str(spec: &str) -> Result<Self, Self::Err> {
        let trimmed = spec.trim();
        if let Some(&(_, (width, height))) =
            RESOLUTION_PRESETS.iter().find(|(name, _)| name.eq_ignore_ascii_case(trimmed))
        {
            return Ok(Self { width, height });
        }
        let Some((w_str, h_str)) = trimmed.split_once(['x', 'X']) else {
            return Err(format!(
                "Unknown resolution '{spec}'; use landscape, landscape-4k, portrait, portrait-4k, square, 720p, or <W>x<H>"
            ));
        };
        let (Ok(width), Ok(height)) = (w_str.parse::<u32>(), h_str.parse::<u32>()) else {
            return Err(format!("Invalid resolution '{spec}'; expected <W>x<H> with integer dimensions"));
        };
        if !(MIN_DIMENSION..=MAX_DIMENSION).contains(&width) || !(MIN_DIMENSION..=MAX_DIMENSION).contains(&height) {
            return Err(format!(
                "Resolution {width}x{height} out of range; dimensions must be {MIN_DIMENSION}..={MAX_DIMENSION}"
            ));
        }
        Ok(Self { width, height })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum BrowserAction {
    Path,
    Ensure,
}

#[derive(Debug, Args)]
pub struct BrowserArgs {
    #[arg(value_enum)]
    pub action: Option<BrowserAction>,
}

#[derive(Debug, Args)]
pub struct PathArg {
    /// Project directory, .html or .ecproj file
    #[arg(default_value = ".")]
    pub path: PathBuf,
    /// Composition name or numeric ID to select inside a multi-comp .ecproj
    #[arg(long)]
    pub comp: Option<String>,
}

#[derive(Debug, Args)]
pub struct CheckArgs {
    /// Project directory or .html file
    #[arg(default_value = ".")]
    pub path: PathBuf,
    /// Upstream CLI compatibility flag; checks always evaluate fresh source
    #[arg(long)]
    pub no_cache: bool,
    /// Fail on warnings as well as errors
    #[arg(long)]
    pub strict: bool,
    /// Include info-level findings in output
    #[arg(long)]
    pub verbose: bool,
    /// Upstream CLI compatibility flag: timeline sample count
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    pub samples: Option<u32>,
    /// Upstream CLI compatibility flag: comma-separated sample timestamps in seconds
    #[arg(long, value_delimiter = ',', value_parser = seconds, allow_hyphen_values = true)]
    pub at: Vec<f64>,
    /// Upstream CLI compatibility flag: sample tween transition boundaries
    #[arg(long)]
    pub at_transitions: bool,
    /// Skip low-contrast warnings
    #[arg(long)]
    pub no_contrast: bool,
    /// Upstream CLI compatibility flag: capture check snapshots
    #[arg(long)]
    pub snapshots: bool,
    /// Upstream CLI compatibility flag: enable frame checks
    #[arg(long)]
    pub frame_check: bool,
    /// Upstream CLI compatibility flag: streaming low-memory mode
    #[arg(long)]
    pub low_memory_mode: bool,
    /// Upstream CLI compatibility flag: overflow pixel tolerance
    #[arg(long)]
    pub tolerance: Option<f64>,
    /// Upstream CLI compatibility flag: timeout in milliseconds
    #[arg(long)]
    pub timeout: Option<f64>,
    /// Upstream CLI compatibility flag: worker count
    #[arg(long)]
    pub workers: Option<NonZeroUsize>,
    /// Upstream CLI compatibility flag: caption zone specification
    #[arg(long)]
    pub caption_zone: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Template {
    Launch,
    Vertical,
    #[value(name = "vfx-3d")]
    Vfx3d,
    Chart,
    Blank,
}

#[derive(Debug, Args)]
pub struct InitArgs {
    #[arg(default_value = ".")]
    pub dir: PathBuf,
    #[arg(long, visible_alias = "example", value_enum, default_value = "blank")]
    pub template: Template,
    /// Resolution preset (landscape, landscape-4k, portrait, portrait-4k, square, 720p) or <W>x<H>
    #[arg(long)]
    pub resolution: Option<ResolutionPreset>,
    #[arg(long, value_parser = clap::value_parser!(u32).range(i64::from(MIN_DIMENSION)..=i64::from(MAX_DIMENSION)))]
    pub width: Option<u32>,
    #[arg(long, value_parser = clap::value_parser!(u32).range(i64::from(MIN_DIMENSION)..=i64::from(MAX_DIMENSION)))]
    pub height: Option<u32>,
    #[arg(long, allow_negative_numbers = true)]
    pub fps: Option<f64>,
    /// Seconds
    #[arg(long, allow_negative_numbers = true)]
    pub duration: Option<f64>,
    /// Upstream CLI compatibility flag: workflow skill attribution
    #[arg(long)]
    pub skill: Option<String>,
    /// Upstream CLI compatibility flag: skip interactive prompts
    #[arg(long)]
    pub non_interactive: bool,
    /// Do not write .mcp.json
    #[arg(long)]
    pub no_mcp: bool,
    /// Overwrite existing project files
    #[arg(long)]
    pub force: bool,
}

/// Maps the quality names of the reference CLI; `render_options` checks the rest.
fn quality_name(name: &str) -> Result<String, std::convert::Infallible> {
    let reference = ["looks", "standard", "delivery", "high"].iter().any(|n| name.eq_ignore_ascii_case(n));
    Ok(if reference { "full" } else { name }.to_string())
}

/// Allows the space in a list such as `0, 0.5`.
fn seconds(text: &str) -> Result<f64, ParseFloatError> {
    text.trim().parse()
}

#[derive(Debug, Args)]
pub struct QualityArgs {
    /// Resolution scale: 1.0, 0.5 or 0.25
    #[arg(long, default_value_t = 1.0, allow_negative_numbers = true)]
    pub scale: f64,
    /// draft or full; looks, standard, delivery and high mean full
    #[arg(long, short, default_value = "full", value_parser = quality_name)]
    pub quality: String,
    /// auto, gpu or cpu
    #[arg(long, default_value = "auto")]
    pub backend: String,
}

#[derive(Debug, Args)]
pub struct RenderArgs {
    /// Project directory, .html or .ecproj file
    #[arg(default_value = ".")]
    pub path: PathBuf,
    /// Composition HTML file to render (resolved against path if relative)
    #[arg(long, short = 'c')]
    pub composition: Option<PathBuf>,
    /// Composition name or numeric ID to select inside a multi-comp .ecproj
    #[arg(long)]
    pub comp: Option<String>,
    #[arg(long, short)]
    pub output: Option<PathBuf>,
    /// h264 (or mp4), hevc, av1, prores (or mov), webm, gif, exr, png, jpeg or lottie; default: from the output extension, else h264
    #[arg(long)]
    pub format: Option<String>,
    /// Output resolution preset (landscape, landscape-4k, portrait, portrait-4k, square, 720p) or <W>x<H>
    #[arg(long)]
    pub resolution: Option<ResolutionPreset>,
    /// Still formats: seconds
    #[arg(long, allow_negative_numbers = true)]
    pub time: Option<f64>,
    /// Video formats: first second
    #[arg(long, allow_negative_numbers = true)]
    pub start: Option<f64>,
    /// Video formats: end second, exclusive
    #[arg(long, allow_negative_numbers = true)]
    pub end: Option<f64>,
    /// Video formats: frames per second (default: the composition's)
    #[arg(long, short, allow_negative_numbers = true)]
    pub fps: Option<f64>,
    /// Constant Rate Factor for compressed video (0..51, lower is higher quality; default: 23)
    #[arg(long)]
    pub crf: Option<f32>,
    /// Target video bitrate in kbps (overrides --crf when set)
    #[arg(long)]
    pub bitrate: Option<u32>,
    /// Encoder speed/quality preset: speed, balanced or quality
    #[arg(long, default_value = "balanced")]
    pub preset: String,
    /// Emit all-IDR intra-only H.264 frames (fast, larger file)
    #[arg(long)]
    pub intra_only: bool,
    /// Upstream CLI compatibility flag: worker count (>= 1)
    #[arg(long)]
    pub workers: Option<NonZeroUsize>,
    /// Upstream CLI compatibility flag: workflow skill attribution
    #[arg(long)]
    pub skill: Option<String>,
    /// Run lint before rendering and fail if any lint errors are present
    #[arg(long)]
    pub strict: bool,
    /// Upstream CLI compatibility flag: HyperRattle always streams frames in bounded memory
    #[arg(long)]
    pub low_memory_mode: bool,
    #[command(flatten)]
    pub quality: QualityArgs,
}

#[derive(Debug, Args)]
pub struct SnapshotArgs {
    /// Project directory, .html or .ecproj file
    #[arg(default_value = ".")]
    pub path: PathBuf,
    /// Composition name or numeric ID to select inside a multi-comp .ecproj
    #[arg(long)]
    pub comp: Option<String>,
    /// Comma-separated seconds
    // `allow_negative_numbers` does not know lists such as `-1,0`.
    #[arg(long, visible_alias = "time", value_delimiter = ',', value_parser = seconds, allow_hyphen_values = true, conflicts_with = "count")]
    pub at: Vec<f64>,
    /// Number of evenly spread frames (default 5)
    #[arg(long, visible_alias = "frames", value_parser = clap::value_parser!(u32).range(1..=100))]
    pub count: Option<u32>,
    /// Contact sheet file (default: <out-dir>/contact-sheet.png)
    #[arg(long)]
    pub contact_sheet: Option<PathBuf>,
    /// Directory for the frames (default: snapshots/ in the project)
    #[arg(long, short = 'o', visible_alias = "output")]
    pub out_dir: Option<PathBuf>,
    /// Upstream CLI compatibility flag: omit automatic final frame and skip contact sheet when capturing one explicit --at frame
    #[arg(long)]
    pub no_end: bool,
    /// Upstream CLI compatibility flag: selector or x,y,w,h zoom region
    #[arg(long)]
    pub zoom: Option<String>,
    /// Upstream CLI compatibility flag: zoom density multiplier
    #[arg(long)]
    pub zoom_scale: Option<f64>,
    #[command(flatten)]
    pub quality: QualityArgs,
}

#[derive(Debug, Args)]
pub struct EffectsArgs {
    #[arg(long)]
    pub category: Option<String>,
    #[arg(long)]
    pub search: Option<String>,
    /// Search the animation presets instead of the effects
    #[arg(long)]
    pub presets: bool,
}

#[derive(Debug, Args)]
pub struct CommandsArgs {
    #[arg(long)]
    pub menu: Option<String>,
    #[arg(long)]
    pub search: Option<String>,
}

#[derive(Debug, Args)]
pub struct ExecArgs {
    /// Project directory, .html or .ecproj file
    pub path: PathBuf,
    pub command_id: String,
    /// JSON object
    #[arg(long, default_value = "{}")]
    pub params: String,
}

#[derive(Debug, Args)]
pub struct PatchArgs {
    /// Project directory or .html file
    pub path: PathBuf,
    /// One HtmlPatchOp as JSON, or an array of them; repeatable
    #[arg(long, required = true, action = ArgAction::Append)]
    pub op: Vec<String>,
}

#[derive(Debug, Args)]
pub struct AddArgs {
    /// Block id; see --list
    #[arg(required_unless_present = "list")]
    pub block: Option<String>,
    #[arg(long)]
    pub list: bool,
    /// Project directory or .html file
    #[arg(long, default_value = ".")]
    pub into: PathBuf,
    /// Seconds
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    pub start: f64,
    /// Seconds; default: the block's own
    #[arg(long, allow_negative_numbers = true)]
    pub duration: Option<f64>,
    /// Default: a new track above the others
    #[arg(long, allow_negative_numbers = true)]
    pub track: Option<i32>,
    /// Main text of the block
    #[arg(long)]
    pub text: Option<String>,
}

#[derive(Debug, Args)]
pub struct ExportLottieArgs {
    #[arg(default_value = ".")]
    pub path: PathBuf,
    /// .json or .lottie file
    #[arg(long, short)]
    pub output: PathBuf,
}

#[derive(Debug, Args)]
pub struct ConvertArgs {
    pub input: PathBuf,
    /// .html or .ecproj file
    #[arg(long, short)]
    pub output: PathBuf,
}

#[derive(Debug, Args)]
pub struct PreviewArgs {
    #[arg(default_value = ".")]
    pub path: PathBuf,
    /// 0 picks a free port
    #[arg(long, default_value_t = 4310)]
    pub port: u16,
    #[arg(long, default_value = "127.0.0.1")]
    pub host: IpAddr,
    /// Open the browser
    #[arg(long, default_value_t = false, default_missing_value = "true", num_args = 0..=1, require_equals = true, action = ArgAction::Set)]
    pub open: bool,
    /// Built Web Studio bundle (default: web-studio/dist next to the binary or the working directory)
    #[arg(long)]
    pub studio_dir: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct VerifyArgs {
    /// HyperRattle checkout (default: found from the working directory, then the binary)
    #[arg(long)]
    pub repo: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct McpArgs {
    /// Project to open at start
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// Directory the server may read; repeatable (default: the working directory)
    #[arg(long, action = ArgAction::Append)]
    pub read_root: Vec<PathBuf>,
    /// Directory the server may write; repeatable (default: the working directory)
    #[arg(long, action = ArgAction::Append)]
    pub write_root: Vec<PathBuf>,
    /// WebSocket of a running preview, such as ws://127.0.0.1:4310/ws
    #[arg(long)]
    pub studio_ws: Option<String>,
}

pub fn main_entry() -> ExitCode {
    let args: Vec<_> = std::env::args_os().collect();
    // Also wanted for argument errors, which happen before clap returns the flag.
    let json = args
        .iter()
        .take_while(|a| *a != "--")
        .filter_map(|a| a.to_str())
        .any(|a| a == "--json" || (a.starts_with("--json=") && a != "--json=false"));
    let cli = match Cli::try_parse_from(&args) {
        Ok(cli) => cli,
        Err(e) => {
            if !json {
                let code = if e.exit_code() == 0 { 0 } else { EXIT_USAGE };
                return exit_code(code, e.print().and_then(|()| std::io::stdout().flush()));
            }
            let text = e.to_string();
            let result = match e.kind() {
                ErrorKind::DisplayHelp => Ok(Report::new(json!({ "help": text }), "")),
                ErrorKind::DisplayVersion => Ok(Report::new(json!({ "version": env!("CARGO_PKG_VERSION") }), "")),
                _ => {
                    let message = text.lines().next().unwrap_or_default().trim_start_matches("error: ");
                    Err(usage_error(message).with_hint("Run `hyperframes --help`"))
                }
            };
            return emit(result, true);
        }
    };
    let result = match cli.command {
        Command::Init(a) => commands::init::run(&a),
        Command::Check(a) => commands::inspect::check(&a),
        Command::Info(a) => commands::inspect::info(&a),
        Command::Timeline(a) => commands::inspect::timeline(&a),
        Command::Render(a) => commands::media::render(&a),
        Command::Snapshot(a) => commands::media::snapshot(&a),
        Command::Effects(a) => commands::catalog::effects(&a),
        Command::Commands(a) => commands::catalog::commands(&a),
        Command::Exec(a) => commands::edit::exec(&a),
        Command::Patch(a) => commands::edit::patch(&a),
        Command::Add(a) => commands::edit::add(&a),
        Command::ExportLottie(a) => commands::media::export_lottie(&a),
        Command::ImportLottie(a) => commands::media::import_lottie(&a),
        Command::ImportAep(a) => commands::media::import_aep(&a),
        Command::Convert(a) => commands::media::convert(&a),
        Command::Preview(a) => commands::preview::run(&a, cli.json),
        Command::Browser(a) => commands::system::browser(&a),
        Command::Doctor => commands::system::doctor(),
        Command::Verify(a) => commands::system::verify(&a),
        Command::Mcp(a) => mcp::run(&a),
    };
    emit(result, cli.json)
}
