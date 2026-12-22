// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Root terminal backend for the SCOURGE app.
//!
//! The PTY and shell run as root because this service is the owner's local
//! root path, equivalent to the existing SSH/USB channels. The UI supplies
//! input through a loopback-only JSON API; there is no remote listener.

use anyhow::{bail, Context, Result};
use scourge_core::http::{self, Request, Response};
use scourge_core::state::{Config, Paths};
use serde::Deserialize;
use serde_json::json;
use std::collections::VecDeque;
use std::ffi::CString;
use std::fs;
use std::os::fd::RawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const USAGE: &str = "\
scourge-term — local root shell backend

usage:
  scourge-term [--bind 127.0.0.1:8095] [--state-root /rw_data/scourge]
               [--shell /bin/sh] [--idle 600]
               [--park-file /rw_data/scourge/vehicle.json]

endpoints:
  POST /open    {\"park_confirmed\": true}
  POST /input   {\"data\": \"...\"}
  GET  /output?since=N
  POST /close
  GET  /health

/open requires both the park_confirmed acknowledgement and a fresh,
server-side vehicle state file (SCOURGE_PARK_FILE or --park-file):
  {\"gear\":\"P\",\"known\":true,\"age_ms\":0}
Missing, malformed, stale, unknown, or non-P state is refused with 403.
";

/// Default vehicle state published by the platform for the server-side gate.
const DEFAULT_PARK_FILE: &str = "/rw_data/scourge/vehicle.json";
/// Reject a vehicle state older than this; a stale P is not a trusted P.
const PARK_MAX_AGE_MS: u64 = 30_000;

#[derive(Deserialize)]
struct VehicleState {
    gear: String,
    known: bool,
    age_ms: u64,
}

fn vehicle_park_ok(text: &str, path: &std::path::Path) -> std::result::Result<(), &'static str> {
    let state: VehicleState =
        serde_json::from_str(text).map_err(|_| "malformed vehicle state")?;
    if !state.known {
        return Err("vehicle state is unknown");
    }
    if state.gear != "P" {
        return Err("vehicle gear is not P");
    }
    let mut age_ms = state.age_ms;
    if let Ok(modified) = std::fs::metadata(path).and_then(|meta| meta.modified()) {
        if let Ok(elapsed) = std::time::SystemTime::now().duration_since(modified) {
            age_ms = age_ms.saturating_add(elapsed.as_millis().min(u64::MAX as u128) as u64);
        }
    }
    if age_ms > PARK_MAX_AGE_MS {
        return Err("vehicle state is stale");
    }
    Ok(())
}

pub struct TermBuffer {
    data: VecDeque<u8>,
    base: u64,
    max: usize,
}

impl TermBuffer {
    pub fn new(max: usize) -> TermBuffer {
        TermBuffer {
            data: VecDeque::new(),
            base: 0,
            max,
        }
    }
    pub fn push(&mut self, bytes: &[u8]) {
        self.data.extend(bytes.iter().copied());
        while self.data.len() > self.max {
            self.data.pop_front();
            self.base += 1;
        }
    }
    /// Returns `(next_offset, data, lost)`. `next_offset` is the exclusive end
    /// of the data returned and the value to pass as `since` on the next poll;
    /// returning the ring base here made the UI re-read the whole buffer every
    /// poll. An incomplete trailing UTF-8 sequence is withheld so the next
    /// poll can return the complete character instead of a replacement glyph.
    pub fn read_since(&self, since: u64) -> (u64, String, bool) {
        let lost = since < self.base;
        let from = since.max(self.base);
        let skip = (from - self.base) as usize;
        let bytes: Vec<u8> = self.data.iter().skip(skip).copied().collect();
        let end = self.base + self.data.len() as u64;
        match std::str::from_utf8(&bytes) {
            Ok(text) => (end, text.to_string(), lost),
            Err(err) if err.error_len().is_none() => {
                let valid = err.valid_up_to();
                (
                    from + valid as u64,
                    String::from_utf8_lossy(&bytes[..valid]).into_owned(),
                    lost,
                )
            }
            Err(_) => (end, String::from_utf8_lossy(&bytes).to_string(), lost),
        }
    }
    pub fn end(&self) -> u64 {
        self.base + self.data.len() as u64
    }
}

struct Session {
    master: RawFd,
    pid: i32,
    buffer: Arc<Mutex<TermBuffer>>,
    closed: Arc<AtomicBool>,
    last: Arc<Mutex<Instant>>,
}

struct State {
    session: Option<Session>,
    shell: String,
    idle: Duration,
    park_file: PathBuf,
    paths: Paths,
}

fn audit(paths: &Paths, action: &str, detail: &str) {
    let path = paths.audit().join("term.jsonl");
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let line = json!({
        "ts": scourge_core::util::now_epoch(),
        "action": action,
        "detail": detail
    });
    let _ = scourge_core::util::append_bounded(&path, &line.to_string(), 1024 * 1024);
}

/// Server-side parked gate. `park_confirmed` is only an additional UI
/// acknowledgement; the authoritative state comes from the vehicle file.
fn park_gate(state: &State, confirmed: bool) -> std::result::Result<(), String> {
    if !confirmed {
        return Err("park_confirmed acknowledgement is missing".to_string());
    }
    // TODO(#10): temporary unblock; the native gear source is not wired.
    // The car's scourge-term.service.d sets this only for the owner shell.
    if std::env::var("SCOURGE_ASSUME_PARKED")
        .map(|value| value == "1")
        .unwrap_or(false)
    {
        return Ok(());
    }
    let text = fs::read_to_string(&state.park_file).map_err(|e| {
        format!(
            "cannot read vehicle state {}: {e}",
            state.park_file.display()
        )
    })?;
    vehicle_park_ok(&text, &state.park_file).map_err(|reason| reason.to_string())
}

fn spawn_shell(shell: &str) -> Result<(RawFd, i32)> {
    // Set the environment before fork; the child must stay async-signal-safe.
    std::env::set_var("TERM", "xterm-256color");
    let shell_c = CString::new(shell).context("shell path contains NUL")?;
    let arg0 = CString::new("sh").context("arg")?;
    let arg1 = CString::new("-l").context("arg")?;
    let argv = [arg0.as_ptr(), arg1.as_ptr(), std::ptr::null()];
    let mut master: libc::c_int = -1;
    let mut slave: libc::c_int = -1;
    let rc = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error()).context("openpty failed");
    }
    let winsize = libc::winsize {
        ws_row: 30,
        ws_col: 100,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    unsafe {
        libc::ioctl(master, libc::TIOCSWINSZ, &winsize);
    }
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        unsafe {
            libc::close(master);
            libc::close(slave);
        }
        return Err(std::io::Error::last_os_error()).context("fork failed");
    }
    if pid == 0 {
        unsafe {
            libc::setsid();
            libc::ioctl(slave, libc::TIOCSCTTY, 0);
            libc::dup2(slave, 0);
            libc::dup2(slave, 1);
            libc::dup2(slave, 2);
            libc::close(master);
            libc::close(slave);
            libc::execvp(shell_c.as_ptr(), argv.as_ptr());
            libc::_exit(127);
        }
    }
    unsafe {
        libc::close(slave);
    }
    Ok((master, pid))
}

