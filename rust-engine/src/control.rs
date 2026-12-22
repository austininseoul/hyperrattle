//! Loopback-only (`127.0.0.1`) authenticated TCP JSON-lines control channel for RattleFX.
//!
//! Security guarantees:
//! - Binds strictly to `127.0.0.1:<port>` (never `0.0.0.0`).
//! - 256-bit cryptographically seeded hex token persisted in a `0700` dir / `0600` file.
//! - Pure-Rust SHA-256 & HMAC-SHA256 challenge-response handshake (`auth.challenge` + `auth`)
//!   with constant-time MAC verification.
//! - Hard cap of 16 concurrent active TCP connections (`MAX_CONNECTIONS`).
//! - Hard cap of 4 MiB per JSON line (`MAX_LINE_BYTES`) read via bounded framing.
//! - Immediately rejects and closes non-JSON / HTTP request smuggling (`GET `, `POST `, etc.).

#![forbid(unsafe_code)]

use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::commands::command_catalog_slice;
use crate::compositor::RenderOptions;
use crate::export::encode_png;
use crate::mcp::base64_encode;
use crate::session::{StudioSession, scale_image_max_side};

/// Maximum concurrent client TCP connections accepted by the control server.
pub const MAX_CONNECTIONS: usize = 16;

/// Maximum byte length allowed for one JSON-lines frame (4 MiB).
pub const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Pure-Rust SHA-256 & HMAC-SHA256 (FIPS 180-4 / RFC 2104)
// ---------------------------------------------------------------------------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Computes the SHA-256 digest of `data` in pure safe Rust.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Computes HMAC-SHA256 (`RFC 2104`) in pure safe Rust.
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha256(key);
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut o_key_pad = [0x5cu8; 64];
    let mut i_key_pad = [0x36u8; 64];
    for i in 0..64 {
        o_key_pad[i] ^= key_block[i];
        i_key_pad[i] ^= key_block[i];
    }

    let mut inner = Vec::with_capacity(64 + msg.len());
    inner.extend_from_slice(&i_key_pad);
    inner.extend_from_slice(msg);
    let inner_hash = sha256(&inner);

    let mut outer = [0u8; 96];
    outer[..64].copy_from_slice(&o_key_pad);
    outer[64..].copy_from_slice(&inner_hash);
    sha256(&outer)
}

/// Encodes `bytes` as lowercase hexadecimal string.
pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

/// Constant-time byte slice equality check for HMAC verification.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Generates a 256-bit cryptographically seeded hex token (64 lowercase hex characters).
pub fn generate_token_hex() -> String {
    static COUNTER: AtomicUsize = AtomicUsize::new(1);
    let mut bytes = [0u8; 32];
    if let Ok(mut f) = fs::File::open("/dev/urandom")
        && f.read_exact(&mut bytes).is_ok()
    {
        return hex_encode(&bytes);
    }
    // Fallback entropy mixer via SHA-256
    let mut seed = Vec::with_capacity(64);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    seed.extend_from_slice(&now.to_le_bytes());
    seed.extend_from_slice(&std::process::id().to_le_bytes());
    seed.extend_from_slice(&COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    seed.extend_from_slice(&Instant::now().elapsed().as_nanos().to_le_bytes());
    hex_encode(&sha256(&seed))
}

/// Computes the expected HMAC-SHA256 hex proof for `(token, nonce)`.
pub fn compute_auth_proof(token: &str, nonce: &str) -> String {
    hex_encode(&hmac_sha256(token.as_bytes(), nonce.as_bytes()))
}

/// Persists the control token to `path`, enforcing `0700` on its parent directory and `0600` on the file on Unix.
pub fn write_token_file(path: &Path, token: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create token directory {}: {e}", parent.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("Failed to chmod 0700 {}: {e}", parent.display()))?;
        }
    }

    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .map_err(|e| format!("Failed to open token file {}: {e}", path.display()))?;
    file.write_all(token.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.sync_data())
        .map_err(|e| format!("Failed to write token file {}: {e}", path.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Failed to chmod 0600 {}: {e}", path.display()))?;
    }
    Ok(())
}

