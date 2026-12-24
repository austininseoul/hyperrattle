//! `/api/*` handlers.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{FromRequest, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use hyperframes_bridge::ExportFormat;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{ApiError, App};
use crate::error::HfError;
use crate::guard::{parse_ops, write_output};
use crate::render::{NO_ELEMENTS, RenderOutput, RenderRequest, extension, format_name, mime, render_html, render_options, render_project};
use crate::store::{Change, ProjectStore, bridge_can_patch, denied};
use crate::{inspect, lint as linter};

type Reply = Result<Response, ApiError>;
type AppState = State<Arc<App>>;
type Params<T> = Result<Query<T>, QueryRejection>;

pub async fn health(State(app): AppState) -> Reply {
    // Not from the store: an edit that waits for another process holds it.
    let revision = app.published.load(Ordering::Acquire);
    ok(json!({ "version": env!("CARGO_PKG_VERSION"), "revision": revision }))
}

pub async fn project(State(app): AppState) -> Reply {
    let body = app
        .run(|a| {
            let shared = a.lock();
            let store = &shared.store;
            Ok(json!({
                "path": a.html_path.display().to_string(),
                "revision": store.revision(),
                "info": inspect::info_json(store.doc(), store.path()),
                "timeline": inspect::timeline_json(store.doc()),
                "document": store.doc(),
                "frameMd": store.frame_md(),
                "canUndo": store.undo_label().is_some(),
                "canRedo": store.redo_label().is_some(),
            }))
        })
        .await?;
    ok(body)
}

pub async fn lint(State(app): AppState) -> Reply {
    let report = app
        .run(|a| {
            let html = a.lock().store.html().to_string();
            Ok(linter::lint(&html, Some(&a.project_dir)))
        })
        .await?;
    // `LintReport::ok` is the verdict on the document; here `ok` says that the request worked.
    let mut body = serde_json::to_value(report).map_err(super::internal)?;
    if let Some(map) = body.as_object_mut() {
        map.remove("ok");
    }
    ok(body)
}

pub async fn get_html(State(app): AppState, headers: HeaderMap) -> Reply {
    let (html, revision) = app
        .run(|a| {
            let shared = a.lock();
            Ok((shared.store.html().to_string(), shared.store.revision()))
        })
        .await?;
    let accept = headers.get(header::ACCEPT).and_then(|v| v.to_str().ok()).unwrap_or("*/*");
    if quality(accept, "text/html") > quality(accept, "application/json") {
        let headers = [("content-type", mime(ExportFormat::Html).to_string()), ("x-revision", revision.to_string())];
        return Ok((headers, html).into_response());
    }
    ok(json!({ "html": html, "revision": revision }))
}

/// The weight an `Accept` header gives a media type; the most specific range decides.
fn quality(accept: &str, media_type: &str) -> f32 {
    let group = media_type.split('/').next().unwrap_or_default();
    let mut best = (0, 0.0);
    for range in accept.split(',') {
        let mut parts = range.split(';').map(str::trim);
        let name = parts.next().unwrap_or_default();
        let rank = if name.eq_ignore_ascii_case(media_type) {
            3
        } else if name.strip_suffix("/*").is_some_and(|g| g.eq_ignore_ascii_case(group)) {
            2
        } else if name == "*/*" {
            1
        } else {
            continue;
        };
        if rank > best.0 {
            best = (rank, parts.find_map(|p| p.strip_prefix("q=")?.parse().ok()).unwrap_or(1.0));
        }
    }
    best.1
}

#[derive(Deserialize)]
pub struct HtmlBody {
    html: String,
}

pub async fn set_html(State(app): AppState, JsonBody(body): JsonBody<HtmlBody>) -> Reply {
    edit(&app, move |s| s.set_html(body.html, "Set HTML")).await
}

pub async fn patch(State(app): AppState, JsonBody(body): JsonBody<Value>) -> Reply {
    let ops = parse_ops(body)?;
    edit(&app, move |s| s.patch(&ops)).await
}

#[derive(Deserialize)]
pub struct CommandBody {
    command: String,
    #[serde(default)]
    params: Value,
}

pub async fn command(State(app): AppState, JsonBody(body): JsonBody<CommandBody>) -> Reply {
    let (result, change) = app.run(move |a| run_command(a, "api", &body.command, body.params)).await?;
    let mut reply = json!(change);
    if let Some(map) = reply.as_object_mut() {
        map.insert("result".to_string(), result);
    }
    ok(reply)
}

