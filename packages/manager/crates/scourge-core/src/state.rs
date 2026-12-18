// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Durable installed state, configuration and receipts.

use crate::manifest::{
    Capability, Conflict, ContributionDescriptor, ReplaceSpec, ServiceSpec,
};
use crate::util::{
    atomic_write, ensure_parent, exclusive_lock, now_epoch, resolve_in_root, sha256_file,
    validate_destination,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf};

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
    /// The operation trail: one JSON object per line, intent then outcome.
    pub fn audit_events(&self) -> PathBuf {
        self.audit().join(crate::audit::EVENTS)
    }
    /// Trail health under `state/`. Absent means the last append worked.
    pub fn audit_status(&self) -> PathBuf {
        self.state().join(crate::audit::STATUS)
    }
    pub fn trust(&self) -> PathBuf {
        self.root.join("trust")
    }
    pub fn jobs(&self) -> PathBuf {
        // docs/25 §2.7: jobs live under /rw_data/scourge/jobs, not under the
        // transaction state directory.
        self.root.join("jobs")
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
    /// Capability ledger and per-host control state (docs/26 §6).
    pub fn control_dir(&self) -> PathBuf {
        self.state().join("control")
    }
    /// Last observed runtime-service state, one record per package.
    pub fn service_state_dir(&self) -> PathBuf {
        self.state().join("service")
    }
    /// The control route socket: `/run/scourge/control.sock`, mode 0600.
    pub fn control_socket(&self) -> PathBuf {
        self.run().join(crate::control::SOCKET_FILE)
    }
    pub fn registry_rev_path(&self) -> PathBuf {
        self.state().join("registry.rev")
    }
    pub fn registry_dir(&self) -> PathBuf {
        self.root.join("ui").join("registry")
    }
    pub fn registry_path(&self, host: &str) -> PathBuf {
        self.registry_dir().join(format!("{host}.json"))
    }
    /// Committed tombstone state, retained for two registry generations.
    pub fn registry_tombstones_path(&self) -> PathBuf {
        self.state().join("registry.tombstones.json")
    }
    pub fn legacy_catalog_path(&self) -> PathBuf {
        self.root.join("legacy_catalog.json")
    }
    pub fn completion_seq_path(&self) -> PathBuf {
        self.jobs().join("completion.seq")
    }
    pub fn ui_seen_path(&self) -> PathBuf {
        self.state().join("ui_seen.json")
    }
    /// Durable recovery marker. Present means a recovery attempt has not
    /// verified; only a verified recovery removes it.
    pub fn recovery_marker(&self) -> PathBuf {
        self.state().join(crate::guard::RECOVERY_MARKER)
    }
    /// Manager generations, one directory per `<version>+<build>` (WS1a §1).
    pub fn manager_versions(&self) -> PathBuf {
        self.state().join("versions")
    }
    /// The single selector: a symlink inside [`Paths::manager_versions`].
    pub fn manager_current(&self) -> PathBuf {
        self.manager_versions().join(crate::manager::CURRENT_LINK)
    }
    /// One generation's tree (`bin`, `systemd`, `share`, `manager.json`).
    pub fn manager_generation(&self, id: &str) -> PathBuf {
        self.manager_versions().join(id)
    }
    /// Selector bookkeeping that is not a generation: the switch history.
    pub fn manager_dir(&self) -> PathBuf {
        self.state().join("manager")
    }
    pub fn manager_history(&self) -> PathBuf {
        self.manager_dir().join("history.json")
    }
    /// The upgrade journal (WS1a §5): one record, rewritten and fsynced at
    /// every step of a handoff.
    pub fn manager_journal(&self) -> PathBuf {
        self.manager_dir().join(crate::upgrade::JOURNAL)
    }
    /// The healthy record a healthcheck writes (WS1a §6).
    pub fn manager_health(&self) -> PathBuf {
        self.manager_dir().join(crate::upgrade::HEALTH)
    }
    /// The degraded record a reverted handoff leaves behind.
    pub fn manager_degraded(&self) -> PathBuf {
        self.manager_dir().join(crate::upgrade::DEGRADED)
    }
    /// Per-generation boot attempt counters (WS1a §2).
    pub fn manager_boot_attempts(&self) -> PathBuf {
        self.manager_dir().join(crate::upgrade::ATTEMPTS)
    }
    /// One boot's attempt marker: the boot id is the token, so the same boot
    /// can never count twice.
    pub fn manager_attempt(&self, generation: &str, boot_id: &str) -> PathBuf {
        self.manager_boot_attempts()
            .join(generation)
            .join(crate::upgrade::boot_token(boot_id))
    }
    /// The durable upgrade fence: present means a handoff is not healthy yet,
    /// and every normal mutator refuses with exit 18.
    pub fn upgrade_fence(&self) -> PathBuf {
        self.state().join(crate::upgrade::FENCE)
    }
    /// The image-baked `/app/share/scourge` (factory binaries live under it).
    pub fn app_share(&self) -> PathBuf {
        self.fs_root.join("app").join("share").join("scourge")
    }
    /// Ownership token for durable locks. A PID is reused after a reboot, so
    /// the boot id decides whether a lock record describes *this* boot.
    /// Tests point `fs_root` at a fixture root, which takes precedence.
    pub fn boot_id(&self) -> String {
        let mut candidates = vec![self.fs_root.join("proc/sys/kernel/random/boot_id")];
        if self.fs_root != Path::new("/") {
            candidates.push(PathBuf::from("/proc/sys/kernel/random/boot_id"));
        }
        for candidate in candidates {
            if let Ok(text) = fs::read_to_string(&candidate) {
                let text = text.trim();
                if !text.is_empty() {
                    return text.to_string();
                }
            }
        }
        if let Some(value) = std::env::var_os("SCOURGE_BOOT_ID") {
            let value = value.to_string_lossy().trim().to_string();
            if !value.is_empty() {
                return value;
            }
        }
        "unknown".to_string()
    }

    /// Local package index: the discovery document `source add` writes and
    /// `source check`/`switch` read.
    pub fn index_path(&self) -> PathBuf {
        self.state().join("index.json")
    }

    /// Candidate pins: what each source resolves to. Never installed state.
    pub fn sources_lock_path(&self) -> PathBuf {
        self.state().join("sources.lock")
    }

    /// Serialises source-pin writes. Deliberately separate from
    /// [`Paths::lock`] so a source switch never collides with a transaction.
    pub fn sources_guard_path(&self) -> PathBuf {
        self.state().join("sources.lock.flock")
    }

    /// Append-only provenance trail for pin changes (who, what, why, consent).
    pub fn source_provenance_path(&self) -> PathBuf {
        self.audit().join("sources.jsonl")
    }

    /// Cached copies of network sources, for `--offline` after a fetch.
    pub fn source_cache(&self) -> PathBuf {
        self.state().join("sources").join("cache")
    }

    /// Layout/registry generation token. Phase 1B-1 has no layout allocator
    /// yet; this counter still bumps on every successful mutation so plan
    /// consent is invalidated by a registry/state change.
    pub fn registry_rev(&self) -> Result<u64> {
        let path = self.registry_rev_path();
        if !path.exists() {
            return Ok(0);
        }
        let text = fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        Ok(text.trim().parse().unwrap_or(0))
    }

    pub fn bump_registry_rev(&self) -> Result<u64> {
        // Serialize the read-modify-write independently of the install lock:
        // removal/rebuild paths bump after the transaction lock is released.
        let _lock = exclusive_lock(&self.state().join("registry.rev.lock"))?;
        let next = self.registry_rev()?.saturating_add(1);
        atomic_write(
            &self.registry_rev_path(),
            format!("{next}\n").as_bytes(),
            0o644,
            0,
            0,
            None,
        )?;
        Ok(next)
    }

    /// Monotonic completion sequence for the "finished while away" UI state.
    pub fn completion_seq(&self) -> Result<u64> {
        let path = self.completion_seq_path();
        if !path.exists() {
            return Ok(0);
        }
        let text = fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        Ok(text.trim().parse().unwrap_or(0))
    }

    pub fn next_completion_seq(&self) -> Result<u64> {
        let next = self.completion_seq()?.saturating_add(1);
        atomic_write(
            &self.completion_seq_path(),
            format!("{next}\n").as_bytes(),
            0o644,
            0,
            0,
            None,
        )?;
        Ok(next)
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
            self.control_dir(),
            self.manager_versions(),
            self.manager_dir(),
            self.service_state_dir(),
        ] {
            fs::create_dir_all(&dir)
                .with_context(|| format!("cannot create {}", dir.display()))?;
        }
        Ok(())
    }

    pub fn host(&self, destination: &str) -> Result<PathBuf> {
        resolve_in_root(&self.fs_root, destination)
    }

    /// `backups/<id>` for a path this manager reads or deletes. A package id
    /// becomes a directory name here, so it is checked as one path component on
    /// top of [`Paths::id_is_safe`]: `.`/`..`, a separator or a second
    /// component can never resolve outside `backups/`.
    pub fn backup_dir(&self, id: &str) -> Result<PathBuf> {
        if !Self::id_is_safe(id) || !single_component(id) {
            bail!(
                "refusing backup path for {id:?}: a package id is one path component, \
                 never '.'/'..' and never a separator"
            );
        }
        let path = self.backups().join(id);
        if path.parent() != Some(self.backups().as_path()) {
            bail!(
                "refusing backup path {}: it is not a direct child of {}",
                path.display(),
                self.backups().display()
            );
        }
        Ok(path)
    }

    /// `backups/<id>/<txn>`: the same rule for the transaction component, so a
    /// crafted snapshot path can never name another package's tree or the
    /// backups root itself.
    pub fn backup_txn_dir(&self, id: &str, txn: &str) -> Result<PathBuf> {
        let package = self.backup_dir(id)?;
        if !single_component(txn) {
            bail!("refusing backup path for {id:?}: {txn:?} is not one transaction component");
        }
        let path = package.join(txn);
        if path.parent() != Some(package.as_path()) {
            bail!(
                "refusing backup path {}: it is not a direct child of {}",
                path.display(),
                package.display()
            );
        }
        Ok(path)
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

/// One `Normal` path component and nothing else: `.`/`..` are `CurDir`/
/// `ParentDir`, and a separator or a second component both fail the second
/// `next()`.
fn single_component(value: &str) -> bool {
    let mut components = Path::new(value).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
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
/// A receipt written before the trail existed is not a degraded one.
fn audit_ok() -> String {
    crate::audit::OK.to_string()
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

/// A captured owner symlink. Adoption stores the link itself (path + relative
/// target); the target bytes are never adopted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnerLinkRecord {
    pub path: String,
    pub target: String,
}

/// One host QML file an A2 migration restored, and the exact bytes it
/// replaced. `snapshot` in [`MigrationRecord`] holds the patched copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostQmlRecord {
    pub path: String,
    pub patched_sha256: String,
    pub restore_sha256: String,
    pub restore_source: String,
}

/// The A2 migration record a migrated receipt carries (docs/25 §4). It is the
/// audit trail of what was replaced: the legacy id and set the catalog
/// selected, the digest the owner approved, where the pre-migration bytes were
/// snapshotted, and the host QML variants that were restored.
///
/// `id` is the migrated package id, so a receipt can answer "which legacy
/// install did this replace" without a second lookup. The legacy receipt
/// itself is retained in `Installed::replaced_receipts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationRecord {
    pub id: String,
    pub legacy_id: String,
    pub set_id: String,
    pub catalog_sha256: String,
    pub snapshot: String,
    #[serde(default)]
    pub host_qml: Vec<HostQmlRecord>,
    /// The declared legacy probe (port, process) the migration verified
    /// quiesced. The inverse re-verifies the same facts after stopping the new
    /// unit, so the receipt — not a catalog that may be gone — carries them.
    /// Receipts written before this field existed load as `None`: the inverse
    /// then verifies the unit state it can, and claims nothing more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_probe: Option<crate::adopt::ServiceProbe>,
}