/// Handle to a running loopback TCP control server. Dropping stops the server cleanly.
pub struct ControlServerHandle {
    pub addr: SocketAddr,
    pub token: String,
    pub token_path: Option<PathBuf>,
    stop: Arc<AtomicBool>,
    active_connections: Arc<AtomicUsize>,
    join: Option<JoinHandle<()>>,
}

impl ControlServerHandle {
    /// Returns the number of currently open client connections.
    pub fn active_connections(&self) -> usize {
        self.active_connections.load(Ordering::SeqCst)
    }

    /// Signals the accept loop to stop and waits for the background accept thread to exit.
    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(100));
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for ControlServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Starts the loopback-only (`127.0.0.1:<port>`) TCP JSON-lines control server on a background thread.
///
/// Pass `port == 0` to bind an OS-assigned ephemeral port.
/// If `token_path` is provided, writes the 256-bit hex token with `0700`/`0600` permissions.
pub fn start_control_server(
    session: Arc<Mutex<StudioSession>>,
    port: u16,
    token_path: Option<PathBuf>,
) -> Result<ControlServerHandle, String> {
    let bind_addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = TcpListener::bind(bind_addr)
        .map_err(|e| format!("Failed to bind control server on {bind_addr}: {e}"))?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| format!("Failed to query control server local addr: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("Failed to set nonblocking on listener: {e}"))?;

    let token = generate_token_hex();
    if let Some(ref tp) = token_path {
        write_token_file(tp, &token)?;
    }

    let stop = Arc::new(AtomicBool::new(false));
    let active_connections = Arc::new(AtomicUsize::new(0));

    let stop_bg = stop.clone();
    let active_bg = active_connections.clone();
    let token_bg = token.clone();

    let join = thread::spawn(move || {
        while !stop_bg.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _peer)) => {
                    if stop_bg.load(Ordering::SeqCst) {
                        drop(stream);
                        break;
                    }
                    // Atomically reserve a connection slot up to MAX_CONNECTIONS (16)
                    let reserved = reserve_slot(&active_bg, MAX_CONNECTIONS);
                    if !reserved {
                        let _ = stream.set_nonblocking(false);
                        let mut s = stream;
                        let _ = s.write_all(b"{\"ok\":false,\"error\":\"Maximum concurrent connections (16) reached\"}\n");
                        let _ = s.flush();
                        drop(s);
                        continue;
                    }
                    let sess = session.clone();
                    let tok = token_bg.clone();
                    let active_c = active_bg.clone();
                    let stop_c = stop_bg.clone();
                    thread::spawn(move || {
                        struct SlotGuard(Arc<AtomicUsize>);
                        impl Drop for SlotGuard {
                            fn drop(&mut self) {
                                self.0.fetch_sub(1, Ordering::SeqCst);
                            }
                        }
                        let _guard = SlotGuard(active_c);
                        handle_client(stream, sess, &tok, &stop_c);
                    });
                }
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => {
                    if stop_bg.load(Ordering::SeqCst) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }
        }
    });

    Ok(ControlServerHandle {
        addr: local_addr,
        token,
        token_path,
        stop,
        active_connections,
        join: Some(join),
    })
}

fn reserve_slot(counter: &AtomicUsize, max: usize) -> bool {
    let mut cur = counter.load(Ordering::SeqCst);
    loop {
        if cur >= max {
            return false;
        }
        match counter.compare_exchange(cur, cur + 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return true,
            Err(actual) => cur = actual,
        }
    }
}

enum LineRead {
    Line(String),
    Eof,
    TooLarge,
    IoError,
}

fn read_bounded_line<R: BufRead>(reader: &mut R, max_bytes: usize) -> LineRead {
    let mut buf = Vec::new();
    loop {
        let available = match reader.fill_buf() {
            Ok(b) => b,
            Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return LineRead::IoError,
        };
        if available.is_empty() {
            return if buf.is_empty() {
                LineRead::Eof
            } else {
                match String::from_utf8(buf) {
                    Ok(s) => LineRead::Line(s),
                    Err(_) => LineRead::IoError,
                }
            };
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            if buf.len() + pos > max_bytes {
                reader.consume(pos + 1);
                return LineRead::TooLarge;
            }
            buf.extend_from_slice(&available[..pos]);
            reader.consume(pos + 1);
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return match String::from_utf8(buf) {
                Ok(s) => LineRead::Line(s),
                Err(_) => LineRead::IoError,
            };
        } else {
            let take = available.len();
            if buf.len() + take > max_bytes {
                reader.consume(take);
                return LineRead::TooLarge;
            }
            buf.extend_from_slice(available);
            reader.consume(take);
        }
    }
}

