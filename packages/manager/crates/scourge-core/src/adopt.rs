// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Exact legacy adoption: verify a catalogued inventory, snapshot it and
//! write a `legacy-adopted` receipt without changing managed bytes.

use crate::state::{FileRecord, Installed, Paths};
use crate::util::{copy_file_with_metadata, exclusive_lock, now_epoch, sha256_file, validate_destination};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyCatalog {
    pub schema: u32,
    pub packages: Vec<LegacyPackage>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyPackage {
    pub legacy_id: String,
    pub package: String,
    pub version: String,
    #[serde(default)]
    pub lineage: String,
    #[serde(default)]
    pub display_name: String,
    pub inventory_path: String,
    #[serde(default)]
    pub managed: Vec<LegacyFile>,
    #[serde(default)]
    pub owner_data: Vec<String>,
    #[serde(default)]
    pub accounts: Vec<LegacyAccount>,
    #[serde(default)]
    pub service: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyFile {
    pub path: String,
    pub any_of: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyAccount {
    pub path: String,
    pub line: String,
    #[serde(default)]
    pub optional: bool,
}

#[derive(Debug, Serialize)]
pub struct AdoptResult {
    pub status: String,
    pub legacy_id: String,
    pub package: String,
    pub inventory_path: String,
    pub managed: Vec<String>,
    pub owner_data: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    pub service: String,
    pub service_active: bool,
    pub service_stopped: bool,
}

fn load_catalog(paths: &Paths) -> Result<LegacyCatalog> {
    let path = paths.legacy_catalog_path();
    if !path.exists() {
        bail!(
            "no legacy catalog at {}; capture the inventory with docs/23 and install the catalog first",
            path.display()
        );
    }
    let catalog: LegacyCatalog = serde_json::from_slice(
        &fs::read(&path).with_context(|| format!("cannot read {}", path.display()))?,
    )
    .with_context(|| format!("invalid legacy catalog {}", path.display()))?;
    if catalog.schema != 1 {
        bail!("unsupported legacy catalog schema {}", catalog.schema);
    }
    Ok(catalog)
}

fn systemctl() -> PathBuf {
    std::env::var_os("SCOURGE_SYSTEMCTL")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("systemctl"))
}

fn systemd_disabled() -> bool {
    std::env::var_os("SCOURGE_SYSTEMCTL").is_none()
        && std::env::var_os("SCOURGE_NO_SYSTEMD").is_some()
}

fn service_active(unit: &str) -> Result<bool> {
    if unit.is_empty() || systemd_disabled() {
        return Ok(false);
    }
    let status = Command::new(systemctl())
        .args(["is-active", "--quiet", unit])
        .status()
        .with_context(|| format!("cannot probe service {unit}"))?;
    Ok(status.success())
}

fn stop_service(unit: &str) -> Result<()> {
    if unit.is_empty() || systemd_disabled() {
        return Ok(());
    }
    let status = Command::new(systemctl())
        .args(["stop", unit])
        .status()
        .with_context(|| format!("cannot stop service {unit}"))?;
    if !status.success() {
        bail!("systemctl stop {unit} failed");
    }
    if service_active(unit)? {
        bail!("service {unit} is still active after stop");
    }
    Ok(())
}

fn start_service(unit: &str) {
    if unit.is_empty() || systemd_disabled() {
        return;
    }
    let _ = Command::new(systemctl()).args(["start", unit]).status();
}

/// Restore the prior active state after an adopted receipt is removed.
pub fn restore_service(unit: &str) -> Result<()> {
    if unit.is_empty() || systemd_disabled() {
        return Ok(());
    }
    start_service(unit);
    if !service_active(unit)? {
        bail!("legacy service {unit} did not become active after restore");
    }
    Ok(())
}

fn list_tree(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(root).with_context(|| format!("cannot list {}", root.display()))? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            // Owner data often carries a convenience symlink such as
            // backup/latest. It is not a managed byte and is skipped; a
            // managed file is still rejected below when its hash is checked.
            continue;
        }
        if meta.is_dir() {
            list_tree(&path, out)?;
        } else if meta.is_file() {
            out.push(path);
        } else {
            bail!("refusing to adopt special file {}", path.display());
        }
    }
    Ok(())
}

fn under(path: &str, prefix: &str) -> bool {
    path == prefix || path.starts_with(&format!("{prefix}/"))
}