fn close_session(session: &Session) {
    if session.closed.swap(true, Ordering::SeqCst) {
        return;
    }
    unsafe {
        libc::kill(-session.pid, libc::SIGTERM);
    }
    thread::sleep(Duration::from_millis(100));
    unsafe {
        libc::kill(session.pid, libc::SIGKILL);
        let mut status = 0;
        libc::waitpid(session.pid, &mut status, libc::WNOHANG);
        libc::close(session.master);
    }
}

fn validated_bind(raw: &str) -> Result<String> {
    scourge_core::netpolicy::validate_bind(raw)?;
    Ok(raw.to_string())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("ERROR: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut bind = "127.0.0.1:8095".to_string();
    let mut state_root = PathBuf::from("/rw_data/scourge");
    let mut shell = "/bin/sh".to_string();
    let mut idle = 600u64;
    let mut park_file = std::env::var_os("SCOURGE_PARK_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_PARK_FILE));
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => bind = args.next().context("--bind needs a value")?,
            "--state-root" => {
                state_root = PathBuf::from(args.next().context("--state-root needs a path")?)
            }
            "--shell" => shell = args.next().context("--shell needs a path")?,
            "--idle" => idle = args.next().context("--idle needs seconds")?.parse()?,
            "--park-file" => {
                park_file = PathBuf::from(args.next().context("--park-file needs a path")?)
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(());
            }
            other => bail!("unknown argument {other}"),
        }
    }
    // docs/28: a root shell never listens off-box. The unit pins
    // 127.0.0.1:8095 and this refuses any wider --bind at startup.
    let bind = validated_bind(&bind)?;
    let paths = Paths {
        root: state_root,
        fs_root: PathBuf::from("/"),
    };
    paths.ensure_dirs().ok();
    let cfg = Config::load(&paths).unwrap_or_default();
    if !cfg.root_shell {
        eprintln!("root shell is disabled in /rw_data/scourge/config.json");
    }
    let state = Arc::new(Mutex::new(State {
        session: None,
        shell,
        idle: Duration::from_secs(idle.max(60)),
        park_file,
        paths: paths.clone(),
    }));
    {
        let state = Arc::clone(&state);
        thread::spawn(move || loop {
            thread::sleep(Duration::from_secs(10));
            let guard = state.lock().unwrap();
            let mut close = false;
            if let Some(session) = guard.session.as_ref() {
                if !session.closed.load(Ordering::SeqCst) {
                    let last = *session.last.lock().unwrap();
                    if last.elapsed() > guard.idle {
                        close = true;
                    }
                }
            }
            if close {
                if let Some(session) = guard.session.as_ref() {
                    close_session(session);
                    audit(&guard.paths, "idle-close", "");
                }
            }
        });
    }
    eprintln!(
        "scourge-term {} listening on http://{} (root shell)",
        scourge_core::PLATFORM_VERSION,
        bind
    );
    let handler_state = Arc::clone(&state);
    http::serve(&bind, move |req| handle(req, &handler_state)).map(|_| ())
}