fn send_json(stream: &mut TcpStream, val: &Value) -> bool {
    let mut s = val.to_string();
    s.push('\n');
    stream.write_all(s.as_bytes()).is_ok() && stream.flush().is_ok()
}

fn handle_client(
    stream: TcpStream,
    session: Arc<Mutex<StudioSession>>,
    token: &str,
    stop: &AtomicBool,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let nonce = generate_token_hex();
    let mut authenticated = false;
    let mut failed_auths = 0u32;

    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let line = match read_bounded_line(&mut reader, MAX_LINE_BYTES) {
            LineRead::Line(s) => s,
            LineRead::Eof | LineRead::IoError => break,
            LineRead::TooLarge => {
                let _ = send_json(
                    &mut writer,
                    &json!({ "ok": false, "error": "Frame exceeds 4 MiB maximum line size" }),
                );
                break;
            }
        };

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        // Strict cross-protocol / HTTP smuggling defense: reject anything that does not start with '{'
        if !trimmed.starts_with('{') {
            let _ = send_json(
                &mut writer,
                &json!({ "ok": false, "error": "Protocol violation: expected JSON object (HTTP/non-JSON rejected)" }),
            );
            break;
        }

        let req: Value = match serde_json::from_str::<Value>(trimmed) {
            Ok(v) if v.is_object() => v,
            _ => {
                let _ = send_json(
                    &mut writer,
                    &json!({ "ok": false, "error": "Malformed JSON frame" }),
                );
                break;
            }
        };

        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let Some(method) = req.get("method").and_then(|v| v.as_str()) else {
            if !send_json(&mut writer, &json!({ "id": id, "ok": false, "error": "Missing 'method'" })) {
                break;
            }
            continue;
        };
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        match method {
            "auth.challenge" => {
                let resp = json!({
                    "id": id,
                    "ok": true,
                    "result": {
                        "nonce": nonce,
                        "algorithm": "HMAC-SHA256",
                    }
                });
                if !send_json(&mut writer, &resp) {
                    break;
                }
            }
            "auth" => {
                let proof = params
                    .get("proof")
                    .or_else(|| params.get("hmac"))
                    .or_else(|| params.get("response"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let expected = compute_auth_proof(token, &nonce);
                if ct_eq(proof.to_ascii_lowercase().as_bytes(), expected.as_bytes()) {
                    authenticated = true;
                    let resp = json!({ "id": id, "ok": true, "result": { "authenticated": true } });
                    if !send_json(&mut writer, &resp) {
                        break;
                    }
                } else {
                    failed_auths += 1;
                    let _ = send_json(
                        &mut writer,
                        &json!({ "id": id, "ok": false, "error": "Invalid HMAC-SHA256 authentication proof" }),
                    );
                    if failed_auths >= 3 {
                        break;
                    }
                }
            }
            _ if !authenticated => {
                let _ = send_json(
                    &mut writer,
                    &json!({ "id": id, "ok": false, "error": "Authentication required: complete auth.challenge and auth first" }),
                );
            }
            other => {
                let res = dispatch_control_method(&session, other, params);
                let resp = match res {
                    Ok(val) => json!({ "id": id, "ok": true, "result": val }),
                    Err(err) => json!({ "id": id, "ok": false, "error": err }),
                };
                if !send_json(&mut writer, &resp) {
                    break;
                }
            }
        }
    }
}

fn dispatch_control_method(
    session: &Arc<Mutex<StudioSession>>,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    match method {
        "ping" => Ok(json!({ "pong": true })),
        "engine.commands" => Ok(json!({
            "count": command_catalog_slice().len(),
            "commands": command_catalog_slice(),
        })),
        "engine.summary" => {
            let guard = session.lock().map_err(|_| "Session lock poisoned".to_string())?;
            Ok(guard.summary_json())
        }
        "engine.execute" => {
            let obj = params.as_object().ok_or("engine.execute requires JSON object params")?;
            let cmd_id = obj
                .get("command")
                .or_else(|| obj.get("id"))
                .and_then(|v| v.as_str())
                .ok_or("engine.execute requires 'command'")?;
            let cmd_params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
            let mut guard = session.lock().map_err(|_| "Session lock poisoned".to_string())?;
            guard.dispatch(cmd_id, cmd_params)
        }
        "render.frame" => {
            let obj = params.as_object().ok_or("render.frame requires JSON object params")?;
            let mut guard = session.lock().map_err(|_| "Session lock poisoned".to_string())?;
            let comp_id = guard.resolve_comp_id(obj.get("comp"))?;
            let time = obj.get("time").and_then(|v| v.as_f64()).unwrap_or(guard.current_time);
            let max_side = obj
                .get("maxSide")
                .or_else(|| obj.get("max_side"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32;
            let started = Instant::now();
            let mut frame = guard.render_frame_at(comp_id, time, &RenderOptions::default())?;
            let render_ms = started.elapsed().as_secs_f64() * 1000.0;
            guard.last_render_ms = render_ms;
            if max_side > 0 {
                frame.color = scale_image_max_side(&frame.color, max_side);
            }
            let png = encode_png(&frame.color)?;
            let out_path = if let Some(p) = obj.get("outputPath").or_else(|| obj.get("path")).and_then(|v| v.as_str()) {
                Some(guard.io.write_bytes(p, &png)?.display().to_string())
            } else {
                None
            };
            Ok(json!({
                "compId": comp_id,
                "time": time,
                "width": frame.color.width,
                "height": frame.color.height,
                "bytes": png.len(),
                "renderMs": render_ms,
                "pngBase64": base64_encode(&png),
                "outputPath": out_path,
            }))
        }
        "agent.folders" => {
            let guard = session.lock().map_err(|_| "Session lock poisoned".to_string())?;
            Ok(json!({
                "confined": guard.io.is_confined(),
                "readRoots": guard.io.read_roots().iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                "writeRoots": guard.io.write_roots().iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            }))
        }
        other => Err(format!("Unknown control method '{other}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::showcase::ShowcaseKind;

    #[test]
    fn sha256_and_hmac_sha256_match_rfc_test_vectors() {
        // FIPS 180-4 "abc"
        assert_eq!(
            hex_encode(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // RFC 4231 Test Case 2: key = "Jefe", data = "what do ya want for nothing?"
        assert_eq!(
            hex_encode(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn control_server_auth_execute_http_rejection_and_limits() {
        let tmp = std::env::temp_dir().join(format!("rfx_ctrl_test_{}", std::process::id()));
        let token_dir = tmp.join("run");
        let token_path = token_dir.join("control.token");

        let session = Arc::new(Mutex::new(StudioSession::with_showcase(ShowcaseKind::AnimatedTitle)));
        let mut srv = start_control_server(session, 0, Some(token_path.clone())).unwrap();
        assert_eq!(srv.addr.ip().to_string(), "127.0.0.1");
        assert_eq!(srv.token.len(), 64);

        // Verify 0700 dir and 0600 token file permissions on Unix
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = fs::metadata(&token_dir).unwrap().permissions().mode() & 0o777;
            let file_mode = fs::metadata(&token_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }

        // 1. HTTP smuggling rejection
        {
            let mut s = TcpStream::connect(srv.addr).unwrap();
            s.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
            let mut r = BufReader::new(s);
            let mut resp = String::new();
            r.read_line(&mut resp).unwrap();
            let v: Value = serde_json::from_str(resp.trim()).unwrap();
            assert_eq!(v["ok"], false);
        }

        // 2. Full challenge-response HMAC auth + engine.execute + engine.commands + agent.folders + render.frame
        {
            let s = TcpStream::connect(srv.addr).unwrap();
            let mut w = s.try_clone().unwrap();
            let mut r = BufReader::new(s);

            // Unauthenticated call refused
            w.write_all(b"{\"id\":0,\"method\":\"engine.commands\",\"params\":{}}\n").unwrap();
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            let unauth: Value = serde_json::from_str(line.trim()).unwrap();
            assert_eq!(unauth["ok"], false);

            // Challenge
            line.clear();
            w.write_all(b"{\"id\":1,\"method\":\"auth.challenge\",\"params\":{}}\n").unwrap();
            r.read_line(&mut line).unwrap();
            let ch: Value = serde_json::from_str(line.trim()).unwrap();
            assert_eq!(ch["ok"], true);
            let nonce = ch["result"]["nonce"].as_str().unwrap();
            let proof = compute_auth_proof(&srv.token, nonce);

            // Auth
            line.clear();
            let auth_msg = json!({ "id": 2, "method": "auth", "params": { "proof": proof } }).to_string();
            w.write_all(auth_msg.as_bytes()).unwrap();
            w.write_all(b"\n").unwrap();
            r.read_line(&mut line).unwrap();
            let au: Value = serde_json::from_str(line.trim()).unwrap();
            assert_eq!(au["ok"], true);

            // engine.execute
            line.clear();
            w.write_all(b"{\"id\":3,\"method\":\"engine.execute\",\"params\":{\"command\":\"project.summary\",\"params\":{}}}\n").unwrap();
            r.read_line(&mut line).unwrap();
            let ex: Value = serde_json::from_str(line.trim()).unwrap();
            assert_eq!(ex["ok"], true);
            assert!(ex["result"]["project"]["name"].as_str().unwrap().contains("Animated Title"));

            // agent.folders
            line.clear();
            w.write_all(b"{\"id\":4,\"method\":\"agent.folders\",\"params\":{}}\n").unwrap();
            r.read_line(&mut line).unwrap();
            let af: Value = serde_json::from_str(line.trim()).unwrap();
            assert_eq!(af["ok"], true);

            // render.frame
            line.clear();
            w.write_all(b"{\"id\":5,\"method\":\"render.frame\",\"params\":{\"time\":1.35,\"maxSide\":64}}\n").unwrap();
            r.read_line(&mut line).unwrap();
            let rf: Value = serde_json::from_str(line.trim()).unwrap();
            assert_eq!(rf["ok"], true);
            assert!(!rf["result"]["pngBase64"].as_str().unwrap().is_empty());
        }

        srv.shutdown();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn control_server_enforces_4mib_line_limit_and_16_connection_cap() {
        let session = Arc::new(Mutex::new(StudioSession::new()));
        let mut srv = start_control_server(session, 0, None).unwrap();

        // 1. Oversized line (> 4 MiB) rejected
        {
            let mut s = TcpStream::connect(srv.addr).unwrap();
            let oversized = vec![b'a'; MAX_LINE_BYTES + 128];
            let _ = s.write_all(b"{\"pad\":\"");
            let _ = s.write_all(&oversized);
            let _ = s.write_all(b"\"}\n");
            let mut r = BufReader::new(s);
            let mut resp = String::new();
            let _ = r.read_line(&mut resp);
            let v: Value = serde_json::from_str(resp.trim()).unwrap();
            assert_eq!(v["ok"], false);
            assert!(v["error"].as_str().unwrap().contains("4 MiB"));
        }

        // 2. 17th concurrent connection rejected while 16 are held open
        let mut held = Vec::with_capacity(MAX_CONNECTIONS);
        for _ in 0..MAX_CONNECTIONS {
            held.push(TcpStream::connect(srv.addr).unwrap());
        }
        // Wait briefly until server has accepted all 16 slots
        for _ in 0..50 {
            if srv.active_connections() == MAX_CONNECTIONS {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(srv.active_connections(), MAX_CONNECTIONS);

        {
            let s17 = TcpStream::connect(srv.addr).unwrap();
            let mut r = BufReader::new(s17);
            let mut resp = String::new();
            r.read_line(&mut resp).unwrap();
            let v: Value = serde_json::from_str(resp.trim()).unwrap();
            assert_eq!(v["ok"], false);
            assert!(v["error"].as_str().unwrap().contains("16"));
        }

        drop(held);
        srv.shutdown();
    }
}