fn snapshot_file(source: &Path, snapshot: &Path, rel: &str) -> Result<PathBuf> {
    let destination = snapshot.join("managed").join(rel.trim_start_matches('/'));
    copy_file_with_metadata(source, &destination)?;
    Ok(destination)
}

fn snapshot_owner(source: &Path, snapshot: &Path, rel: &str) -> Result<()> {
    let destination = snapshot.join("owner").join(rel.trim_start_matches('/'));
    let meta = fs::symlink_metadata(source)?;
    if meta.is_dir() {
        fs::create_dir_all(&destination)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let child = entry.file_name();
            let child_rel = format!("{}/{}", rel.trim_end_matches('/'), child.to_string_lossy());
            snapshot_owner(&entry.path(), snapshot, &child_rel)?;
        }
    } else if meta.file_type().is_symlink() {
        // Owner convenience link; not part of the managed adoption snapshot.
    } else if meta.is_file() {
        copy_file_with_metadata(source, &destination)?;
    } else {
        bail!("refusing to snapshot special file {}", source.display());
    }
    Ok(())
}

/// Verify and (with `approve`) adopt a catalogued legacy package.
pub fn adopt(paths: &Paths, legacy_id: &str, approve: bool) -> Result<AdoptResult> {
    paths.ensure_dirs()?;
    let _lock = if approve {
        Some(exclusive_lock(&paths.lock())?)
    } else {
        None
    };
    if approve {
        if let Some(pending) = crate::transaction::pending_transaction(paths)? {
            bail!("a pending transaction {pending} must be recovered before adoption");
        }
    }
    let catalog = load_catalog(paths)?;
    let entry = catalog
        .packages
        .iter()
        .find(|package| package.legacy_id == legacy_id)
        .ok_or_else(|| anyhow::anyhow!("legacy id {legacy_id} is not in the catalog"))?;
    if Installed::load(paths, &entry.package)?.is_some() {
        bail!("package {} already has a receipt", entry.package);
    }
    validate_destination(&entry.inventory_path)?;
    let inventory = paths.host(&entry.inventory_path)?;
    let inventory_meta = fs::symlink_metadata(&inventory)
        .with_context(|| format!("legacy inventory {} is missing", entry.inventory_path))?;
    if inventory_meta.file_type().is_symlink() || !inventory_meta.is_dir() {
        bail!(
            "legacy inventory {} is a symlink or not a real directory",
            entry.inventory_path
        );
    }
    for file in &entry.managed {
        validate_destination(&file.path)?;
        // Managed files may live outside the data inventory (the Wifi1b unit
        // and QML components are product-owned but not under /rw_data).
        // The catalog is owner-installed and every path is hash-gated below.
        if file.any_of.is_empty() {
            bail!("managed file {} has no known hash", file.path);
        }
        let host = paths.host(&file.path)?;
        let meta = fs::symlink_metadata(&host)
            .with_context(|| format!("managed file {} is missing", file.path))?;
        if !meta.file_type().is_file() {
            bail!("managed file {} is not a regular file", file.path);
        }
        let got = sha256_file(&host)?;
        if !file.any_of.iter().any(|known| known == &got) {
            bail!(
                "managed file {} is an unknown variant (got {got}); refusing adoption",
                file.path
            );
        }
    }
    for path in &entry.owner_data {
        validate_destination(path)?;
        if !under(path, &entry.inventory_path) {
            bail!("owner data {path} is outside the inventory");
        }
    }
    for account in &entry.accounts {
        validate_destination(&account.path)?;
        let host = paths.host(&account.path)?;
        if !host.exists() {
            if account.optional {
                continue;
            }
            bail!("required account file {} is missing", account.path);
        }
        let text = fs::read_to_string(&host)
            .with_context(|| format!("cannot read account file {}", account.path))?;
        if !text.lines().any(|line| line == account.line) {
            bail!(
                "account file {} does not contain the exact expected line",
                account.path
            );
        }
    }

    let mut tree = Vec::new();
    list_tree(&inventory, &mut tree)?;
    for path in &tree {
        let relative = path
            .strip_prefix(&paths.fs_root)
            .with_context(|| format!("{} is outside the target root", path.display()))?;
        let text = format!("/{}", relative.to_string_lossy());
        let managed = entry.managed.iter().any(|file| file.path == text);
        let owner = entry.owner_data.iter().any(|prefix| under(&text, prefix));
        if !managed && !owner {
            bail!("unknown file {text} in the legacy inventory; refusing adoption");
        }
    }

    let active = service_active(&entry.service)?;
    if !approve {
        return Ok(AdoptResult {
            status: "verified".into(),
            legacy_id: entry.legacy_id.clone(),
            package: entry.package.clone(),
            inventory_path: entry.inventory_path.clone(),
            managed: entry.managed.iter().map(|file| file.path.clone()).collect(),
            owner_data: entry.owner_data.clone(),
            snapshot: None,
            service: entry.service.clone(),
            service_active: active,
            service_stopped: false,
        });
    }

    crate::vehicle::check_park(paths)?;
    let mut snapshot_bytes = 0u64;
    for file in &entry.managed {
        let host = paths.host(&file.path)?;
        snapshot_bytes = snapshot_bytes.saturating_add(fs::metadata(&host)?.len());
    }
    for path in &entry.owner_data {
        let host = paths.host(path)?;
        if host.is_dir() {
            let mut tree = Vec::new();
            list_tree(&host, &mut tree)?;
            for file in tree {
                snapshot_bytes = snapshot_bytes.saturating_add(fs::metadata(file)?.len());
            }
        } else if host.is_file() {
            snapshot_bytes = snapshot_bytes.saturating_add(fs::metadata(&host)?.len());
        }
    }
    let limits = crate::gates::Gates::embedded()
        .map(|gates| gates.limits)
        .unwrap_or(crate::gates::Limits {
            max_payload_file_bytes: 32 * 1024 * 1024,
            max_total_backup_bytes: 32 * 1024 * 1024,
            free_space_margin_bytes: 0,
        });
    if snapshot_bytes > limits.max_total_backup_bytes {
        bail!(
            "adoption snapshot needs {} bytes, above max_total_backup_bytes {}",
            snapshot_bytes,
            limits.max_total_backup_bytes
        );
    }
    let backup_parent = paths.backups();
    let (free, _) = crate::util::free_space(&backup_parent)?;
    if free < snapshot_bytes.saturating_add(limits.free_space_margin_bytes) {
        bail!(
            "not enough free space for the adoption snapshot: need {}, {} available",
            snapshot_bytes.saturating_add(limits.free_space_margin_bytes),
            free
        );
    }
    let stopped = active;
    if active {
        stop_service(&entry.service)?;
    }
    let txn = format!(
        "adopt-{}-{}",
        legacy_id,
        now_epoch()
    );
    let snapshot = paths.backups().join(&entry.package).join(&txn);
    let result = (|| -> Result<Installed> {
        fs::create_dir_all(&snapshot)?;
        let mut files = Vec::new();
        for file in &entry.managed {
            let host = paths.host(&file.path)?;
            let got = sha256_file(&host)?;
            let backup = snapshot_file(&host, &snapshot, &file.path)?;
            files.push(FileRecord {
                destination: file.path.clone(),
                sha256: got.clone(),
                operation: "adopt".into(),
                prior_sha256: Some(got),
                backup: Some(backup.to_string_lossy().to_string()),
            });
        }
        for path in &entry.owner_data {
            let host = paths.host(path)?;
            if host.exists() {
                snapshot_owner(&host, &snapshot, path)?;
            }
        }
        let receipt = Installed {
            id: entry.package.clone(),
            version: entry.version.clone(),
            display_name: if entry.display_name.is_empty() {
                entry.package.clone()
            } else {
                entry.display_name.clone()
            },
            manifest_sha256: String::new(),
            provenance: "legacy-adopted".into(),
            protected: false,
            removable: true,
            requires_reboot: false,
            installed_at: now_epoch(),
            files,
            operations: Vec::new(),
            services: Vec::new(),
            data: entry.owner_data.clone(),
            micom: Vec::new(),
            lineage: entry.lineage.clone(),
            class: "app".into(),
            scope: "system".into(),
            provides: Vec::new(),
            conflicts: Vec::new(),
            replaces: Vec::new(),
            ui_tiles: Vec::new(),
            ui_contributions: Vec::new(),
            legacy_id: entry.legacy_id.clone(),
            adoption_backup: Some(snapshot.to_string_lossy().to_string()),
            replaced_receipts: Vec::new(),
            legacy_service: if entry.service.is_empty() {
                None
            } else {
                Some(entry.service.clone())
            },
            legacy_service_active: active,
        };
        receipt.save(paths)?;
        Ok(receipt)
    })();
    match result {
        Ok(_) => Ok(AdoptResult {
            status: "adopted".into(),
            legacy_id: entry.legacy_id.clone(),
            package: entry.package.clone(),
            inventory_path: entry.inventory_path.clone(),
            managed: entry.managed.iter().map(|file| file.path.clone()).collect(),
            owner_data: entry.owner_data.clone(),
            snapshot: Some(snapshot.to_string_lossy().to_string()),
            service: entry.service.clone(),
            service_active: false,
            service_stopped: stopped,
        }),
        Err(error) => {
            let _ = fs::remove_dir_all(&snapshot);
            if stopped {
                start_service(&entry.service);
            }
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::sha256_bytes;

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn unique(prefix: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "scourge-adopt-{prefix}-{}-{}-{}",
            std::process::id(),
            now_epoch(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn park(paths: &Paths) {
        fs::write(
            crate::vehicle::vehicle_path(paths),
            r#"{"gear":"P","known":true,"age_ms":0}"#,
        )
        .unwrap();
    }

    fn write_catalog(paths: &Paths, root: &Path, hash: &str) {
        let inventory = root.join("rw_data/legacy");
        fs::create_dir_all(inventory.join("config")).unwrap();
        fs::write(inventory.join("bin"), b"legacy").unwrap();
        fs::write(inventory.join("config/keep"), b"owner").unwrap();
        let catalog = serde_json::json!({
            "schema": 1,
            "packages": [{
                "legacy_id": "legacy",
                "package": "legacy-app",
                "version": "1.0.0",
                "lineage": "scourge.legacy-app",
                "display_name": "Legacy",
                "inventory_path": "/rw_data/legacy",
                "managed": [{"path": "/rw_data/legacy/bin", "any_of": [hash]}],
                "owner_data": ["/rw_data/legacy/config"]
            }]
        });
        fs::write(
            paths.legacy_catalog_path(),
            serde_json::to_vec_pretty(&catalog).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn verifies_snapshots_and_writes_adopted_receipt() {
        let _env = ENV_LOCK.lock().unwrap();
        let root = unique("ok");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let hash = sha256_bytes(b"legacy");
        write_catalog(&paths, &root, &hash);
        let verified = adopt(&paths, "legacy", false).unwrap();
        assert_eq!(verified.status, "verified");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());

        park(&paths);
        let result = adopt(&paths, "legacy", true).unwrap();
        assert_eq!(result.status, "adopted");
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        assert_eq!(receipt.provenance, "legacy-adopted");
        assert_eq!(receipt.legacy_id, "legacy");
        assert!(receipt.adoption_backup.as_deref().unwrap().contains("adopt-legacy"));
        assert!(Path::new(receipt.files[0].backup.as_deref().unwrap()).exists());
        assert_eq!(fs::read(root.join("rw_data/legacy/bin")).unwrap(), b"legacy");

        fs::write(
            crate::vehicle::vehicle_path(&paths),
            r#"{"gear":"P","known":true,"age_ms":0}"#,
        )
        .unwrap();
        crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap();
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
        assert_eq!(fs::read(root.join("rw_data/legacy/bin")).unwrap(), b"legacy");
        assert_eq!(fs::read(root.join("rw_data/legacy/config/keep")).unwrap(), b"owner");
    }

    fn write_owner_only_catalog(paths: &Paths, root: &Path) {
        fs::create_dir_all(root.join("rw_data/legacy/config")).unwrap();
        fs::write(root.join("rw_data/legacy/config/keep"), b"owner").unwrap();
        let catalog = serde_json::json!({
            "schema": 1,
            "packages": [{
                "legacy_id": "legacy",
                "package": "legacy-app",
                "version": "1.0.0",
                "lineage": "scourge.legacy-app",
                "display_name": "Legacy",
                "inventory_path": "/rw_data/legacy",
                "managed": [],
                "owner_data": ["/rw_data/legacy/config"]
            }]
        });
        fs::write(
            paths.legacy_catalog_path(),
            serde_json::to_vec_pretty(&catalog).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn rejects_a_symlinked_inventory_root() {
        let _env = ENV_LOCK.lock().unwrap();
        let root = unique("inventory-symlink");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        fs::create_dir_all(root.join("rw_data/legacy-real")).unwrap();
        std::os::unix::fs::symlink(
            root.join("rw_data/legacy-real"),
            root.join("rw_data/legacy"),
        )
        .unwrap();
        let catalog = serde_json::json!({
            "schema": 1,
            "packages": [{
                "legacy_id": "legacy",
                "package": "legacy-app",
                "version": "1.0.0",
                "inventory_path": "/rw_data/legacy",
                "managed": [],
                "owner_data": ["/rw_data/legacy"]
            }]
        });
        fs::write(paths.legacy_catalog_path(), serde_json::to_vec_pretty(&catalog).unwrap()).unwrap();
        let err = adopt(&paths, "legacy", false).unwrap_err();
        assert!(format!("{err:#}").contains("symlink"), "{err:#}");
    }

    #[test]
    fn adopts_external_managed_files_and_skips_owner_symlinks() {
        let _env = ENV_LOCK.lock().unwrap();
        let root = unique("external");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        fs::create_dir_all(root.join("rw_data/legacy/config")).unwrap();
        fs::write(root.join("rw_data/legacy/config/keep"), b"owner").unwrap();
        std::os::unix::fs::symlink(
            root.join("rw_data/legacy/config/keep"),
            root.join("rw_data/legacy/latest"),
        )
        .unwrap();
        fs::create_dir_all(root.join("etc/systemd/system")).unwrap();
        fs::write(root.join("etc/systemd/system/legacy.service"), b"unit").unwrap();
        let unit_hash = sha256_bytes(b"unit");
        let catalog = serde_json::json!({
            "schema": 1,
            "packages": [{
                "legacy_id": "legacy",
                "package": "legacy-app",
                "version": "1.0.0",
                "inventory_path": "/rw_data/legacy",
                "managed": [{"path": "/etc/systemd/system/legacy.service", "any_of": [unit_hash]}],
                "owner_data": ["/rw_data/legacy"],
                "service": "legacy.service"
            }]
        });
        fs::write(paths.legacy_catalog_path(), serde_json::to_vec_pretty(&catalog).unwrap()).unwrap();
        park(&paths);
        let result = adopt(&paths, "legacy", true).unwrap();
        assert_eq!(result.status, "adopted");
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        assert!(receipt.files.iter().any(|f| f.destination == "/etc/systemd/system/legacy.service"));
        assert_eq!(fs::read(root.join("rw_data/legacy/config/keep")).unwrap(), b"owner");
    }

    #[test]
    fn missing_or_modified_adoption_snapshot_fails_closed() {
        let _env = ENV_LOCK.lock().unwrap();
        let root = unique("snapshot");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        write_owner_only_catalog(&paths, &root);
        park(&paths);
        let result = adopt(&paths, "legacy", true).unwrap();
        fs::remove_dir_all(result.snapshot.unwrap()).unwrap();
        let err = crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap_err();
        assert!(format!("{err:#}").contains("adoption snapshot"), "{err:#}");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_some());

        let root = unique("modified");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let hash = sha256_bytes(b"legacy");
        write_catalog(&paths, &root, &hash);
        park(&paths);
        let result = adopt(&paths, "legacy", true).unwrap();
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        fs::write(receipt.files[0].backup.as_deref().unwrap(), b"tampered").unwrap();
        let err = crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap_err();
        assert!(format!("{err:#}").contains("modified"), "{err:#}");
        assert_eq!(fs::read(root.join("rw_data/legacy/bin")).unwrap(), b"legacy");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_some());
        assert!(Path::new(result.snapshot.as_deref().unwrap()).exists());

        let root = unique("missing-tampered");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let hash = sha256_bytes(b"legacy");
        write_catalog(&paths, &root, &hash);
        park(&paths);
        adopt(&paths, "legacy", true).unwrap();
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        fs::remove_file(root.join("rw_data/legacy/bin")).unwrap();
        fs::write(receipt.files[0].backup.as_deref().unwrap(), b"tampered").unwrap();
        let err = crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap_err();
        assert!(format!("{err:#}").contains("modified"), "{err:#}");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_some());
    }

    #[test]
    fn adoption_snapshot_capacity_is_preflighted() {
        let root = unique("capacity");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let hash = sha256_bytes(b"legacy");
        write_catalog(&paths, &root, &hash);
        let big = root.join("rw_data/legacy/config/big");
        let file = fs::File::create(&big).unwrap();
        file.set_len(33 * 1024 * 1024).unwrap();
        park(&paths);
        let err = adopt(&paths, "legacy", true).unwrap_err();
        assert!(format!("{err:#}").contains("max_total_backup_bytes"), "{err:#}");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
    }

    #[test]
    fn adoption_approval_requires_a_fresh_parked_state() {
        let _env = ENV_LOCK.lock().unwrap();
        let root = unique("park");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let hash = sha256_bytes(b"legacy");
        write_catalog(&paths, &root, &hash);
        let err = adopt(&paths, "legacy", true).unwrap_err();
        assert!(format!("{err:#}").contains("not parked"), "{err:#}");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
        assert!(!paths.backups().join("legacy-app").exists());

        park(&paths);
        let lock = exclusive_lock(&paths.lock()).unwrap();
        let err = adopt(&paths, "legacy", true).unwrap_err();
        assert!(format!("{err:#}").contains("another SCOURGE"), "{err:#}");
        drop(lock);
    }

    #[test]
    fn active_service_is_stopped_and_verified() {
        let _env = ENV_LOCK.lock().unwrap();
        let root = unique("service");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let hash = sha256_bytes(b"legacy");
        let inventory = root.join("rw_data/legacy");
        fs::create_dir_all(inventory.join("config")).unwrap();
        fs::write(inventory.join("bin"), b"legacy").unwrap();
        fs::write(inventory.join("config/keep"), b"owner").unwrap();
        let catalog = serde_json::json!({
            "schema": 1,
            "packages": [{
                "legacy_id": "legacy",
                "package": "legacy-app",
                "version": "1.0.0",
                "inventory_path": "/rw_data/legacy",
                "managed": [{"path": "/rw_data/legacy/bin", "any_of": [hash]}],
                "owner_data": ["/rw_data/legacy/config"],
                "service": "legacy.service"
            }]
        });
        fs::write(
            paths.legacy_catalog_path(),
            serde_json::to_vec_pretty(&catalog).unwrap(),
        )
        .unwrap();
        let tools = root.join("tools");
        fs::create_dir_all(&tools).unwrap();
        let state = tools.join("active");
        fs::write(&state, b"1").unwrap();
        let script = tools.join("systemctl");
        let log = tools.join("systemctl.log");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$@\" >> {}\nstate={}\ncase \"$1\" in\n  is-active) [ -f \"$state\" ] && exit 0 || exit 1;;\n  stop) rm -f \"$state\"; exit 0;;\n  start) : > \"$state\"; exit 0;;\nesac\nexit 1\n",
                log.display(),
                state.display()
            ),
        )
        .unwrap();
        let mut perms = fs::metadata(&script).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
        fs::set_permissions(&script, perms).unwrap();
        std::env::set_var("SCOURGE_SYSTEMCTL", &script);
        std::env::remove_var("SCOURGE_NO_SYSTEMD");
        park(&paths);
        let dry = adopt(&paths, "legacy", false).unwrap();
        assert!(dry.service_active);
        assert!(state.exists());
        let done = adopt(&paths, "legacy", true).unwrap();
        assert!(done.service_stopped);
        crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap();
        let log = fs::read_to_string(tools.join("systemctl.log")).unwrap_or_default();
        assert!(log.contains("start legacy.service"), "{log}");
        std::env::remove_var("SCOURGE_SYSTEMCTL");
    }

    #[test]
    fn unknown_variant_and_unknown_file_stop_without_writes() {
        let _env = ENV_LOCK.lock().unwrap();
        let root = unique("stop");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let hash = sha256_bytes(b"legacy");
        write_catalog(&paths, &root, &hash);
        fs::write(root.join("rw_data/legacy/bin"), b"changed").unwrap();
        park(&paths);
        let err = adopt(&paths, "legacy", true).unwrap_err();
        assert!(format!("{err:#}").contains("unknown variant"), "{err:#}");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());

        fs::write(root.join("rw_data/legacy/bin"), b"legacy").unwrap();
        fs::write(root.join("rw_data/legacy/extra"), b"extra").unwrap();
        park(&paths);
        let err = adopt(&paths, "legacy", true).unwrap_err();
        assert!(format!("{err:#}").contains("unknown file"), "{err:#}");
    }
}
