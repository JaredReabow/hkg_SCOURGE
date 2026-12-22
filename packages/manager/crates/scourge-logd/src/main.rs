// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Bounded log collector for the Unsigned V0.3 release.
//!
//! The collector is deliberately boring: one line per record, per-source
//! files, one rotation, a hard per-source cap and a hard total cap. It is a
//! storage guardrail, not a tamper-proof audit log. Durable transaction
//! receipts live under `state/receipts`, outside this retention policy.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const USAGE: &str = "\
scourge-logd — bounded SCOURGE log collector

usage:
  scourge-logd [--socket /run/scourge/log.sock] [--dir /rw_data/scourge/logs]
               [--max-source-bytes N] [--max-total-bytes N] [--stdin]

record (one JSON object per line or datagram):
  {\"source\":\"wifi1b\",\"level\":\"info\",\"message\":\"...\"}
";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LogRecord {
    pub source: String,
    #[serde(default = "default_level")]
    pub level: String,
    pub message: String,
    #[serde(default)]
    pub ts: u64,
}

fn default_level() -> String {
    "info".into()
}

pub struct LogSink {
    dir: PathBuf,
    max_source_bytes: u64,
    max_total_bytes: u64,
    rate: HashMap<String, (Instant, u32)>,
    dropped: HashMap<String, u64>,
}

impl LogSink {
    pub fn new(dir: PathBuf, max_source_bytes: u64, max_total_bytes: u64) -> Result<LogSink> {
        if max_source_bytes < 4096 || max_total_bytes < max_source_bytes {
            bail!("log limits are too small or inconsistent");
        }
        fs::create_dir_all(&dir)
            .with_context(|| format!("cannot create {}", dir.display()))?;
        Ok(LogSink {
            dir,
            max_source_bytes,
            max_total_bytes,
            rate: HashMap::new(),
            dropped: HashMap::new(),
        })
    }

    fn source_file(&self, source: &str) -> PathBuf {
        self.dir.join(format!("{source}.log"))
    }

    fn sanitize(source: &str) -> String {
        let s: String = source
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if s.is_empty() {
            "unknown".into()
        } else {
            s.chars().take(64).collect()
        }
    }

    fn rate_ok(&mut self, source: &str) -> bool {
        let now = Instant::now();
        let entry = self.rate.entry(source.to_string()).or_insert((now, 0));
        if now.duration_since(entry.0) >= Duration::from_secs(1) {
            entry.0 = now;
            entry.1 = 0;
        }
        if entry.1 >= 200 {
            *self.dropped.entry(source.to_string()).or_insert(0) += 1;
            return false;
        }
        entry.1 += 1;
        true
    }

