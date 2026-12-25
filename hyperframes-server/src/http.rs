//! Live studio daemon: HTTP API, `/ws` live sync, static files and disk watching.

mod api;
mod files;
mod ws;

use std::fs::Metadata;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::extract::ws::Utf8Bytes;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::uri::Authority;
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::serve::ListenerExt;
use hyperframes_bridge::CompositionDocument;
use rattlefx_engine::io_policy::IoPolicy;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, broadcast, watch};
use tokio::time::{sleep, timeout};

use crate::error::HfError;
use crate::guard::html_path;
use crate::store::{Change, ProjectStore, canonical, denied, project_dir};

/// Fits an HTML document of several MB, also after JSON escaping.
const MAX_BODY: usize = 32 << 20;
const POLL: Duration = Duration::from_millis(100);
/// How long open requests may take to finish after shutdown starts.
const GRACE: Duration = Duration::from_secs(2);
/// Each queued event holds a whole document, so the queue stays short; see [`App::latest`].
const EVENT_QUEUE: usize = 16;

#[derive(Clone, Debug)]
pub struct ServeConfig {
    pub project: PathBuf,
    pub host: IpAddr,
    pub port: u16,
    /// Built Web Studio bundle; `None` serves a built-in status page.
    pub studio_dir: Option<PathBuf>,
}

/// A bound server; clients can connect as soon as [`Server::bind`] returns.
pub struct Server {
    addr: SocketAddr,
    listener: TcpListener,
    app: Arc<App>,
}

impl Server {
    pub async fn bind(config: ServeConfig) -> Result<Self, HfError> {
        let ServeConfig { project, host, port, studio_dir } = config;
        let app = tokio::task::spawn_blocking(move || App::open(project, studio_dir)).await.map_err(internal)??;
        let listener = TcpListener::bind((host, port)).await.map_err(|e| {
            HfError::new("bind-failed", format!("Cannot listen on {}: {e}", SocketAddr::new(host, port)))
                .with_hint("Use another port, or port 0 for a free one")
        })?;
        let addr = listener.local_addr().map_err(internal)?;
        Ok(Self { addr, listener, app: Arc::new(app) })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Serves until `shutdown` resolves.
    pub async fn run(self, shutdown: impl Future<Output = ()> + Send + 'static) -> Result<(), HfError> {
        let app = self.app;
        let listener = self.listener.tap_io(|tcp| {
            // Small replies must not wait for the client's delayed ACK.
            let _ = tcp.set_nodelay(true);
        });
        let trigger = Arc::clone(&app);
        let serve = axum::serve(listener, router(Arc::clone(&app))).with_graceful_shutdown(async move {
            shutdown.await;
            trigger.shutdown.send_replace(true);
        });
        let grace_over = async {
            stopped(app.shutdown.subscribe()).await;
            sleep(GRACE).await;
        };
        let result = tokio::select! {
            result = serve.into_future() => result.map_err(internal),
            () = grace_over => Ok(()),
            () = watch_file(&app) => Ok(()),
        };
        app.shutdown.send_replace(true);
        // Each WebSocket task holds a receiver until it has said goodbye.
        let _ = timeout(GRACE, app.shutdown.closed()).await;
        result
    }
}

fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/health", get(api::health))
        .route("/api/project", get(api::project))
        .route("/api/lint", get(api::lint))
        .route("/api/html", get(api::get_html).put(api::set_html).post(api::set_html))
        .route("/api/patch", post(api::patch))
        .route("/api/command", post(api::command))
        .route("/api/undo", post(api::undo))
        .route("/api/redo", post(api::redo))
        .route("/api/effects", get(api::effects))
        .route("/api/commands", get(api::commands))
        .route("/api/frame", get(api::frame))
        .route("/api/export", post(api::export))
        .route("/api/{*path}", any(api::unknown))
        .route("/ws", get(ws::upgrade))
        .route("/assets/{*path}", get(files::asset))
        .route("/", get(files::index))
        .route("/{*path}", get(files::studio))
        .method_not_allowed_fallback(api::method_not_allowed)
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::from_fn(check_origin))
        .with_state(app)
}

