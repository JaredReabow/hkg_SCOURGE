// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Durable installed state, configuration and receipts.

use crate::util::{atomic_write, ensure_parent, now_epoch, resolve_in_root, sha256_file, validate_destination};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Paths {
    /// Host path of `/rw_data/scourge`.
    pub root: PathBuf,
    /// Host path that absolute package destinations are resolved under.
    pub fs_root: PathBuf,
}

impl Paths {
    pub fn production() -> Paths {
        Paths {
            root: PathBuf::from("/rw_data/scourge"),
            fs_root: PathBuf::from("/"),
        }
    }

    pub fn for_test(fs_root: &Path) -> Paths {
        Paths {
            root: fs_root.join("rw_data/scourge"),
            fs_root: fs_root.to_path_buf(),
        }
    }

    pub fn state(&self) -> PathBuf {
        self.root.join("state")
    }
    pub fn installed(&self) -> PathBuf {
        self.state().join("installed")
    }
    pub fn transactions(&self) -> PathBuf {
        self.state().join("transactions")
    }
    pub fn receipts(&self) -> PathBuf {
        self.state().join("receipts")
    }
    pub fn backups(&self) -> PathBuf {
        self.root.join("backups")
    }
    pub fn data(&self) -> PathBuf {
        self.root.join("data")
    }
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
    pub fn audit(&self) -> PathBuf {
        self.root.join("audit")
    }
    pub fn trust(&self) -> PathBuf {
        self.root.join("trust")
    }
    pub fn jobs(&self) -> PathBuf {
        self.state().join("jobs")
    }
    pub fn run(&self) -> PathBuf {
        if self.fs_root == Path::new("/") {
            PathBuf::from("/run/scourge")
        } else {
            self.root.join("run")
        }
    }
    pub fn config(&self) -> PathBuf {
        self.root.join("config.json")
    }
    pub fn lock(&self) -> PathBuf {
        self.state().join("install.lock")
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        for dir in [
            self.root.clone(),
            self.state(),
            self.installed(),
            self.transactions(),
            self.receipts(),
            self.jobs(),
            self.backups(),
            self.data(),
            self.logs(),
            self.audit(),
            self.trust(),
            self.run(),
        ] {
            fs::create_dir_all(&dir)
                .with_context(|| format!("cannot create {}", dir.display()))?;
        }
        Ok(())
    }

    pub fn host(&self, destination: &str) -> Result<PathBuf> {
        resolve_in_root(&self.fs_root, destination)
    }

    pub fn id_is_safe(id: &str) -> bool {
        !id.is_empty()
            && id.len() <= 64
            && id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
    }

