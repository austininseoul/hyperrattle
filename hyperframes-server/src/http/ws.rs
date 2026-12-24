//! `/ws`: pushes every change to the client and runs the client's requests in order.

use std::fs;
use std::future::pending;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use axum::extract::State;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hyperframes_bridge::ExportFormat;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::time::timeout;

use super::api::{FrameSpec, render_frame, run_command};
use crate::guard::parse_ops;
use super::{ApiError, App, GRACE, MAX_BODY, stopped};
use crate::error::HfError;
use crate::store::{Change, ProjectStore, resolve_html_path};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientMessage {
    Patch {
        ops: Value,
    },
    SetHtml {
        html: String,
    },
    Command {
        command: String,
        #[serde(default)]
        params: Value,
    },
    Undo,
    Redo,
    Frame(FrameSpec),
    Reload {
        path: PathBuf,
    },
    Ping,
}

pub async fn upgrade(State(app): State<Arc<App>>, upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>) -> Result<Response, ApiError> {
    let upgrade = upgrade.map_err(|e| ApiError(e.status(), HfError::new("websocket-required", e.body_text())))?;
    Ok(upgrade.max_message_size(MAX_BODY).max_frame_size(MAX_BODY).on_upgrade(move |mut socket| async move {
        let shutdown = app.shutdown.subscribe();
        // The clone keeps `App::shutdown` open until the close frame is out.
        let _alive = shutdown.clone();
        tokio::select! {
            () = stopped(shutdown) => {}
            _ = serve(&app, &mut socket) => {}
        }
        let _ = timeout(GRACE / 4, socket.send(Message::Close(None))).await;
    }))
}

/// Returns when the client is gone.
async fn serve(app: &Arc<App>, socket: &mut WebSocket) -> Result<(), axum::Error> {
    // Subscribing first means that a change made while `hello` is built is not lost.
    let mut events = app.events.subscribe();
    let (hello, mut seen) = match app.run(hello).await {
        Ok(v) => v,
        Err(e) => return send(socket, error_text(None, &e).into()).await,
    };
    send(socket, hello.into()).await?;

    let mut job: Option<Pin<Box<dyn Future<Output = String> + Send>>> = None;
    loop {
        let idle = job.is_none();
        let running = async {
            match job.as_mut() {
                Some(job) => job.await,
                None => pending().await,
            }
        };
        tokio::select! {
            biased;
            event = events.recv() => {
                let event = match event {
                    Ok(event) => event,
                    // The queue overflowed. Its newest document replaces everything that was lost.
                    Err(RecvError::Lagged(_)) => match app.run(|a| Ok(a.lock().latest.clone())).await {
                        Ok(Some(event)) => event,
                        _ => continue,
                    },
                    Err(RecvError::Closed) => return Ok(()),
                };
                if let Some(revision) = event.revision {
                    if revision <= seen {
                        continue;
                    }
                    seen = revision;
                }
                send(socket, event.text).await?;
            }
            reply = running => {
                job = None;
                send(socket, reply.into()).await?;
            }
            // Not reading while a request runs keeps a flooding client from queueing work here.
            message = socket.recv(), if idle => match message {
                Some(Ok(Message::Text(text))) => job = Some(Box::pin(answer(Arc::clone(app), text))),
                Some(Ok(Message::Binary(_))) => {
                    let e = HfError::new("invalid-message", "Send JSON text messages, not binary ones");
                    send(socket, error_text(None, &e).into()).await?;
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Close(_))) | None => return Ok(()),
                Some(Err(e)) => return Err(e),
            },
        }
    }
}

async fn send(socket: &mut WebSocket, text: Utf8Bytes) -> Result<(), axum::Error> {
    socket.send(Message::Text(text)).await
}

fn hello(app: &App) -> Result<(String, u64), HfError> {
    let shared = app.lock();
    let store = &shared.store;
    let text = json!({
        "type": "hello",
        "revision": store.revision(),
        "path": app.html_path.display().to_string(),
        "html": store.html(),
        "document": store.doc(),
        "canUndo": store.undo_label().is_some(),
        "canRedo": store.redo_label().is_some(),
    })
    .to_string();
    Ok((text, store.revision()))
}

async fn answer(app: Arc<App>, text: Utf8Bytes) -> String {
    let invalid = |e: serde_json::Error| HfError::new("invalid-message", format!("Invalid message: {e}"));
    let mut message: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => return error_text(None, &invalid(e)),
    };
    let id = message.as_object_mut().and_then(|m| m.remove("id"));
    let result = match serde_json::from_value(message) {
        Ok(message) => app.run(move |a| handle(a, message)).await,
        Err(e) => Err(invalid(e)),
    };
    match result {
        Ok(reply) => with_id(reply, id),
        Err(e) => error_text(id, &e),
    }
}

fn edit(app: &App, f: impl FnOnce(&mut ProjectStore) -> Result<Change, HfError>) -> Result<Value, HfError> {
    app.mutate("browser", |s| Ok((Value::Null, f(s)?))).map(|(_, change)| ack(&change))
}

fn handle(app: &App, message: ClientMessage) -> Result<Value, HfError> {
    match message {
        ClientMessage::Patch { ops } => {
            let ops = parse_ops(ops)?;
            edit(app, |s| s.patch(&ops))
        }
        ClientMessage::SetHtml { html } => edit(app, |s| s.set_html(html, "Set HTML")),
        ClientMessage::Undo => edit(app, ProjectStore::undo),
        ClientMessage::Redo => edit(app, ProjectStore::redo),
        ClientMessage::Command { command, params } => {
            let (result, change) = run_command(app, "browser", &command, params)?;
            let mut reply = ack(&change);
            if let Some(map) = reply.as_object_mut() {
                map.insert("result".to_string(), result);
            }
            Ok(reply)
        }
        ClientMessage::Frame(spec) => {
            // JPEG encodes and transfers faster than PNG while the user scrubs.
            let frame = render_frame(app, &spec, ExportFormat::Jpeg)?;
            Ok(json!({
                "type": "frame",
                "revision": frame.revision,
                "t": frame.t,
                "mime": frame.mime,
                "data": STANDARD.encode(&frame.bytes),
                "renderMs": frame.render_ms,
            }))
        }
        ClientMessage::Reload { path } => {
            let real = resolve_html_path(&path).ok().and_then(|p| fs::canonicalize(p).ok());
            // The served file itself may be missing for a moment.
            if real.as_ref().unwrap_or(&path) != &app.html_path {
                return Err(
                    HfError::new("wrong-project", "This studio serves another project").with_hint(format!("It serves {}", app.html_path.display()))
                );
            }
            app.reload().map(|change| ack(&change))
        }
        ClientMessage::Ping => Ok(json!({ "type": "pong" })),
    }
}

fn ack(change: &Change) -> Value {
    json!({
        "type": "ack",
        "revision": change.revision,
        "changed": change.changed,
        "htmlChanged": change.html_changed,
        "warnings": change.warnings,
    })
}

fn error_text(id: Option<Value>, e: &HfError) -> String {
    with_id(json!({ "type": "error", "error": e }), id)
}

fn with_id(mut reply: Value, id: Option<Value>) -> String {
    if let (Some(map), Some(id)) = (reply.as_object_mut(), id) {
        map.insert("id".to_string(), id);
    }
    reply.to_string()
}
