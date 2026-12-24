//! Tells a running studio that a project file changed.

use std::fs;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::http::Uri;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{HandshakeError, Message};

use crate::error::HfError;
use crate::store::resolve_html_path;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

/// Sends `{"type":"reload","path":...}` to the studio WebSocket and waits for its acknowledgement.
/// Returns the studio's revision.
pub fn notify_reload(ws_url: &str, html_path: &Path) -> Result<u64, HfError> {
    let html_path = fs::canonicalize(resolve_html_path(html_path)?)
        .map_err(|e| HfError::new("not-found", format!("Cannot open {}: {e}", html_path.display())))?;
    let path = html_path.to_str().ok_or_else(|| HfError::new("invalid-path", "The project path is not valid UTF-8"))?;

    let stream = connect(ws_url)?;
    // The studio's `hello` and `html` messages hold a whole document, whatever its size.
    let config = WebSocketConfig::default().max_message_size(None).max_frame_size(None);
    let (mut socket, _) = tungstenite::client::client_with_config(ws_url, stream, Some(config)).map_err(|e| match e {
        HandshakeError::Failure(e) => refused(ws_url, e),
        HandshakeError::Interrupted(_) => timed_out(ws_url),
    })?;
    socket.send(Message::text(json!({ "type": "reload", "id": "reload", "path": path }).to_string())).map_err(|e| refused(ws_url, e))?;

    let deadline = Instant::now() + REPLY_TIMEOUT;
    while Instant::now() < deadline {
        let text = match socket.read() {
            Ok(Message::Text(text)) => text,
            Ok(Message::Close(_)) => break,
            Ok(_) => continue,
            Err(e) => return Err(refused(ws_url, e)),
        };
        let reply: Value = serde_json::from_str(&text).map_err(|e| HfError::new("studio-protocol", format!("The studio sent invalid JSON: {e}")))?;
        if reply["id"] != "reload" {
            continue;
        }
        let _ = socket.close(None);
        if let Some(revision) = reply["revision"].as_u64().filter(|_| reply["type"] == "ack") {
            return Ok(revision);
        }
        let field = |name: &str| reply["error"][name].as_str();
        let mut error = HfError::new(field("code").unwrap_or("studio-protocol"), field("message").unwrap_or("The studio sent an unexpected reply"));
        error.hint = field("hint").map(str::to_string);
        return Err(error);
    }
    Err(timed_out(ws_url))
}

fn connect(ws_url: &str) -> Result<TcpStream, HfError> {
    let invalid = || {
        HfError::new("invalid-studio-url", format!("Not a ws:// address: {ws_url}"))
            .with_hint("Use the address `hyperframes preview` prints, such as ws://127.0.0.1:4310/ws")
    };
    let uri: Uri = ws_url.parse().map_err(|_| invalid())?;
    let host = uri.host().filter(|_| uri.scheme_str() == Some("ws")).ok_or_else(invalid)?;
    let target = (host.trim_matches(['[', ']']), uri.port_u16().unwrap_or(80));

    let mut failure = "the name has no address".to_string();
    for addr in target.to_socket_addrs().map_err(|e| unreachable_studio(ws_url, &e.to_string()))? {
        let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).and_then(|s| {
            s.set_read_timeout(Some(REPLY_TIMEOUT))?;
            s.set_write_timeout(Some(REPLY_TIMEOUT))?;
            Ok(s)
        });
        match stream {
            Ok(stream) => return Ok(stream),
            Err(e) => failure = e.to_string(),
        }
    }
    Err(unreachable_studio(ws_url, &failure))
}

fn unreachable_studio(ws_url: &str, reason: &str) -> HfError {
    HfError::new("studio-unreachable", format!("Cannot connect to the studio at {ws_url}: {reason}")).with_hint("Start it with `hyperframes preview`")
}

fn refused(ws_url: &str, e: tungstenite::Error) -> HfError {
    match &e {
        tungstenite::Error::Io(io) if matches!(io.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => timed_out(ws_url),
        _ => HfError::new("studio-error", format!("The studio at {ws_url} did not accept the message: {e}")),
    }
}

fn timed_out(ws_url: &str) -> HfError {
    HfError::new("studio-timeout", format!("The studio at {ws_url} did not answer in time"))
}