/// Stops other web sites from using the daemon: the `Host` rule defeats DNS rebinding, the
/// `Origin` rule defeats cross-site requests and WebSockets.
async fn check_origin(request: Request, next: Next) -> Response {
    if same_origin(request.headers()) {
        next.run(request).await
    } else {
        ApiError::from(
            HfError::new("origin-refused", "The request comes from another origin")
                .with_hint("Use the server's IP address or localhost, and the same address as the page's origin"),
        )
        .into_response()
    }
}

fn same_origin(headers: &HeaderMap) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else { return false };
    let Ok(authority) = host.parse::<Authority>() else { return false };
    let name = authority.host().trim_matches(['[', ']']);
    if host.contains('@') || !(name.eq_ignore_ascii_case("localhost") || name.parse::<IpAddr>().is_ok()) {
        return false;
    }
    headers.get(header::ORIGIN).is_none_or(|origin| {
        let origin = origin.to_str().unwrap_or_default();
        origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://")).is_some_and(|o| o.eq_ignore_ascii_case(host))
    })
}

/// One message for every WebSocket client.
#[derive(Clone)]
struct Event {
    /// `None` for messages that carry no document state.
    revision: Option<u64>,
    text: Utf8Bytes,
}

struct Shared {
    store: ProjectStore,
    /// The last `html` event, for clients whose queue overflowed.
    latest: Option<Event>,
}

struct App {
    shared: Mutex<Shared>,
    /// The last published revision, readable while an edit holds `shared`.
    published: AtomicU64,
    /// Each export takes most of the free memory for itself.
    exports: Arc<Semaphore>,
    events: broadcast::Sender<Event>,
    shutdown: watch::Sender<bool>,
    html_path: PathBuf,
    project_dir: PathBuf,
    studio_dir: Option<PathBuf>,
}

impl App {
    fn open(project: PathBuf, studio_dir: Option<PathBuf>) -> Result<Self, HfError> {
        let named = html_path(&project)?;
        let project_dir = project_dir(&named)?;
        let html_path = canonical(&named)?;
        if !html_path.starts_with(&project_dir) {
            let message = format!("{} links to {}, outside its directory", named.display(), html_path.display());
            return Err(HfError::new("access-denied", message)
                .with_hint("Open the project directory that holds the real file, or replace the link with the file"));
        }
        // `IoPolicy` takes relative paths from its root, not from the working directory.
        let named = project_dir.join(named.file_name().unwrap_or_default());
        let studio_dir = studio_dir.map(|d| canonical(&d)).transpose()?;
        if let Some(dir) = &studio_dir
            && !dir.join("index.html").is_file()
        {
            return Err(HfError::new("not-found", format!("No index.html in the studio bundle {}", dir.display())));
        }
        let io = IoPolicy::confined(&project_dir, &project_dir).map_err(denied)?;
        let store = ProjectStore::open(&named, io)?;
        Ok(Self {
            published: AtomicU64::new(store.revision()),
            exports: Arc::new(Semaphore::new(1)),
            shared: Mutex::new(Shared { store, latest: None }),
            events: broadcast::Sender::new(EVENT_QUEUE),
            shutdown: watch::Sender::new(false),
            html_path,
            project_dir,
            studio_dir,
        })
    }

