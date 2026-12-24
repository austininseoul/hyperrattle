use std::path::PathBuf;

use hyperframes_server::fonts::load_project_fonts;
use hyperframes_server::http::{ServeConfig, Server};
use hyperframes_server::{HfError, guard};
use serde_json::{Map, Value, json};

use crate::cli::PreviewArgs;
use crate::output::{CmdResult, print_json, print_line};

pub fn run(a: &PreviewArgs, json: bool) -> CmdResult {
    let project = guard::html_path(&a.path)?;
    let studio_dir = studio_dir(a)?;
    load_project_fonts(&project);
    let runtime = tokio::runtime::Runtime::new().map_err(runtime_error)?;
    runtime.block_on(async {
        let config =
            ServeConfig { project: project.clone(), host: a.host, port: a.port, studio_dir: studio_dir.clone() };
        let server = Server::bind(config).await?;
        // Registered before the startup line, so that a caller may signal as soon as it reads it.
        let shutdown = shutdown_signal()?;
        let addr = server.addr();
        let url = format!("http://{addr}/");
        let ws = format!("ws://{addr}/ws");
        let path = project.display().to_string();
        let studio = studio_dir.as_ref().map(|p| p.display().to_string());
        let written = if json {
            let line = json!({ "url": url, "ws": ws, "port": addr.port(), "path": path, "studio": studio, "ok": true });
            print_json(match line {
                Value::Object(m) => m,
                _ => Map::new(),
            })
        } else {
            let studio = studio.as_deref().unwrap_or("none (status page)");
            print_line(&format!("Serving {path} at {url} (ws {ws}, studio: {studio}); Ctrl+C stops"))
        };
        written.map_err(|e| HfError::new("io-error", format!("Cannot write to stdout: {e}")))?;
        if a.open {
            open_browser(&url);
        }
        server.run(shutdown).await
    })?;
    // The startup line is the command's whole output; returning a report would print a second one.
    std::process::exit(0)
}

fn runtime_error(e: std::io::Error) -> HfError {
    HfError::new("io-error", format!("Cannot start the server runtime: {e}"))
}

#[cfg(unix)]
fn shutdown_signal() -> Result<impl Future<Output = ()> + Send + 'static, HfError> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut interrupt = signal(SignalKind::interrupt()).map_err(runtime_error)?;
    let mut terminate = signal(SignalKind::terminate()).map_err(runtime_error)?;
    Ok(async move {
        std::future::poll_fn(|cx| {
            if interrupt.poll_recv(cx).is_ready() { std::task::Poll::Ready(()) } else { terminate.poll_recv(cx).map(|_| ()) }
        })
        .await;
    })
}

#[cfg(not(unix))]
fn shutdown_signal() -> Result<impl Future<Output = ()> + Send + 'static, HfError> {
    Ok(async {
        let _ = tokio::signal::ctrl_c().await;
    })
}

fn studio_dir(a: &PreviewArgs) -> Result<Option<PathBuf>, HfError> {
    if let Some(dir) = &a.studio_dir {
        return if dir.is_dir() {
            Ok(Some(dir.clone()))
        } else {
            Err(HfError::new("not-found", format!("No studio bundle directory {}", dir.display())))
        };
    }
    let starts = [std::env::current_dir().ok(), std::env::current_exe().ok()];
    Ok(starts
        .iter()
        .flatten()
        .flat_map(|p| p.ancestors())
        .map(|p| p.join("web-studio").join("dist"))
        .find(|p| p.join("index.html").is_file()))
}

fn open_browser(url: &str) {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let null = std::process::Stdio::null;
    if let Err(e) = std::process::Command::new(program).arg(url).stdin(null()).stdout(null()).stderr(null()).spawn() {
        eprintln!("warning: cannot open a browser with {program}: {e}");
    }
}