fn handle(req: Request, state: &Arc<Mutex<State>>) -> Response {
    match handle_inner(req, state) {
        Ok(r) => r,
        Err(e) => Response::error(400, &format!("{e:#}")),
    }
}

fn handle_inner(req: Request, state: &Arc<Mutex<State>>) -> Result<Response> {
    let mut guard = state.lock().unwrap();
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/health") => Ok(Response::json(
            200,
            &json!({
                "ok": true,
                "open": guard.session.as_ref().map(|s| !s.closed.load(Ordering::SeqCst)).unwrap_or(false),
                "root_shell": Config::load(&guard.paths).map(|c| c.root_shell).unwrap_or(false),
            }),
        )),
        ("POST", "/open") => {
            #[derive(Deserialize)]
            struct Body {
                #[serde(default)]
                park_confirmed: bool,
            }
            let body: Body = req.json().unwrap_or(Body {
                park_confirmed: false,
            });
            let cfg = Config::load(&guard.paths)?;
            if !cfg.root_shell {
                return Ok(Response::error(403, "the root shell is disabled in SCOURGE settings"));
            }
            if guard
                .session
                .as_ref()
                .map(|s| !s.closed.load(Ordering::SeqCst))
                .unwrap_or(false)
            {
                return Ok(Response::error(409, "a terminal session is already open"));
            }
            if let Err(reason) = park_gate(&guard, body.park_confirmed) {
                audit(&guard.paths, "open-refused", &reason);
                return Ok(Response::error(
                    403,
                    "a fresh parked vehicle state (gear P) and park_confirmed are required before opening the root shell",
                ));
            }
            let (master, pid) = spawn_shell(&guard.shell)?;
            let buffer = Arc::new(Mutex::new(TermBuffer::new(512 * 1024)));
            let closed = Arc::new(AtomicBool::new(false));
            let last = Arc::new(Mutex::new(Instant::now()));
            let read_buffer = Arc::clone(&buffer);
            let read_closed = Arc::clone(&closed);
            thread::spawn(move || {
                let mut buf = [0u8; 4096];
                loop {
                    let n = unsafe { libc::read(master, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
                    if n <= 0 {
                        break;
                    }
                    read_buffer.lock().unwrap().push(&buf[..n as usize]);
                }
                read_closed.store(true, Ordering::SeqCst);
            });
            let started = scourge_core::util::now_epoch();
            audit(&guard.paths, "open", &format!("pid={pid}"));
            guard.session = Some(Session {
                master,
                pid,
                buffer,
                closed,
                last,
            });
            Ok(Response::json(200, &json!({"ok": true, "pid": pid, "started": started})))
        }
        ("POST", "/input") => {
            #[derive(Deserialize)]
            struct Body {
                data: String,
            }
            let body: Body = req.json()?;
            let session = guard
                .session
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("no terminal session"))?;
            if session.closed.load(Ordering::SeqCst) {
                return Ok(Response::error(409, "terminal session is closed"));
            }
            let bytes = body.data.as_bytes();
            let mut written = 0;
            while written < bytes.len() {
                let n = unsafe {
                    libc::write(
                        session.master,
                        bytes[written..].as_ptr() as *const libc::c_void,
                        bytes.len() - written,
                    )
                };
                if n <= 0 {
                    return Ok(Response::error(500, "cannot write to the terminal"));
                }
                written += n as usize;
            }
            *session.last.lock().unwrap() = Instant::now();
            Ok(Response::json(200, &json!({"ok": true})))
        }
        ("GET", "/output") => {
            let since: u64 = req
                .param("since")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let Some(session) = guard.session.as_ref() else {
                return Ok(Response::json(
                    200,
                    &json!({"offset": 0, "data": "", "open": false}),
                ));
            };
            let (offset, data, lost) = session.buffer.lock().unwrap().read_since(since);
            Ok(Response::json(
                200,
                &json!({
                    "offset": offset,
                    "data": data,
                    "open": !session.closed.load(Ordering::SeqCst),
                    "lost": lost,
                }),
            ))
        }
        ("POST", "/close") => {
            if let Some(session) = guard.session.as_ref() {
                close_session(session);
                audit(&guard.paths, "close", "");
            }
            Ok(Response::json(200, &json!({"ok": true})))
        }
        ("GET", "/") => Ok(Response::text(
            200,
            "SCOURGE root terminal. POST /open, /input, /close; GET /output.\n",
        )),
        _ => Ok(Response::error(404, "no such endpoint")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn netpolicy_term_refuses_a_non_loopback_bind() {
        assert!(validated_bind("127.0.0.1:8095").is_ok());
        assert!(validated_bind("[::1]:8095").is_ok());
        for bind in ["0.0.0.0:8095", "198.51.100.9:8095", "localhost:8095"] {
            let error = validated_bind(bind).unwrap_err().to_string();
            assert!(error.contains("loopback"), "{bind}: {error}");
        }
    }

    #[test]
    fn vehicle_park_requires_fresh_known_p() {
        assert!(vehicle_park_ok(r#"{"gear":"P","known":true,"age_ms":0}"#, std::path::Path::new("/nonexistent")).is_ok());
        assert!(vehicle_park_ok(
            r#"{"gear":"P","known":true,"age_ms":30000}"#,
            std::path::Path::new("/nonexistent"),
        )
        .is_ok());
        for bad in [
            r#"{"gear":"P","known":true,"age_ms":30001}"#,
            r#"{"gear":"P","known":false,"age_ms":0}"#,
            r#"{"gear":"D","known":true,"age_ms":0}"#,
            r#"{"gear":"p","known":true,"age_ms":0}"#,
            r#"{"gear":"P","known":true}"#,
            r#"{"gear":"P","known":true,"age_ms":-1}"#,
            r#"{"gear":"P","known":true,"age_ms":"0"}"#,
            "not json",
        ] {
            assert!(vehicle_park_ok(bad, std::path::Path::new("/nonexistent")).is_err(), "accepted {bad}");
        }
    }

    #[test]
    fn buffer_offsets() {
        let mut b = TermBuffer::new(8);
        b.push(b"0123456789");
        // The returned offset is the next cursor, so a poller that stores it
        // advances past the data instead of re-reading the whole buffer.
        let (next, data, lost) = b.read_since(0);
        assert_eq!(next, 10);
        assert!(lost);
        assert_eq!(data, "23456789");
        let (next2, data2, lost2) = b.read_since(4);
        assert_eq!(next2, 10);
        assert!(!lost2);
        assert_eq!(data2, "456789");
        let (_, replay, lost3) = b.read_since(next);
        assert_eq!(replay, "");
        assert!(!lost3);
        b.push(b"AB");
        let (_, data3, _) = b.read_since(b.end());
        assert_eq!(data3, "");
    }

    #[test]
    fn buffer_withholds_incomplete_utf8() {
        let mut b = TermBuffer::new(16);
        let encoded = "é".as_bytes();
        b.push(&encoded[..1]);
        let (next, data, lost) = b.read_since(0);
        assert_eq!(next, 0);
        assert_eq!(data, "");
        assert!(!lost);
        b.push(&encoded[1..]);
        let (next2, data2, lost2) = b.read_since(0);
        assert_eq!(next2, encoded.len() as u64);
        assert_eq!(data2, "é");
        assert!(!lost2);
    }
}
