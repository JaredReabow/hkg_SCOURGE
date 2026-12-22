// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! MICOM broker policy and automatic package-grant issuance.
//!
//! A package manifest *requests* named operations. Installation issues a
//! per-package token only for operations that already exist in the manager
//! owned catalog (`/rw_data/scourge/micom.json`). The token is written to
//! `/rw_data/scourge/micom/tokens/<package>.token` and the broker grant is
//! updated in the same policy file. A package cannot create a new operation.

use crate::manifest::MicomRequest;
use crate::state::Paths;
use crate::util::{atomic_write, now_epoch};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Operation {
    pub argv: Vec<String>,
    #[serde(default)]
    pub max_args: usize,
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Grant {
    pub token: String,
    #[serde(default)]
    pub operations: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PolicyFile {
    #[serde(default)]
    pub operations: HashMap<String, Operation>,
    #[serde(default)]
    pub grants: HashMap<String, Grant>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GrantOutcome {
    pub changed: bool,
    pub operations: Vec<String>,
    pub token_path: Option<PathBuf>,
}

pub fn policy_path(paths: &Paths) -> PathBuf {
    paths.root.join("micom.json")
}

pub fn token_dir(paths: &Paths) -> PathBuf {
    paths.root.join("micom").join("tokens")
}

pub fn token_path(paths: &Paths, package: &str) -> Result<PathBuf> {
    if !Paths::id_is_safe(package) {
        bail!("invalid package id for a MICOM token: {package}");
    }
    Ok(token_dir(paths).join(format!("{package}.token")))
}

pub fn load(paths: &Paths) -> Result<PolicyFile> {
    let path = policy_path(paths);
    if !path.exists() {
        return Ok(PolicyFile::default());
    }
    serde_json::from_slice(&fs::read(&path)?)
        .with_context(|| format!("invalid MICOM policy {}", path.display()))
}

pub fn save(paths: &Paths, policy: &PolicyFile) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(policy)?;
    atomic_write(&policy_path(paths), &bytes, 0o600, 0, 0, None)
}

fn random_token() -> Result<String> {
    let mut seed = [0u8; 32];
    let mut f = fs::File::open("/dev/urandom").context("open /dev/urandom")?;
    f.read_exact(&mut seed).context("read /dev/urandom")?;
    Ok(hex::encode(seed))
}

/// Issue/update the package's grant and token. The operation catalog must
/// already contain every requested operation; a package cannot add one.
pub fn issue(paths: &Paths, package: &str, requests: &[MicomRequest]) -> Result<GrantOutcome> {
    if requests.is_empty() {
        return Ok(GrantOutcome {
            changed: false,
            operations: Vec::new(),
            token_path: None,
        });
    }
    if !Paths::id_is_safe(package) {
        bail!("invalid package id for MICOM grants: {package}");
    }
    let mut policy = load(paths)?;
    let mut operations = BTreeSet::new();
    for request in requests {
        for operation in &request.operations {
            if !policy.operations.contains_key(operation) {
                bail!(
                    "MICOM operation {operation} (requested by {}) is not in the broker catalog {}",
                    request.binary,
                    policy_path(paths).display()
                );
            }
            operations.insert(operation.clone());
        }
    }
    let existing = policy.grants.get(package).cloned();
    let token = existing
        .as_ref()
        .map(|g| g.token.clone())
        .unwrap_or(random_token()?);
    let operations: Vec<String> = operations.into_iter().collect();
    let changed = existing
        .as_ref()
        .map(|g| g.token != token || g.operations != operations)
        .unwrap_or(true);
    policy.grants.insert(
        package.to_string(),
        Grant {
            token: token.clone(),
            operations: operations.clone(),
        },
    );
    save(paths, &policy)?;
    let dir = token_dir(paths);
    fs::create_dir_all(&dir)
        .with_context(|| format!("cannot create {}", dir.display()))?;
    let path = token_path(paths, package)?;
    atomic_write(&path, format!("{token}\n").as_bytes(), 0o600, 0, 0, None)?;
    Ok(GrantOutcome {
        changed,
        operations,
        token_path: Some(path),
    })
}

pub fn revoke(paths: &Paths, package: &str) -> Result<bool> {
    let mut policy = load(paths)?;
    let removed = policy.grants.remove(package).is_some();
    if removed {
        save(paths, &policy)?;
    }
    let path = token_path(paths, package)?;
    if path.exists() {
        fs::remove_file(&path)
            .with_context(|| format!("cannot remove {}", path.display()))?;
    }
    Ok(removed)
}

pub fn operations_for(paths: &Paths, package: &str) -> Result<Vec<String>> {
    Ok(load(paths)?
        .grants
        .get(package)
        .map(|g| g.operations.clone())
        .unwrap_or_default())
}

/// The broker is restarted after a grant change. Tests and the builder set
/// SCOURGE_NO_SYSTEMD=1.
pub fn reload_broker() {
    if std::env::var_os("SCOURGE_NO_SYSTEMD").is_some() {
        return;
    }
    // Same seam as the transaction engine, so a test can observe the reload.
    let systemctl = std::env::var_os("SCOURGE_SYSTEMCTL")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("systemctl"));
    let _ = Command::new(systemctl)
        .args(["try-restart", "scourge-micomd.service"])
        .status();
}

/// Validate a policy catalog without a package. Used by the broker and by
/// tests; a zero-argument entry is rejected.
pub fn validate_catalog(policy: &PolicyFile) -> Result<()> {
    for (name, operation) in &policy.operations {
        if operation.argv.is_empty() {
            bail!("MICOM operation {name} has no argv");
        }
        if operation.argv.iter().any(|a| a.contains('\0')) {
            bail!("MICOM operation {name} contains a NUL");
        }
        if !operation.max_args.to_string().is_empty() && operation.max_args > 64 {
            bail!("MICOM operation {name} allows too many arguments");
        }
    }
    Ok(())
}

pub fn ensure_exists(paths: &Paths, operation: &str) -> Result<()> {
    if !load(paths)?.operations.contains_key(operation) {
        bail!("MICOM operation {operation} is not in the broker catalog");
    }
    Ok(())
}

pub fn token_age(paths: &Paths, package: &str) -> Result<Option<u64>> {
    let path = token_path(paths, package)?;
    if !path.exists() {
        return Ok(None);
    }
    let meta = fs::metadata(&path)?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok(Some(now_epoch().saturating_sub(modified)))
}

pub fn policy_operations(paths: &Paths) -> Result<Vec<String>> {
    let mut names: Vec<String> = load(paths)?.operations.into_keys().collect();
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::MicomRequest;

    fn paths() -> Paths {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "scourge-micom-test-{}-{}-{}",
            std::process::id(),
            crate::util::now_epoch(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&p).unwrap();
        Paths {
            root: p.join("scourge"),
            fs_root: p,
        }
    }

    fn catalog(paths: &Paths) {
        let mut policy = PolicyFile::default();
        policy.operations.insert(
            "battery.preheat".into(),
            Operation {
                argv: vec!["/bin/true".into()],
                max_args: 0,
                requires: vec!["park".into()],
                description: "test".into(),
            },
        );
        save(paths, &policy).unwrap();
    }

    #[test]
    fn issues_and_revokes_a_grant() {
        let p = paths();
        catalog(&p);
        let req = vec![MicomRequest {
            binary: "/rw_data/battery/bin/battery_daemon".into(),
            operations: vec!["battery.preheat".into()],
            reason: "test".into(),
        }];
        let out = issue(&p, "battery", &req).unwrap();
        assert!(out.changed);
        let policy = load(&p).unwrap();
        let grant = policy.grants.get("battery").unwrap();
        assert_eq!(grant.operations, vec!["battery.preheat"]);
        let token = out.token_path.unwrap();
        assert!(token.exists());
        assert_eq!(
            fs::read_to_string(&token).unwrap().trim(),
            grant.token
        );
        let again = issue(&p, "battery", &req).unwrap();
        assert!(!again.changed);
        assert_eq!(load(&p).unwrap().grants["battery"].token, grant.token);
        assert!(revoke(&p, "battery").unwrap());
        assert!(!token.exists());
        assert!(load(&p).unwrap().grants.get("battery").is_none());
    }

    #[test]
    fn missing_catalog_operation_is_rejected() {
        let p = paths();
        catalog(&p);
        let req = vec![MicomRequest {
            binary: "/rw_data/battery/bin/battery_daemon".into(),
            operations: vec!["battery.open_door".into()],
            reason: "test".into(),
        }];
        assert!(issue(&p, "battery", &req).is_err());
        assert!(load(&p).unwrap().grants.get("battery").is_none());
    }

    #[test]
    fn empty_request_is_a_noop() {
        let p = paths();
        let out = issue(&p, "demo", &[]).unwrap();
        assert!(!out.changed);
        assert!(load(&p).unwrap().grants.is_empty());
    }
}