pub fn run_command(app: &App, origin: &str, id: &str, params: Value) -> Result<(Value, Change), HfError> {
    let params = if params.is_null() { json!({}) } else { params };
    app.mutate(origin, |s| s.command(id, params))
}

pub async fn undo(State(app): AppState, _: NoBody) -> Reply {
    edit(&app, ProjectStore::undo).await
}

pub async fn redo(State(app): AppState, _: NoBody) -> Reply {
    edit(&app, ProjectStore::redo).await
}

async fn edit(app: &Arc<App>, f: impl FnOnce(&mut ProjectStore) -> Result<Change, HfError> + Send + 'static) -> Reply {
    let (_, change) = app.run(|a| a.mutate("api", |s| Ok((Value::Null, f(s)?)))).await?;
    ok(json!(change))
}

#[derive(Deserialize)]
pub struct EffectsQuery {
    category: Option<String>,
    search: Option<String>,
    #[serde(default)]
    presets: bool,
}

pub async fn effects(query: Params<EffectsQuery>) -> Reply {
    let q = params(query)?;
    let list = if q.presets { inspect::presets_json } else { inspect::effects_json };
    ok(list(q.category.as_deref(), q.search.as_deref()))
}

#[derive(Deserialize)]
pub struct CommandsQuery {
    menu: Option<String>,
    search: Option<String>,
}

pub async fn commands(query: Params<CommandsQuery>) -> Reply {
    let q = params(query)?;
    ok(inspect::commands_json(q.menu.as_deref(), q.search.as_deref()))
}

/// What a client asks for in `GET /api/frame` and in the WebSocket `frame` message.
#[derive(Deserialize)]
pub struct FrameSpec {
    #[serde(default)]
    t: f64,
    #[serde(default = "full_scale")]
    scale: f64,
    #[serde(default = "full_quality")]
    quality: String,
    format: Option<String>,
}

fn full_scale() -> f64 {
    1.0
}

fn full_quality() -> String {
    "full".to_string()
}

pub struct Frame {
    pub revision: u64,
    pub t: f64,
    pub mime: &'static str,
    pub bytes: Vec<u8>,
    pub render_ms: f64,
    pub warnings: Vec<String>,
}

/// Renders the compiled project, which also shows engine changes the HTML cannot express.
pub fn render_frame(app: &App, spec: &FrameSpec, default_format: ExportFormat) -> Result<Frame, HfError> {
    let format = match spec.format.as_deref() {
        None => default_format,
        Some(name) => ExportFormat::parse(name)
            .filter(|f| matches!(f, ExportFormat::Png | ExportFormat::Jpeg))
            .ok_or_else(|| HfError::new("invalid-format", format!("Unknown frame format '{name}'")).with_hint("Use png or jpeg"))?,
    };
    let mut request = RenderRequest::new(format);
    request.time = Some(spec.t);
    request.options = render_options(spec.scale, &spec.quality, "auto")?;
    let (project, revision) = {
        let shared = app.lock();
        (shared.store.project().clone(), shared.store.revision())
    };
    let mut out = render_project(&project, &request)?;
    if !bridge_can_patch() {
        out.warnings.push(NO_ELEMENTS.to_string());
    }
    Ok(Frame { revision, t: spec.t, mime: mime(format), bytes: out.bytes, render_ms: out.timings.render_ms, warnings: out.warnings })
}

pub async fn frame(State(app): AppState, query: Params<FrameSpec>) -> Reply {
    let spec = params(query)?;
    let frame = app.run(move |a| render_frame(a, &spec, ExportFormat::Png)).await?;
    let headers = [
        ("content-type", frame.mime.to_string()),
        ("cache-control", "no-store".to_string()),
        ("x-render-ms", format!("{:.2}", frame.render_ms)),
        ("x-revision", frame.revision.to_string()),
    ];
    Ok(with_warnings((headers, frame.bytes).into_response(), &frame.warnings))
}

/// Image and video bytes have no place for warnings, so each gets an `X-Warning` header.
fn with_warnings(mut response: Response, warnings: &[String]) -> Response {
    for warning in warnings {
        if let Ok(value) = HeaderValue::try_from(warning.replace(char::is_control, " ")) {
            response.headers_mut().append("x-warning", value);
        }
    }
    response
}

/// Stops the render of a client that is gone, so that it does not hold up the next export.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportBody {
    format: String,
    output: Option<PathBuf>,
    time: Option<f64>,
    start: Option<f64>,
    end: Option<f64>,
    fps: Option<f64>,
    #[serde(default = "full_scale")]
    scale: f64,
    #[serde(default = "full_quality")]
    quality: String,
    #[serde(default = "auto_backend")]
    backend: String,
}