    pub fn installed_path(&self, id: &str) -> Result<PathBuf> {
        if !Self::id_is_safe(id) {
            bail!("invalid package id: {id}");
        }
        Ok(self.installed().join(format!("{id}.json")))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_mode")]
    pub package_mode: String,
    #[serde(default = "default_true")]
    pub root_shell: bool,
    #[serde(default = "default_log_max")]
    pub log_max_bytes: u64,
    #[serde(default = "default_total_log_max")]
    pub log_total_max_bytes: u64,
    #[serde(default = "default_true")]
    pub audit_shell_commands: bool,
}

fn default_mode() -> String {
    "permissioned".to_string()
}
fn default_true() -> bool {
    true
}
fn default_log_max() -> u64 {
    1024 * 1024
}
fn default_total_log_max() -> u64 {
    8 * 1024 * 1024
}

impl Default for Config {
    fn default() -> Self {
        Config {
            package_mode: default_mode(),
            root_shell: true,
            log_max_bytes: default_log_max(),
            log_total_max_bytes: default_total_log_max(),
            audit_shell_commands: true,
        }
    }
}

impl Config {
    pub fn load(paths: &Paths) -> Result<Config> {
        let path = paths.config();
        if !path.exists() {
            return Ok(Config::default());
        }
        let cfg: Config = serde_json::from_slice(&fs::read(&path)?)
            .with_context(|| format!("invalid config {}", path.display()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<()> {
        if !matches!(self.package_mode.as_str(), "permissioned" | "root") {
            bail!("package_mode must be 'permissioned' or 'root'");
        }
        if self.log_max_bytes == 0 || self.log_total_max_bytes == 0 {
            bail!("log limits must be positive");
        }
        Ok(())
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        self.validate()?;
        paths.ensure_dirs()?;
        let bytes = serde_json::to_vec_pretty(self)?;
        atomic_write(&paths.config(), &bytes, 0o644, 0, 0, None)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRecord {
    pub destination: String,
    pub sha256: String,
    #[serde(default)]
    pub operation: String,
    #[serde(default)]
    pub prior_sha256: Option<String>,
    #[serde(default)]
    pub backup: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationRecord {
    pub name: String,
    pub version: u32,
    #[serde(default)]
    pub result: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Installed {
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub manifest_sha256: String,
    #[serde(default)]
    pub provenance: String,
    #[serde(default)]
    pub protected: bool,
    #[serde(default)]
    pub removable: bool,
    #[serde(default)]
    pub requires_reboot: bool,
    #[serde(default)]
    pub installed_at: u64,
    #[serde(default)]
    pub files: Vec<FileRecord>,
    #[serde(default)]
    pub operations: Vec<OperationRecord>,
    #[serde(default)]
    pub services: Vec<String>,
    #[serde(default)]
    pub data: Vec<String>,
    #[serde(default)]
    pub micom: Vec<String>,
}

impl Installed {
    pub fn load(paths: &Paths, id: &str) -> Result<Option<Installed>> {
        let path = paths.installed_path(id)?;
        if !path.exists() {
            return Ok(None);
        }
        let value: Installed = serde_json::from_slice(&fs::read(&path)?)
            .with_context(|| format!("invalid installed receipt {}", path.display()))?;
        if value.id != id {
            bail!("installed receipt id mismatch: {} vs {}", value.id, id);
        }
        Ok(Some(value))
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        paths.ensure_dirs()?;
        let path = paths.installed_path(&self.id)?;
        let bytes = serde_json::to_vec_pretty(self)?;
        atomic_write(&path, &bytes, 0o644, 0, 0, None)
    }

    pub fn remove_file(paths: &Paths, id: &str) -> Result<()> {
        let path = paths.installed_path(id)?;
        if path.exists() {
            fs::remove_file(&path)
                .with_context(|| format!("cannot remove {}", path.display()))?;
        }
        Ok(())
    }

    pub fn all(paths: &Paths) -> Result<Vec<Installed>> {
        let dir = paths.installed();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(&dir)
            .with_context(|| format!("cannot list {}", dir.display()))?
        {
            let entry = entry?;
            if entry.path().extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            match serde_json::from_slice::<Installed>(&fs::read(entry.path())?) {
                Ok(value) => out.push(value),
                Err(e) => eprintln!(
                    "warning: skipping invalid installed receipt {}: {e}",
                    entry.path().display()
                ),
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    pub fn file(&self, destination: &str) -> Option<&FileRecord> {
        self.files.iter().find(|f| f.destination == destination)
    }

    pub fn verify_current(&self, paths: &Paths) -> Result<Vec<String>> {
        let mut drift = Vec::new();
        for file in &self.files {
            let host = paths.host(&file.destination)?;
            if !host.exists() {
                drift.push(format!("missing: {}", file.destination));
                continue;
            }
            let got = sha256_file(&host)?;
            if got != file.sha256 {
                drift.push(format!(
                    "modified: {} (want {}, got {})",
                    file.destination, file.sha256, got
                ));
            }
        }
        Ok(drift)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    pub status: String,
    pub package: String,
    pub version: String,
    pub transaction: String,
    pub action: String,
    #[serde(default)]
    pub changed: Vec<String>,
    #[serde(default)]
    pub operations: Vec<String>,
    #[serde(default)]
    pub requires_reboot: bool,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub finished_at: u64,
}

impl Receipt {
    pub fn save(&self, paths: &Paths) -> Result<()> {
        paths.ensure_dirs()?;
        let path = paths.receipts().join(format!("{}.json", self.transaction));
        let bytes = serde_json::to_vec_pretty(self)?;
        atomic_write(&path, &bytes, 0o644, 0, 0, None)?;
        atomic_write(&paths.receipts().join("last.json"), &bytes, 0o644, 0, 0, None)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub bundle: String,
    #[serde(default)]
    pub approve: bool,
    #[serde(default)]
    pub allow_unsigned: bool,
    pub status: String,
    pub created: u64,
    #[serde(default)]
    pub updated: u64,
    #[serde(default)]
    pub receipt: Option<Receipt>,
    #[serde(default)]
    pub error: Option<String>,
}

impl Job {
    pub fn save(&self, paths: &Paths) -> Result<()> {
        paths.ensure_dirs()?;
        if !Self::id_is_safe(&self.id) {
            bail!("invalid job id");
        }
        let path = paths.jobs().join(format!("{}.json", self.id));
        atomic_write(&path, &serde_json::to_vec_pretty(self)?, 0o600, 0, 0, None)
    }

    pub fn load(paths: &Paths, id: &str) -> Result<Option<Job>> {
        if !Self::id_is_safe(id) {
            bail!("invalid job id");
        }
        let path = paths.jobs().join(format!("{id}.json"));
        if !path.exists() {
            return Ok(None);
        }
        let job: Job = serde_json::from_slice(&fs::read(&path)?)
            .with_context(|| format!("invalid job {}", path.display()))?;
        Ok(Some(job))
    }

    pub fn list(paths: &Paths) -> Result<Vec<Job>> {
        let dir = paths.jobs();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.path().extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            match serde_json::from_slice::<Job>(&fs::read(entry.path())?) {
                Ok(job) => out.push(job),
                Err(e) => eprintln!(
                    "warning: skipping invalid job {}: {e}",
                    entry.path().display()
                ),
            }
        }
        out.sort_by_key(|j| j.created);
        Ok(out)
    }

    fn id_is_safe(id: &str) -> bool {
        !id.is_empty()
            && id.len() <= 96
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DefaultPackage {
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub protected: bool,
    #[serde(default)]
    pub operations: Vec<String>,
    #[serde(default)]
    pub provenance: String,
}

/// Platform packages baked into every TOCTOU image. `list` reports these even
/// before a receipt exists, and `sigfree` is verified from the gate table.
pub fn default_packages() -> Vec<DefaultPackage> {
    vec![DefaultPackage {
        id: "sigfree".to_string(),
        version: "1.0.0".to_string(),
        display_name: "Signatureless Updates + DeSMACK".to_string(),
        protected: true,
        operations: vec!["update-gates@1".to_string(), "smack-permissive@1".to_string()],
        provenance: "image-baked".to_string(),
    }]
}

pub fn new_job_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    format!("job-{}-{}", now_epoch(), N.fetch_add(1, Ordering::Relaxed))
}

pub fn new_transaction_id(id: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}-{}-{}",
        id,
        now_epoch(),
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

pub fn backup_path(paths: &Paths, id: &str, txn: &str, index: usize, destination: &str) -> Result<PathBuf> {
    validate_destination(destination)?;
    let base = Path::new(destination)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    Ok(paths
        .backups()
        .join(id)
        .join(txn)
        .join(format!("{index:03}-{base}")))
}

pub fn ensure_receipts_dir(paths: &Paths) -> Result<()> {
    ensure_parent(&paths.receipts().join("x"))
}