    pub fn write(&mut self, mut record: LogRecord) -> Result<()> {
        record.source = Self::sanitize(&record.source);
        if !self.rate_ok(&record.source) {
            return Ok(());
        }
        if record.ts == 0 {
            record.ts = scourge_core::util::now_epoch();
        }
        if record.message.len() > 8192 {
            record.message.truncate(8192);
        }
        let mut line = serde_json::to_vec(&record)?;
        line.push(b'\n');
        let path = self.source_file(&record.source);
        let needs_rotate = fs::metadata(&path)
            .map(|m| m.len() + line.len() as u64 > self.max_source_bytes)
            .unwrap_or(false);
        if needs_rotate {
            let rotated = self.dir.join(format!("{}.log.1", record.source));
            let _ = fs::remove_file(&rotated);
            let _ = fs::rename(&path, &rotated);
        }
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o640)
            .open(&path)
            .with_context(|| format!("cannot open {}", path.display()))?;
        f.write_all(&line)?;
        f.flush()?;
        self.enforce_total()?;
        Ok(())
    }

    fn enforce_total(&mut self) -> Result<()> {
        let mut files: Vec<(u64, std::time::SystemTime, PathBuf)> = Vec::new();
        if !self.dir.exists() {
            return Ok(());
        }
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if !(name.ends_with(".log") || name.ends_with(".log.1")) {
                continue;
            }
            let meta = entry.metadata()?;
            files.push((meta.len(), meta.modified().unwrap_or(std::time::UNIX_EPOCH), path));
        }
        let mut total: u64 = files.iter().map(|(n, _, _)| *n).sum();
        files.sort_by_key(|(_, mtime, _)| *mtime);
        for (size, _, path) in &files {
            if total <= self.max_total_bytes {
                break;
            }
            // Rotated files go first; active files are truncated only when
            // there is nothing else left to reclaim.
            if path.extension().and_then(|s| s.to_str()) == Some("1") {
                if fs::remove_file(path).is_ok() {
                    total = total.saturating_sub(*size);
                }
            }
        }
        if total > self.max_total_bytes {
            for (size, _, path) in &files {
                if total <= self.max_total_bytes {
                    break;
                }
                if path.extension().and_then(|s| s.to_str()) == Some("log") {
                    if let Ok(f) = OpenOptions::new().write(true).open(path) {
                        let _ = f.set_len(0);
                        total = total.saturating_sub(*size);
                    }
                }
            }
        }
        for (source, count) in &self.dropped {
            if *count == 0 {
                continue;
            }
            let path = self.source_file(source);
            let note = format!(
                "{{\"ts\":{},\"source\":\"{}\",\"level\":\"warn\",\"message\":\"rate limit: {} record(s) dropped\"}}\n",
                scourge_core::util::now_epoch(),
                source,
                count
            );
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
                let _ = f.write_all(note.as_bytes());
            }
        }
        self.dropped.clear();
        Ok(())
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("ERROR: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut socket = PathBuf::from("/run/scourge/log.sock");
    let mut dir = PathBuf::from("/rw_data/scourge/logs");
    let mut max_source = 1024 * 1024u64;
    let mut max_total = 8 * 1024 * 1024u64;
    let mut stdin = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => socket = PathBuf::from(args.next().context("--socket needs a path")?),
            "--dir" => dir = PathBuf::from(args.next().context("--dir needs a path")?),
            "--max-source-bytes" => {
                max_source = args.next().context("--max-source-bytes needs a value")?.parse()?
            }
            "--max-total-bytes" => {
                max_total = args.next().context("--max-total-bytes needs a value")?.parse()?
            }
            "--stdin" => stdin = true,
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(());
            }
            other => bail!("unknown argument {other}"),
        }
    }
    let mut sink = LogSink::new(dir, max_source, max_total)?;
    if stdin {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let rec: LogRecord = serde_json::from_str(&line)
                .with_context(|| format!("invalid log record: {line}"))?;
            sink.write(rec)?;
        }
        return Ok(());
    }
    if let Some(parent) = socket.parent() {
        fs::create_dir_all(parent)?;
    }
    if socket.exists() {
        fs::remove_file(&socket)?;
    }
    let sock = UnixDatagram::bind(&socket)
        .with_context(|| format!("cannot bind {}", socket.display()))?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o660))?;
    eprintln!("scourge-logd {} listening on {}", scourge_core::PLATFORM_VERSION, socket.display());
    let mut buf = [0u8; 64 * 1024];
    loop {
        match sock.recv(&mut buf) {
            Ok(n) => {
                let text = String::from_utf8_lossy(&buf[..n]);
                for line in text.lines() {
                    if line.trim().is_empty() {
                        continue;
                    }
                    match serde_json::from_str::<LogRecord>(line) {
                        Ok(rec) => sink.write(rec)?,
                        Err(e) => eprintln!("logd: invalid record: {e}"),
                    }
                }
            }
            Err(e) => eprintln!("logd recv: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "scourge-logd-test-{}-{}",
            std::process::id(),
            scourge_core::util::now_epoch()
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn caps_source_and_total() {
        let dir = tmpdir();
        let mut sink = LogSink::new(dir.clone(), 8 * 1024, 24 * 1024).unwrap();
        for i in 0..2000 {
            sink.write(LogRecord {
                source: "wifi1b".into(),
                level: "info".into(),
                message: format!("line {i} {}", "x".repeat(100)),
                ts: 0,
            })
            .unwrap();
        }
        let total: u64 = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.metadata().map(|m| m.len()).unwrap_or(0))
            .sum();
        assert!(total <= 24 * 1024, "total {total}");
        let active = fs::metadata(dir.join("wifi1b.log")).unwrap().len();
        assert!(active <= 8 * 1024, "active {active}");
    }

    #[test]
    fn sanitizes_source() {
        assert_eq!(LogSink::sanitize("../../etc/passwd"), "______etc_passwd");
        assert_eq!(LogSink::sanitize("wifi1b"), "wifi1b");
    }
}
