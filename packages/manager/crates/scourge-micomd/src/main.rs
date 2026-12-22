// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! MICOM broker for the Unsigned V0.3 release.
//!
//! This is a policy and audit layer, not a proven sandbox. A package that can
//! reach the vendor micom service directly is outside it. The broker exists so
//! managed callers can be granted named operations and every decision is
//! attributable.

use anyhow::{bail, Context, Result};
use scourge_core::micom::{Grant, Operation, PolicyFile};
use scourge_core::state::{Config, Paths};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::Command;

const USAGE: &str = "\
scourge-micomd — named MICOM operation broker

usage:
  scourge-micomd --config /rw_data/scourge/micom.json [--socket PATH]
                 [--state-root /rw_data/scourge] [--dry-run]

policy file:
  {
    \"operations\": {
      \"battery.preheat.enable\": {
        \"argv\": [\"/rw_data/battery/bin/micom-send\", \"fixed\", \"...\"],
        \"max_args\": 0,
        \"requires\": [\"park\"]
      }
    },
    \"grants\": {
      \"battery\": {\"token\": \"...\", \"operations\": [\"battery.preheat.enable\"]}
    }
  }

The broker never invokes a shell. `argv` is manager-owned policy; a package
supplies only the operation name and schema-validated arguments.
";

#[derive(Debug, Clone, Deserialize)]
pub struct CallRequest {
    pub package: String,
    #[serde(default)]
    pub token: String,
    pub operation: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub state: HashMap<String, bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CallResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub executed: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stdout: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stderr: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<i32>,
}

pub struct Broker {
    pub policy: PolicyFile,
    pub root_mode: bool,
    pub dry_run: bool,
    pub audit: PathBuf,
    pub state_root: PathBuf,
}

impl Broker {
    pub fn new(
        policy: PolicyFile,
        root_mode: bool,
        dry_run: bool,
        audit: PathBuf,
        state_root: PathBuf,
    ) -> Broker {
        Broker {
            policy,
            root_mode,
            dry_run,
            audit,
            state_root,
        }
    }

    pub fn authorize(&self, req: &CallRequest) -> Result<&Operation> {
        if req.package.trim().is_empty() {
            bail!("caller package is required");
        }
        let op = self
            .policy
            .operations
            .get(&req.operation)
            .ok_or_else(|| anyhow::anyhow!("unknown operation: {}", req.operation))?;
        if op.argv.is_empty() {
            bail!("operation {} has no configured backend", req.operation);
        }
        if req.args.len() > op.max_args {
            bail!(
                "operation {} accepts at most {} argument(s)",
                req.operation,
                op.max_args
            );
        }
        for requirement in &op.requires {
            if requirement == "park" {
                let paths = scourge_core::state::Paths {
                    root: self.state_root.clone(),
                    fs_root: PathBuf::from("/"),
                };
                scourge_core::vehicle::check_park(&paths)
                    .map_err(|e| anyhow::anyhow!("operation {} requires a fresh Park: {e}", req.operation))?;
                continue;
            }
            if !req.state.get(requirement).copied().unwrap_or(false) {
                bail!("operation {} requires state {}=true", req.operation, requirement);
            }
        }
        if !self.root_mode {
            let grant = self
                .policy
                .grants
                .get(&req.package)
                .ok_or_else(|| anyhow::anyhow!("package {} has no MICOM grant", req.package))?;
            if grant.token != req.token {
                bail!("invalid MICOM token for {}", req.package);
            }
            let allowed: HashSet<&str> = grant.operations.iter().map(|s| s.as_str()).collect();
            if !allowed.contains(req.operation.as_str()) {
                bail!(
                    "package {} is not granted operation {}",
                    req.package,
                    req.operation
                );
            }
        }
        Ok(op)
    }

    pub fn call(&self, req: &CallRequest) -> CallResponse {
        let op = match self.authorize(req) {
            Ok(op) => op,
            Err(e) => {
                self.audit(req, "denied", &e.to_string());
                return CallResponse {
                    ok: false,
                    error: Some(format!("{e:#}")),
                    executed: false,
                    stdout: String::new(),
                    stderr: String::new(),
                    status: None,
                };
            }
        };
        if self.dry_run {
            self.audit(req, "dry-run", "authorized");
            return CallResponse {
                ok: true,
                error: None,
                executed: false,
                stdout: String::new(),
                stderr: String::new(),
                status: None,
            };
        }
        let mut command = Command::new(&op.argv[0]);
        command.args(&op.argv[1..]);
        command.args(&req.args);
        command.env("SCOURGE_CALLER_PACKAGE", &req.package);
        command.env("SCOURGE_CALLER_OPERATION", &req.operation);
        match command.output() {
            Ok(out) => {
                let ok = out.status.success();
                self.audit(
                    req,
                    if ok { "allowed" } else { "failed" },
                    &format!("status={:?}", out.status.code()),
                );
                CallResponse {
                    ok,
                    error: if ok { None } else { Some("backend failed".into()) },
                    executed: true,
                    stdout: String::from_utf8_lossy(&out.stdout).to_string(),
                    stderr: String::from_utf8_lossy(&out.stderr).to_string(),
                    status: out.status.code(),
                }
            }
            Err(e) => {
                self.audit(req, "error", &e.to_string());
                CallResponse {
                    ok: false,
                    error: Some(format!("cannot execute backend: {e}")),
                    executed: false,
                    stdout: String::new(),
                    stderr: String::new(),
                    status: None,
                }
            }
        }
    }