/// The trust label a receipt carries before this field existed. It is a
/// disclosure ("no trust decision was recorded"), never a claim about bytes.
pub const TRUST_UNKNOWN: &str = "unknown";
/// A manager-owned record: an adoption, a removal or a built-in change the
/// manager authored itself, with no bundle signature to report.
pub const TRUST_MANAGER: &str = "manager";

fn unknown_trust() -> String {
    TRUST_UNKNOWN.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledTile {
    pub tile_id: String,
    #[serde(default)]
    pub order: u32,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub tile_qml: String,
    #[serde(default)]
    pub page_qml: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub allow_driving: bool,
    /// Published to the adapter registry; the tile and page QML declare the
    /// matching `qmlGeneration` marker. Receipts written before the field
    /// existed default to the initial generation `1`.
    #[serde(default = "crate::manifest::default_qml_generation")]
    pub qml_generation: u32,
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
    /// Trust decision the bytes were accepted under (`unsigned`,
    /// `signed:<key-id>`, `manager` for a manager-owned record). Receipts
    /// written before this field existed load as `unknown`; that is a label,
    /// never a signature claim.
    #[serde(default = "unknown_trust")]
    pub trust: String,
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
    /// Runtime service grant recorded at install, adoption and reapply. The
    /// receipt is the authority for `runtime_control`; receipts written before
    /// the grant existed load with an empty list and grant nothing.
    #[serde(default)]
    pub service_specs: Vec<ServiceSpec>,
    #[serde(default)]
    pub data: Vec<String>,
    #[serde(default)]
    pub micom: Vec<String>,
    /// Schema-2 identity/relation metadata. Old schema-1 receipts load with
    /// empty defaults; an empty lineage is "unknown", not a mismatch.
    #[serde(default)]
    pub lineage: String,
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub provides: Vec<Capability>,
    #[serde(default)]
    pub requires: Vec<Capability>,
    #[serde(default)]
    pub conflicts: Vec<Conflict>,
    #[serde(default)]
    pub replaces: Vec<ReplaceSpec>,
    #[serde(default)]
    pub ui_tiles: Vec<InstalledTile>,
    /// `ui.contributions@1` descriptors accepted from this package's signed
    /// manifest. The registry publisher merges these installed descriptors;
    /// no package-authored registry file is trusted.
    #[serde(default)]
    pub ui_contributions: Vec<ContributionDescriptor>,
    /// Set when the receipt was created by `adopt`, never by install.
    #[serde(default)]
    pub legacy_id: String,
    /// Private adoption snapshot directory. Removal restores it; a missing
    /// snapshot fails closed instead of deleting unmanaged bytes.
    #[serde(default)]
    pub adoption_backup: Option<String>,
    /// Receipts of installed packages this package atomically replaced.
    /// Removal restores them (and their files) instead of leaving the
    /// replaced identity lost.
    #[serde(default)]
    pub replaced_receipts: Vec<Installed>,
    /// Prior enabled/active state of services retired by a replacement, so
    /// removing the replacing package can restore them exactly.
    #[serde(default)]
    pub replaced_service_states: Vec<crate::transaction::ServicePriorState>,
    /// Symlinks captured at adoption. `remove` recreates each one; a captured
    /// link is never followed while the inventory is verified.
    #[serde(default)]
    pub owner_links: Vec<OwnerLinkRecord>,
    /// Legacy service captured at adoption and its prior active state.
    #[serde(default)]
    pub legacy_service: Option<String>,
    #[serde(default)]
    pub legacy_service_active: bool,
    /// The source pin these bytes were installed from. Written only by apply,
    /// from the plan; `source switch` never edits a receipt, so provenance
    /// changes only when a new install lands. `None` for a local/USB bundle,
    /// and absent (not empty) on receipts written before this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<crate::source::SourceProvenance>,
    /// Prior boot-time enablement, captured for the same restore. `None` is
    /// "unknown": a receipt written before adoption captured enablement, or an
    /// adoption that ran without a service probe. An unknown state is never
    /// turned into an active enable/disable.
    #[serde(default)]
    pub legacy_service_enabled: Option<bool>,
    /// Set when this receipt was written by A2 `migrate`. It replaces the
    /// legacy install the record names and keeps that install's receipt in
    /// `replaced_receipts` for audit. `legacy_id` stays empty: a migrated
    /// receipt is an install, not an adoption. `Engine::remove` dispatches a
    /// receipt carrying this record to the ordered inverse
    /// (`remove_migrated`), never to the generic path: the generic one would
    /// re-start the deleted legacy unit from `replaced_service_states`
    /// (docs/25 §4.1–4.2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migration: Option<MigrationRecord>,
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

    /// Every backup path this receipt still needs: its own file records and
    /// adoption snapshot, the snapshot a migration recorded, and the same for
    /// every receipt it retains in `replaced_receipts` (a migration keeps the
    /// legacy receipt, which keeps its own adoption snapshot).
    ///
    /// Backup pruning and package removal consult this so a restore point a
    /// live receipt names is never deleted underneath it.
    pub fn backup_references(&self) -> Vec<String> {
        let mut out = Vec::new();
        // A retained adoption can carry the same id as the receipt that
        // retains it (a migration replaces `battery` and keeps the adopted
        // `battery` receipt), so the walk is by value, never by id.
        let mut queue: Vec<&Installed> = vec![self];
        while let Some(receipt) = queue.pop() {
            if let Some(backup) = receipt.adoption_backup.as_deref() {
                out.push(backup.to_string());
            }
            if let Some(snapshot) = receipt
                .migration
                .as_ref()
                .map(|migration| migration.snapshot.as_str())
            {
                out.push(snapshot.to_string());
            }
            for file in &receipt.files {
                if let Some(backup) = file.backup.as_deref() {
                    out.push(backup.to_string());
                }
            }
            queue.extend(receipt.replaced_receipts.iter());
        }
        out.sort();
        out.dedup();
        out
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
            // `remove`, `retire` and `restore-replaced` records describe bytes
            // this receipt no longer owns; only an installed record with a
            // hash is drift-checkable.
            if !matches!(file.operation.as_str(), "" | "write" | "adopt")
                || file.sha256.is_empty()
            {
                continue;
            }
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

    /// Pure policy check: runtime control of `unit` is granted to
    /// `package_id` only when this is that package's receipt, the receipt was
    /// installed from a manifest, and the receipt records the unit with
    /// `runtime_control: true`. Side-effect free; an old receipt with an empty
    /// `service_specs` grants nothing (fail closed).
    pub fn runtime_control_granted(&self, package_id: &str, unit: &str) -> bool {
        self.id == package_id
            && !self.manifest_sha256.is_empty()
            && !unit.is_empty()
            && self
                .service_specs
                .iter()
                .any(|spec| spec.runtime_control && spec.unit == unit)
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
    pub unchanged: Vec<String>,
    #[serde(default)]
    pub rolled_back: Vec<String>,
    #[serde(default)]
    pub operations: Vec<String>,
    #[serde(default)]
    pub requires_reboot: bool,
    #[serde(default)]
    pub plan_id: String,
    #[serde(default)]
    pub consent_fp: String,
    /// Trust decision the plan was consented under (`unsigned`, `signed:<key>`
    /// or the manager-owned label `manager`). Recorded so the receipt shows
    /// whether an install was unsigned/repo-trusted; it is not a signature.
    #[serde(default)]
    pub trust: String,
    /// The paired `(code, id)` acceptances this transaction ran under and the
    /// full accepted ID set (the pairs' IDs plus every code-less ID). Both are
    /// written from the same resolution so neither can drop an acceptance.
    #[serde(default)]
    pub accepted_warnings: Vec<crate::warnings::AcceptedWarning>,
    #[serde(default)]
    pub accepted_warning_ids: Vec<String>,
    #[serde(default)]
    pub soft_warnings: Vec<String>,
    #[serde(default)]
    pub note: String,
    /// Trail health for this transaction: `ok`, or `degraded` when the
    /// post-commit audit append failed. A degraded receipt is a committed
    /// transaction whose outcome line is missing — the commit stands.
    #[serde(default = "audit_ok")]
    pub audit: String,
    /// The source pin the applied plan carried, for the same reason the
    /// installed receipt keeps it: the transaction record must name the origin
    /// it was consented to. Absent on receipts written before this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<crate::source::SourceProvenance>,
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
pub struct JobPhase {
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub started_at: u64,
    #[serde(default)]
    pub finished_at: u64,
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
    /// Consent captured when the job was accepted. The worker rebuilds the
    /// plan and revalidates this under the mutation lock before applying.
    #[serde(default)]
    pub plan_id: String,
    #[serde(default)]
    pub plan_sha256: String,
    #[serde(default)]
    pub consent_fp: String,
    #[serde(default)]
    pub accepted_warnings: Vec<crate::warnings::AcceptedWarning>,
    #[serde(default)]
    pub accepted_warning_ids: Vec<String>,
    #[serde(default)]
    pub confirm_h1: bool,
    #[serde(default)]
    pub trust_decision: String,
    /// Assigned when the job reaches a terminal state. Strictly increasing
    /// across all completed jobs.
    #[serde(default)]
    pub completion_seq: u64,
    #[serde(default)]
    pub started_at: Option<u64>,
    #[serde(default)]
    pub finished_at: Option<u64>,
    #[serde(default)]
    pub receipt_id: Option<String>,
    #[serde(default)]
    pub changed: Vec<String>,
    #[serde(default)]
    pub unchanged: Vec<String>,
    #[serde(default)]
    pub rolled_back: Vec<String>,
    #[serde(default)]
    pub soft_warnings: Vec<String>,
    #[serde(default)]
    pub reboot_required: bool,
    #[serde(default)]
    pub phases: Vec<JobPhase>,
    #[serde(default)]
    pub receipt: Option<Receipt>,
    #[serde(default)]
    pub error: Option<String>,
}

impl Job {
    pub fn new(
        id: String,
        bundle: String,
        allow_unsigned: bool,
        plan_id: &str,
        plan_sha256: &str,
        consent_fp: &str,
        accepted_warnings: &[crate::warnings::AcceptedWarning],
        accepted_warning_ids: &[String],
        confirm_h1: bool,
        trust_decision: &str,
    ) -> Job {
        let now = now_epoch();
        Job {
            id,
            bundle,
            approve: true,
            allow_unsigned,
            status: "pending".into(),
            created: now,
            updated: now,
            plan_id: plan_id.to_string(),
            plan_sha256: plan_sha256.to_string(),
            consent_fp: consent_fp.to_string(),
            accepted_warnings: accepted_warnings.to_vec(),
            // The full accepted ID set, not just the paired codes: an uncoded
            // hard warning is accepted by ID alone, and the worker revalidates
            // against this list.
            accepted_warning_ids: accepted_warning_ids.to_vec(),
            confirm_h1,
            trust_decision: trust_decision.to_string(),
            completion_seq: 0,
            started_at: None,
            finished_at: None,
            receipt_id: None,
            changed: Vec::new(),
            unchanged: Vec::new(),
            rolled_back: Vec::new(),
            soft_warnings: Vec::new(),
            reboot_required: false,
            phases: vec![
                phase("load"),
                phase("consent"),
                phase("apply"),
                phase("finalize"),
            ],
            receipt: None,
            error: None,
        }
    }

    pub fn phase(&mut self, name: &str, status: &str, detail: &str) {
        let now = now_epoch();
        if let Some(phase) = self.phases.iter_mut().find(|p| p.name == name) {
            if status == "running" && phase.started_at == 0 {
                phase.started_at = now;
            }
            if matches!(status, "ok" | "failed" | "skipped") {
                phase.finished_at = now;
            }
            phase.status = status.to_string();
            if !detail.is_empty() {
                phase.detail = detail.to_string();
            }
        }
        self.updated = now;
    }

    pub fn finish(&mut self, status: &str) {
        let now = now_epoch();
        self.status = status.to_string();
        self.finished_at = Some(now);
        self.updated = now;
    }

    /// The currently active mutating job, if any. Pending jobs are included:
    /// accepting a second job while one is queued would violate the single
    /// active mutating job invariant.
    pub fn active(paths: &Paths) -> Result<Option<Job>> {
        Ok(Self::list(paths)?
            .into_iter()
            .find(|j| matches!(j.status.as_str(), "pending" | "running")))
    }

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
        let candidates = [
            paths.jobs().join(format!("{id}.json")),
            paths.state().join("jobs").join(format!("{id}.json")),
        ];
        for path in candidates.iter() {
            if !path.exists() {
                continue;
            }
            let job: Job = serde_json::from_slice(&fs::read(path)?)
                .with_context(|| format!("invalid job {}", path.display()))?;
            return Ok(Some(job));
        }
        Ok(None)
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
        out.sort_by(|a, b| a.created.cmp(&b.created).then_with(|| a.id.cmp(&b.id)));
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

fn phase(name: &str) -> JobPhase {
    JobPhase {
        name: name.to_string(),
        status: "pending".into(),
        detail: String::new(),
        started_at: 0,
        finished_at: 0,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UiSeen {
    #[serde(default)]
    pub last_seen_seq: u64,
    #[serde(default)]
    pub updated: u64,
}

impl UiSeen {
    pub fn load(paths: &Paths) -> Result<UiSeen> {
        let path = paths.ui_seen_path();
        if !path.exists() {
            return Ok(UiSeen::default());
        }
        serde_json::from_slice(&fs::read(&path)?)
            .with_context(|| format!("invalid UI seen state {}", path.display()))
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        paths.ensure_dirs()?;
        atomic_write(
            &paths.ui_seen_path(),
            &serde_json::to_vec_pretty(self)?,
            0o644,
            0,
            0,
            None,
        )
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn unique(prefix: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "scourge-state-{prefix}-{}-{}-{}",
            std::process::id(),
            now_epoch(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn spec(unit: &str, runtime_control: bool) -> ServiceSpec {
        ServiceSpec {
            unit: unit.into(),
            enable: false,
            start: None,
            runtime_control,
            listen: Vec::new(),
        }
    }

    #[test]
    fn old_receipt_without_service_specs_loads_empty_and_denies() {
        let root = unique("old-receipt");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        fs::write(
            paths.installed_path("airplay").unwrap(),
            br#"{"id":"airplay","version":"1.0.0",
                 "manifest_sha256":"manifest-airplay",
                 "services":["airplay-receiver.service"]}"#,
        )
        .unwrap();

        let installed = Installed::load(&paths, "airplay").unwrap().unwrap();
        assert!(installed.service_specs.is_empty());
        assert!(!installed.runtime_control_granted("airplay", "airplay-receiver.service"));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn runtime_control_flags_roundtrip_in_the_receipt() {
        let root = unique("grant-roundtrip");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let installed = Installed {
            id: "airplay".into(),
            version: "1.0.0".into(),
            display_name: String::new(),
            manifest_sha256: "manifest-airplay".into(),
            provenance: "manager".into(),
            trust: "manager".into(),
            protected: false,
            removable: true,
            requires_reboot: false,
            installed_at: 0,
            files: Vec::new(),
            operations: Vec::new(),
            services: vec![
                "airplay-receiver.service".into(),
                "airplay-control.service".into(),
            ],
            service_specs: vec![
                spec("airplay-receiver.service", true),
                spec("airplay-control.service", false),
            ],
            data: Vec::new(),
            micom: Vec::new(),
            lineage: "scourge.airplay".into(),
            class: "app".into(),
            scope: "package".into(),
            provides: Vec::new(),
            requires: Vec::new(),
            conflicts: Vec::new(),
            replaces: Vec::new(),
            ui_tiles: Vec::new(),
            ui_contributions: Vec::new(),
            legacy_id: String::new(),
            adoption_backup: None,
            replaced_receipts: Vec::new(),
            replaced_service_states: Vec::new(),
            owner_links: Vec::new(),
            legacy_service: None,
            legacy_service_active: false,
            legacy_service_enabled: None,
            source: None,
            migration: None,
        };
        installed.save(&paths).unwrap();

        let loaded = Installed::load(&paths, "airplay").unwrap().unwrap();
        assert_eq!(loaded.service_specs.len(), 2);
        assert!(loaded.service_specs[0].runtime_control);
        assert!(!loaded.service_specs[1].runtime_control);

        let raw: serde_json::Value =
            serde_json::from_slice(&fs::read(paths.installed_path("airplay").unwrap()).unwrap())
                .unwrap();
        assert_eq!(raw["service_specs"][0]["runtime_control"], true);
        assert!(
            raw["service_specs"][1].get("runtime_control").is_none(),
            "false is the serde default and roundtrips as absent"
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn grant_requires_the_package_and_unit_to_match() {
        let root = unique("grant-match");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        fs::write(
            paths.installed_path("airplay").unwrap(),
            br#"{"id":"airplay","version":"1.0.0",
                 "manifest_sha256":"manifest-airplay",
                 "services":["airplay-receiver.service"],
                 "service_specs":[{"unit":"airplay-receiver.service",
                                   "runtime_control":true}]}"#,
        )
        .unwrap();
        let installed = Installed::load(&paths, "airplay").unwrap().unwrap();
        assert!(installed.runtime_control_granted("airplay", "airplay-receiver.service"));
        assert!(!installed.runtime_control_granted("other", "airplay-receiver.service"));
        assert!(!installed.runtime_control_granted("airplay", "other.service"));
        assert!(!installed.runtime_control_granted("airplay", ""));

        // Adopted receipts have no manifest hash and never get the grant.
        fs::write(
            paths.installed_path("wifi1b").unwrap(),
            br#"{"id":"wifi1b","version":"1.0.0",
                 "manifest_sha256":"",
                 "service_specs":[{"unit":"wifi1b-daemon.service",
                                   "runtime_control":true}]}"#,
        )
        .unwrap();
        let adopted = Installed::load(&paths, "wifi1b").unwrap().unwrap();
        assert!(!adopted.runtime_control_granted("wifi1b", "wifi1b-daemon.service"));
        fs::remove_dir_all(&root).ok();
    }
}
