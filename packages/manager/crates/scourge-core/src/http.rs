// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Minimal loopback HTTP server used by the UI-facing services.
//!
//! Qt 5 QML has XMLHttpRequest but no practical Unix-socket client, so the
//! UI pollers speak a small JSON-over-HTTP protocol. Every service binds
//! 127.0.0.1 only; this is a local trusted-owner surface, not a network API.
//!
//! The control route is the exception: it is a mode-0600 Unix socket at
//! `/run/scourge/control.sock`, and its handler also receives the dialer's
//! `SO_PEERCRED` uid. On this platform that uid is 0 for every package
//! daemon, so it is recorded as evidence and never used as identity
//! (docs/26 §3).

use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_slice(&self.body).context("invalid JSON request body")
    }
    pub fn param(&self, name: &str) -> Option<&str> {
        self.query.get(name).map(|s| s.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

impl Response {
    pub fn json<T: Serialize>(status: u16, value: &T) -> Response {
        match serde_json::to_vec(value) {
            Ok(body) => Response {
                status,
                content_type: "application/json".into(),
                body,
                headers: Vec::new(),
            },
            Err(e) => Response::text(500, &format!("{{\"error\":\"{e}\"}}")),
        }
    }
    pub fn text(status: u16, text: &str) -> Response {
        Response {
            status,
            content_type: "text/plain; charset=utf-8".into(),
            body: text.as_bytes().to_vec(),
            headers: Vec::new(),
        }
    }
    pub fn error(status: u16, message: &str) -> Response {
        Response::json(status, &serde_json::json!({"ok": false, "error": message}))
    }
}

fn read_request<R: Read>(mut stream: R) -> Result<Request> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            bail!("connection closed before headers");
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > 64 * 1024 && !buf.windows(4).any(|w| w == b"\r\n\r\n") {
            bail!("request headers too large");
        }
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    if method.is_empty() || !target.starts_with('/') {
        bail!("malformed request line");
    }
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), parse_query(q)),
        None => (target.clone(), HashMap::new()),
    };
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if len > 16 * 1024 * 1024 {
        bail!("request body too large");
    }
    while buf.len() < header_end + len {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = if buf.len() >= header_end {
        buf[header_end..(header_end + len).min(buf.len())].to_vec()
    } else {
        Vec::new()
    };
    Ok(Request {
        method,
        path,
        query,
        headers,
        body,
    })
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in q.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let decode = |s: &str| {
            let s = s.replace('+', " ");
            let bytes = s.as_bytes();
            let mut out = Vec::new();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'%' && i + 2 < bytes.len() {
                    if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                        out.push(b);
                        i += 3;
                        continue;
                    }
                }
                out.push(bytes[i]);
                i += 1;
            }
            String::from_utf8_lossy(&out).to_string()
        };
        out.insert(decode(k), decode(v));
    }
    out
}

fn write_response<W: Write>(mut stream: W, resp: &Response) -> Result<()> {
    let reason = match resp.status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        507 => "Insufficient Storage",
        _ => "Error",
    };
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n",
        resp.status, reason, resp.content_type, resp.body.len()
    );
    for (name, value) in &resp.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&resp.body)?;
    stream.flush()?;
    Ok(())
}

/// Serve until the process exits. The handler runs on a worker thread per
/// connection and must be `Send + Sync`.
pub fn serve<F>(bind: &str, handler: F) -> Result<()>
where
    F: Fn(Request) -> Response + Send + Sync + 'static,
{
    let listener = TcpListener::bind(bind)
        .with_context(|| format!("cannot bind {bind}"))?;
    let handler = Arc::new(handler);
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let handler = Arc::clone(&handler);
                thread::spawn(move || {
                    let response = match read_request(&stream) {
                        Ok(req) => handler(req),
                        Err(e) => Response::error(400, &e.to_string()),
                    };
                    let _ = write_response(&stream, &response);
                });
            }
            Err(e) => eprintln!("scourge http accept: {e}"),
        }
    }
    Ok(())
}

/// The dialer's uid from `SO_PEERCRED`. `None` when the kernel refuses the
/// option; the caller treats that as "not root" and refuses the route.
pub fn peer_uid(stream: &UnixStream) -> Option<u32> {
    use std::os::unix::io::AsRawFd;
    // struct ucred is pid_t, uid_t, gid_t on Linux.
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut libc::ucred as *mut libc::c_void,
            &mut len,
        )
    };
    if rc != 0 || len as usize != std::mem::size_of::<libc::ucred>() {
        return None;
    }
    Some(cred.uid)
}

/// The uid that owns a socket file, if it exists. The control route refuses a
/// dialer whose peer uid differs from it: in production that is root, and the
/// 0600 mode already keeps every other account out. It is an owner check, not
/// identity — every package daemon on the unit is root (docs/26 §3).
pub fn socket_owner(path: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|meta| meta.uid())
}

/// Serve a mode-`mode` Unix socket until the process exits. The handler also
/// receives the peer uid (see [`peer_uid`]). A leftover socket inode from a
/// crashed daemon is replaced; any other existing file is a hard error, so a
/// stray path cannot be silently overwritten.
pub fn serve_unix<F>(path: &Path, mode: u32, handler: F) -> Result<()>
where
    F: Fn(Request, Option<u32>) -> Response + Send + Sync + 'static,
{
    use std::os::unix::fs::FileTypeExt;
    use std::os::unix::fs::PermissionsExt;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => {
            std::fs::remove_file(path)
                .with_context(|| format!("cannot replace stale {}", path.display()))?;
        }
        Ok(_) => bail!("{} exists and is not a socket", path.display()),
        Err(_) => {}
    }
    let listener = UnixListener::bind(path)
        .with_context(|| format!("cannot bind {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .with_context(|| format!("cannot set mode {mode:o} on {}", path.display()))?;
    let handler = Arc::new(handler);
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let handler = Arc::clone(&handler);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
                    let uid = peer_uid(&stream);
                    let response = match read_request(&stream) {
                        Ok(req) => handler(req, uid),
                        Err(e) => Response::error(400, &e.to_string()),
                    };
                    let _ = write_response(&stream, &response);
                });
            }
            Err(e) => eprintln!("scourge control accept: {e}"),
        }
    }
    Ok(())
}