fn auto_backend() -> String {
    "auto".to_string()
}

pub async fn export(State(app): AppState, JsonBody(body): JsonBody<ExportBody>) -> Reply {
    let format =
        ExportFormat::parse(&body.format).ok_or_else(|| HfError::new("invalid-format", format!("Unknown export format '{}'", body.format)))?;
    let cancel = CancelOnDrop(Arc::default());
    let request = RenderRequest {
        format,
        time: body.time,
        start: body.start,
        end: body.end,
        fps: body.fps,
        lottie_json: body.output.as_deref().and_then(Path::extension).is_some_and(|e| e.eq_ignore_ascii_case("json")),
        cancel: Some(Arc::clone(&cancel.0)),
        options: render_options(body.scale, &body.quality, &body.backend)?,
            encode: Default::default(),
    };
    let turn = Arc::clone(&app.exports).acquire_owned().await.map_err(super::internal)?;
    let (out, output) = app
        .run(move |a| {
            // The render goes on for a moment after its client is gone, and so must its turn.
            let _turn = turn;
            render_export(a, &request, body.output)
        })
        .await?;
    if let Some(path) = output {
        return ok(json!({
            "output": path.display().to_string(),
            "format": format_name(format),
            "width": out.width,
            "height": out.height,
            "frames": out.frames,
            "fps": out.fps,
            "bytes": out.bytes.len(),
            "timings": out.timings,
            "warnings": out.warnings,
        }));
    }
    let headers =
        [("content-type", mime(format).to_string()), ("content-disposition", format!("attachment; filename=\"export.{}\"", extension(format)))];
    Ok(with_warnings((headers, out.bytes).into_response(), &out.warnings))
}

fn render_export(app: &App, request: &RenderRequest, output: Option<PathBuf>) -> Result<(RenderOutput, Option<PathBuf>), HfError> {
    let (html, io) = {
        let shared = app.lock();
        (shared.store.html().to_string(), shared.store.io().clone())
    };
    // A refused path must not cost a render first.
    let output = output.map(|p| io.check_write(p).map_err(denied)).transpose()?;
    if output.as_ref() == Some(&app.html_path) {
        return Err(HfError::new("invalid-output", "The export would overwrite the project's own HTML file"));
    }
    let out = render_html(&html, Some(&app.project_dir), request)?;
    let output = output.map(|p| write_output(&io, &p, &out.bytes)).transpose()?;
    Ok((out, output))
}

pub async fn unknown() -> ApiError {
    HfError::new("not-found", "Unknown API endpoint").into()
}

pub async fn method_not_allowed() -> ApiError {
    ApiError(StatusCode::METHOD_NOT_ALLOWED, HfError::new("method-not-allowed", "This path does not support the method"))
}

fn ok(mut body: Value) -> Reply {
    if let Some(map) = body.as_object_mut() {
        map.insert("ok".to_string(), Value::Bool(true));
    }
    Ok(Json(body).into_response())
}

fn params<T>(query: Params<T>) -> Result<T, ApiError> {
    query.map(|Query(q)| q).map_err(|e| HfError::new("invalid-query", e.body_text()).into())
}

fn require_json(headers: &HeaderMap) -> Result<(), ApiError> {
    let content_type = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if content_type.split(';').next().is_some_and(|t| t.trim().eq_ignore_ascii_case("application/json")) {
        return Ok(());
    }
    Err(ApiError(StatusCode::UNSUPPORTED_MEDIA_TYPE, HfError::new("unsupported-media-type", "Send a JSON body with Content-Type: application/json")))
}

fn body_error(e: BytesRejection) -> ApiError {
    let code = if e.status() == StatusCode::PAYLOAD_TOO_LARGE { "body-too-large" } else { "invalid-body" };
    ApiError(e.status(), HfError::new(code, e.body_text()))
}

/// axum's `Json` reports its rejections as plain text.
pub(super) struct JsonBody<T>(T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for JsonBody<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        require_json(request.headers())?;
        let bytes = Bytes::from_request(request, state).await.map_err(body_error)?;
        serde_json::from_slice(&bytes).map(Self).map_err(|e| HfError::new("invalid-json", format!("Invalid request body: {e}")).into())
    }
}

/// Undo and redo take no input, so an absent body needs no content type.
pub(super) struct NoBody;

impl<S: Send + Sync> FromRequest<S> for NoBody {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        let json = require_json(request.headers());
        let bytes = Bytes::from_request(request, state).await.map_err(body_error)?;
        if bytes.is_empty() { Ok(Self) } else { json.map(|()| Self) }
    }
}
