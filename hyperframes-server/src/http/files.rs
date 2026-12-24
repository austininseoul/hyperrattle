//! Project assets, the studio bundle and the page that stands in for a missing bundle.

use std::io::SeekFrom;
use std::path::{Component, Path as FsPath, PathBuf};
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use futures_util::stream::try_unfold;
use tokio::fs::{self, File};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::{ApiError, App};
use crate::error::HfError;

const CHUNK: u64 = 256 << 10;
const STATUS_PAGE: &str = include_str!("status.html");

type AppState = State<Arc<App>>;
type UrlPath = Result<Path<String>, PathRejection>;

pub async fn asset(State(app): AppState, path: UrlPath, headers: HeaderMap) -> Result<Response, ApiError> {
    // The directory may be a link; the check against the project covers where it leads.
    let dir = fs::canonicalize(app.project_dir.join("assets")).await.map_err(|_| not_found())?;
    send_file(&dir, &app.project_dir, path, &headers).await
}

pub async fn studio(State(app): AppState, path: UrlPath, headers: HeaderMap) -> Result<Response, ApiError> {
    let dir = app.studio_dir.as_deref().ok_or_else(not_found)?;
    send_file(dir, dir, path, &headers).await
}

pub async fn index(State(app): AppState, headers: HeaderMap) -> Result<Response, ApiError> {
    match &app.studio_dir {
        Some(dir) => send_file(dir, dir, Ok(Path("index.html".to_string())), &headers).await,
        None => {
            let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or_default();
            let page = STATUS_PAGE.replace("{{host}}", &escape(host)).replace("{{project}}", &escape(&app.html_path.display().to_string()));
            Ok(Html(page).into_response())
        }
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn not_found() -> HfError {
    HfError::new("not-found", "No such file")
}

/// Finds `path` in `root`; links may lead anywhere inside `limit`. Both must be canonical.
///
/// Every refusal looks like a missing file, so that a probe learns nothing.
async fn resolve(root: &FsPath, limit: &FsPath, path: UrlPath) -> Option<PathBuf> {
    let Path(path) = path.ok()?;
    let relative = FsPath::new(&path);
    if path.contains(['\\', '\0']) || !relative.components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    let real = fs::canonicalize(root.join(relative)).await.ok()?;
    real.starts_with(limit).then_some(real)
}

async fn send_file(root: &FsPath, limit: &FsPath, path: UrlPath, headers: &HeaderMap) -> Result<Response, ApiError> {
    let path = resolve(root, limit, path).await.ok_or_else(not_found)?;
    // Opening a FIFO would block, so look at the type first.
    if !fs::metadata(&path).await.is_ok_and(|m| m.is_file()) {
        return Err(not_found().into());
    }
    let unreadable = |e: std::io::Error| HfError::new("io-error", format!("Cannot read the file: {e}"));
    let mut file = File::open(&path).await.map_err(unreadable)?;
    let size = file.metadata().await.map_err(unreadable)?.len();

    let mut response = Response::new(Body::empty());
    let out = response.headers_mut();
    out.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type(&path)));
    out.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    // Assets and bundles change under the same name during development.
    out.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    out.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));

    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|r| parse_range(r, size));
    let (start, length) = match range {
        None => (0, size),
        Some(Some((start, end))) => {
            out.insert(header::CONTENT_RANGE, header_value(format!("bytes {start}-{end}/{size}"))?);
            *response.status_mut() = StatusCode::PARTIAL_CONTENT;
            (start, end - start + 1)
        }
        Some(None) => {
            out.insert(header::CONTENT_RANGE, header_value(format!("bytes */{size}"))?);
            *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            return Ok(response);
        }
    };
    response.headers_mut().insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    file.seek(SeekFrom::Start(start)).await.map_err(unreadable)?;
    *response.body_mut() = Body::from_stream(try_unfold((file, length), |(mut file, left)| async move {
        if left == 0 {
            return Ok(None);
        }
        let mut chunk = Vec::with_capacity(left.min(CHUNK) as usize);
        if (&mut file).take(left.min(CHUNK)).read_to_end(&mut chunk).await? == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
        }
        let left = left - chunk.len() as u64;
        Ok(Some((Bytes::from(chunk), (file, left))))
    }));
    Ok(response)
}

fn header_value(text: String) -> Result<HeaderValue, HfError> {
    HeaderValue::try_from(text).map_err(super::internal)
}

/// `None`: send the whole file, as for a header this server does not support.
/// `Some(None)`: the range is outside the file. Otherwise the first and last byte.
fn parse_range(value: &str, size: u64) -> Option<Option<(u64, u64)>> {
    let (first, last) = value.strip_prefix("bytes=")?.trim().split_once('-')?;
    if first.is_empty() {
        let suffix: u64 = last.parse().ok()?;
        return Some((suffix > 0 && size > 0).then(|| (size.saturating_sub(suffix), size - 1)));
    }
    let first: u64 = first.parse().ok()?;
    let last: u64 = if last.is_empty() { u64::MAX } else { last.parse().ok()? };
    if last < first {
        return None;
    }
    Some((first < size).then(|| (first, last.min(size - 1))))
}

fn content_type(path: &FsPath) -> &'static str {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    match extension.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "wasm" => "application/wasm",
        "txt" | "md" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => "application/octet-stream",
    }
}