    fn audit(&self, req: &CallRequest, decision: &str, detail: &str) {
        let line = serde_json::json!({
            "ts": scourge_core::util::now_epoch(),
            "package": req.package,
            "operation": req.operation,
            "decision": decision,
            "detail": detail,
            "root_mode": self.root_mode,
        });
        let _ = scourge_core::util::append_bounded(
            &self.audit,
            &line.to_string(),
            1024 * 1024,
        );
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("ERROR: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut config = PathBuf::from("/rw_data/scourge/micom.json");
    let mut socket = PathBuf::from("/run/scourge/micom.sock");
    let mut state_root = PathBuf::from("/rw_data/scourge");
    let mut dry_run = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => config = PathBuf::from(args.next().context("--config needs a path")?),
            "--socket" => socket = PathBuf::from(args.next().context("--socket needs a path")?),
            "--state-root" => {
                state_root = PathBuf::from(args.next().context("--state-root needs a path")?)
            }
            "--dry-run" => dry_run = true,
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(());
            }
            other => bail!("unknown argument {other}"),
        }
    }
    let policy: PolicyFile = if config.exists() {
        serde_json::from_slice(&fs::read(&config)?)
            .with_context(|| format!("invalid policy {}", config.display()))?
    } else {
        PolicyFile::default()
    };
    scourge_core::micom::validate_catalog(&policy)?;
    let paths = Paths {
        root: state_root.clone(),
        fs_root: PathBuf::from("/"),
    };
    let cfg = Config::load(&paths).unwrap_or_default();
    let broker = Broker::new(
        policy,
        cfg.package_mode == "root",
        dry_run,
        paths.audit().join("micom.jsonl"),
        state_root.clone(),
    );
    if let Some(parent) = socket.parent() {
        fs::create_dir_all(parent)?;
    }
    if socket.exists() {
        fs::remove_file(&socket)?;
    }
    let listener = UnixListener::bind(&socket)
        .with_context(|| format!("cannot bind {}", socket.display()))?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
    eprintln!(
        "scourge-micomd {} listening on {} (mode={})",
        scourge_core::PLATFORM_VERSION,
        socket.display(),
        if broker.root_mode { "root" } else { "permissioned" }
    );
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                if let Err(e) = handle(stream, &broker) {
                    eprintln!("micom connection error: {e:#}");
                }
            }
            Err(e) => eprintln!("micom accept error: {e}"),
        }
    }
    Ok(())
}

fn handle(stream: UnixStream, broker: &Broker) -> Result<()> {
    let mut writer = stream.try_clone()?;
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let line = line?;
        if line.len() > 64 * 1024 {
            bail!("request too large");
        }
        if line.trim().is_empty() {
            continue;
        }
        let req: CallRequest = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let resp = serde_json::json!({"ok": false, "error": format!("invalid request: {e}")});
                writeln!(writer, "{resp}")?;
                continue;
            }
        };
        let resp = broker.call(&req);
        writeln!(writer, "{}", serde_json::to_string(&resp)?)?;
        writer.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> PolicyFile {
        let mut operations = HashMap::new();
        operations.insert(
            "battery.preheat".into(),
            Operation {
                argv: vec!["/bin/true".into()],
                max_args: 0,
                requires: vec!["park".into()],
                description: "test".into(),
            },
        );
        let mut grants = HashMap::new();
        grants.insert(
            "battery".into(),
            Grant {
                token: "secret".into(),
                operations: vec!["battery.preheat".into()],
            },
        );
        PolicyFile { operations, grants }
    }

    fn broker(root_mode: bool, dry_run: bool) -> Broker {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "scourge-micomd-park-{}-{}-{}",
            std::process::id(),
            scourge_core::util::now_epoch(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("vehicle.json"),
            r#"{"gear":"P","known":true,"age_ms":0}"#,
        )
        .unwrap();
        Broker::new(policy(), root_mode, dry_run, PathBuf::from("/tmp/audit"), root)
    }

    fn req() -> CallRequest {
        CallRequest {
            package: "battery".into(),
            token: "secret".into(),
            operation: "battery.preheat".into(),
            args: vec![],
            state: HashMap::from([("park".to_string(), true)]),
        }
    }

    #[test]
    fn grant_is_enforced() {
        let b = broker(false, true);
        assert!(b.authorize(&req()).is_ok());
        let mut bad = req();
        bad.token = "wrong".into();
        assert!(b.authorize(&bad).is_err());
        let mut bad = req();
        bad.package = "wifi".into();
        assert!(b.authorize(&bad).is_err());
        let mut bad = req();
        bad.operation = "battery.open_door".into();
        assert!(b.authorize(&bad).is_err());
    }

    #[test]
    fn state_requirement_is_enforced() {
        let r = req();
        let b = broker(false, true);
        assert!(b.authorize(&r).is_ok());
        std::fs::write(
            b.state_root.join("vehicle.json"),
            r#"{"gear":"D","known":true,"age_ms":0}"#,
        )
        .unwrap();
        assert!(b.authorize(&r).is_err());
        let b = broker(true, true);
        std::fs::write(
            b.state_root.join("vehicle.json"),
            r#"{"gear":"D","known":true,"age_ms":0}"#,
        )
        .unwrap();
        assert!(b.authorize(&r).is_err());
    }

    #[test]
    fn root_mode_lifts_grants_but_not_schema() {
        let b = broker(true, true);
        let mut r = req();
        r.token = String::new();
        r.package = "anything".into();
        assert!(b.authorize(&r).is_ok());
        r.args.push("x".into());
        assert!(b.authorize(&r).is_err());
    }
}