    /// Blocks while another operation edits the project; call it inside [`App::run`] only.
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs blocking work off the async threads.
    async fn run<T: Send + 'static>(self: &Arc<Self>, f: impl FnOnce(&Self) -> Result<T, HfError> + Send + 'static) -> Result<T, HfError> {
        let app = Arc::clone(self);
        tokio::task::spawn_blocking(move || f(&app)).await.map_err(internal)?
    }

    /// Runs one edit and publishes every revision it made before another edit can start.
    fn mutate(&self, origin: &str, edit: impl FnOnce(&mut ProjectStore) -> Result<(Value, Change), HfError>) -> Result<(Value, Change), HfError> {
        let mut shared = self.lock();
        let result = edit(&mut shared.store);
        // The store keeps a disk edit that it found first, even if `edit` fails.
        self.publish_disk_edit(&mut shared);
        if shared.store.revision() != self.published.load(Ordering::Acquire) {
            let label = result.as_ref().map(|(_, change)| change.label.clone()).unwrap_or_default();
            let Shared { store, latest } = &mut *shared;
            let undo = (store.undo_label().is_some(), store.redo_label().is_some());
            *latest = Some(self.publish(store.revision(), store.html(), store.doc(), &label, origin, undo));
        }
        result
    }

    /// Picks up an edit another program made to the file.
    fn reload(&self) -> Result<Change, HfError> {
        let mut shared = self.lock();
        let change = shared.store.reload_from_disk()?;
        self.publish_disk_edit(&mut shared);
        Ok(change.unwrap_or_else(|| Change {
            label: "Reload".to_string(),
            revision: shared.store.revision(),
            changed: false,
            html_changed: false,
            warnings: Vec::new(),
        }))
    }

    fn publish_disk_edit(&self, shared: &mut Shared) {
        if let Some(edit) = shared.store.take_disk_edit() {
            // It is a new step, so there was something to undo and nothing to redo.
            shared.latest = Some(self.publish(edit.revision, &edit.html, &edit.doc, edit.label, "disk", (true, false)));
        }
    }

    /// Runs under the lock, so events leave in revision order.
    fn publish(&self, revision: u64, html: &str, doc: &CompositionDocument, label: &str, origin: &str, (can_undo, can_redo): (bool, bool)) -> Event {
        let text = json!({
            "type": "html",
            "revision": revision,
            "html": html,
            "document": doc,
            "label": label,
            "origin": origin,
            "changed": true,
            "canUndo": can_undo,
            "canRedo": can_redo,
        })
        .to_string();
        let event = Event { revision: Some(revision), text: text.into() };
        self.published.store(revision, Ordering::Release);
        // An error only means that no client is connected.
        let _ = self.events.send(event.clone());
        event
    }
}

/// What changes when a file is written or replaced. A replacement can keep the time and the
/// length, but on Unix not the inode or the change time as well.
#[cfg(unix)]
fn fingerprint(m: &Metadata) -> impl PartialEq + Copy + use<> {
    use std::os::unix::fs::MetadataExt;
    (m.modified().ok(), m.len(), m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
}

#[cfg(not(unix))]
fn fingerprint(m: &Metadata) -> impl PartialEq + Copy + use<> {
    (m.modified().ok(), m.len())
}

async fn stopped(mut shutdown: watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|stop| *stop).await;
}

/// Polls by path, because an atomic replace would detach a watch on the file itself.
async fn watch_file(app: &Arc<App>) {
    let mut previous = None;
    let mut handled = None;
    let mut reported: Option<HfError> = None;
    loop {
        sleep(POLL).await;
        let state = tokio::fs::metadata(&app.html_path).await.ok().map(|m| fingerprint(&m));
        // Two equal polls: the writer has finished, or the file is really gone.
        let settled = previous == Some(state);
        previous = Some(state);
        if !settled || handled == Some(state) {
            continue;
        }
        handled = Some(state);
        match app.run(App::reload).await {
            Ok(_) => reported = None,
            Err(e) => {
                // Access can come back without a change of time or length.
                if matches!(e.code.as_str(), "io-error" | "lock-failed" | "lock-timeout" | "access-denied") {
                    handled = None;
                }
                if reported.as_ref() != Some(&e) {
                    let text = json!({ "type": "error", "error": &e }).to_string();
                    let _ = app.events.send(Event { revision: None, text: text.into() });
                    reported = Some(e);
                }
            }
        }
    }
}

fn internal(e: impl std::fmt::Display) -> HfError {
    HfError::new("internal-error", e.to_string())
}

pub(crate) struct ApiError(StatusCode, HfError);

impl From<HfError> for ApiError {
    fn from(e: HfError) -> Self {
        let status = match e.code.as_str() {
            "not-found" => StatusCode::NOT_FOUND,
            "access-denied" | "origin-refused" => StatusCode::FORBIDDEN,
            "nothing-to-undo" | "nothing-to-redo" => StatusCode::CONFLICT,
            "bridge-unavailable" => StatusCode::NOT_IMPLEMENTED,
            "internal-error" | "io-error" | "lock-failed" | "backup-failed" | "render-error" | "encode-error" => StatusCode::INTERNAL_SERVER_ERROR,
            _ => StatusCode::BAD_REQUEST,
        };
        Self(status, e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, axum::Json(json!({ "ok": false, "error": self.1 }))).into_response()
    }
}
