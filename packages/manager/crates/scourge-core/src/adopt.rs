// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Exact legacy adoption: verify a catalogued inventory, snapshot it and
//! write a `legacy-adopted` receipt without changing managed bytes.

use crate::state::{FileRecord, Installed, Paths};
use crate::util::{
    atomic_write, copy_file_with_metadata, is_reserved_manager_path, is_reserved_unit, now_epoch,
    reject_symlink_destination, sha256_file, validate_destination,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AdoptionPending {
    package: String,
    legacy_id: String,
    snapshot: String,
    service: String,
    active: bool,
}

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

/// Adoption stops, enables and later restores the service its inventory owns.
/// A catalog that names a manager or recovery unit would hand a package the
/// daemon that authorises it, so the name is refused before any probe: the
/// basename is checked, because `systemctl` accepts a unit or a unit path.
fn reject_reserved_service(service: &str) -> Result<()> {
    if service.is_empty() {
        return Ok(());
    }
    let unit = service.rsplit('/').next().unwrap_or(service);
    if is_reserved_unit(unit) {
        bail!("legacy service {service} is a reserved manager unit; refusing adoption");
    }
    Ok(())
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

fn checked_host(paths: &Paths, path: &str) -> Result<PathBuf> {
    let host = paths.host(path)?;
    reject_symlink_destination(&host)?;
    Ok(host)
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
    // Adoption is a mutation: one guard for the whole operation, which also
    // refuses a pending transaction or an unfinished recovery. The dry run
    // touches nothing and takes no lock.
    let _guard = if approve {
        Some(crate::guard::MutationGuard::acquire(paths, "adopt")?)
    } else {
        None
    };
    let catalog = load_catalog(paths)?;
    let entry = catalog
        .packages
        .iter()
        .find(|package| package.legacy_id == legacy_id)
        .ok_or_else(|| anyhow::anyhow!("legacy id {legacy_id} is not in the catalog"))?;
    if Installed::load(paths, &entry.package)?.is_some() {
        bail!("package {} already has a receipt", entry.package);
    }
    // Before the dry run probes the unit and before an approved run stops it.
    reject_reserved_service(&entry.service)?;
    validate_destination(&entry.inventory_path)?;
    if is_reserved_manager_path(&entry.inventory_path) {
        bail!(
            "legacy inventory {} is manager territory; refusing adoption",
            entry.inventory_path
        );
    }
    let inventory = checked_host(paths, &entry.inventory_path)?;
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
        // Manager territory is never adoptable: a receipt that owns the
        // daemon's binary or unit could later "restore" it on removal.
        if is_reserved_manager_path(&file.path) {
            bail!(
                "managed file {} is manager territory; refusing adoption",
                file.path
            );
        }
        if file.any_of.is_empty() {
            bail!("managed file {} has no known hash", file.path);
        }
        let host = checked_host(paths, &file.path)?;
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
        if is_reserved_manager_path(path) {
            bail!("owner data {path} is manager territory; refusing adoption");
        }
    }
    for account in &entry.accounts {
        validate_destination(&account.path)?;
        let host = checked_host(paths, &account.path)?;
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
    let mut snapshot_inodes = 8u64;
    for file in &entry.managed {
        let host = checked_host(paths, &file.path)?;
        snapshot_bytes = snapshot_bytes.saturating_add(fs::metadata(&host)?.len());
        snapshot_inodes = snapshot_inodes.saturating_add(1);
    }
    for path in &entry.owner_data {
        let host = checked_host(paths, path)?;
        if host.is_dir() {
            let mut tree = Vec::new();
            list_tree(&host, &mut tree)?;
            for file in tree {
                snapshot_bytes = snapshot_bytes.saturating_add(fs::metadata(&file)?.len());
                snapshot_inodes = snapshot_inodes.saturating_add(1);
            }
        } else if host.is_file() {
            snapshot_bytes = snapshot_bytes.saturating_add(fs::metadata(&host)?.len());
            snapshot_inodes = snapshot_inodes.saturating_add(1);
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
    let (free, free_inodes) = crate::util::free_space(&backup_parent)?;
    if free < snapshot_bytes.saturating_add(limits.free_space_margin_bytes) {
        bail!(
            "not enough free space for the adoption snapshot: need {}, {} available",
            snapshot_bytes.saturating_add(limits.free_space_margin_bytes),
            free
        );
    }
    if free_inodes < snapshot_inodes {
        bail!(
            "not enough free inodes for the adoption snapshot: need {}, {} available",
            snapshot_inodes,
            free_inodes
        );
    }
    let txn = format!(
        "adopt-{}-{}",
        legacy_id,
        now_epoch()
    );
    let txn_dir = paths.transactions().join(&txn);
    let snapshot = paths.backups().join(&entry.package).join(&txn);
    fs::create_dir_all(&txn_dir)?;
    atomic_write(
        &txn_dir.join("adoption.json"),
        &serde_json::to_vec_pretty(&AdoptionPending {
            package: entry.package.clone(),
            legacy_id: entry.legacy_id.clone(),
            snapshot: snapshot.to_string_lossy().to_string(),
            service: entry.service.clone(),
            active,
        })?,
        0o600,
        0,
        0,
        None,
    )?;
    // Adoption has no plan document, so the record carries no plan hash; the
    // txn id and the boot id are what identify it. The ownership record is
    // written before the pending marker, as in every other transaction.
    crate::guard::mark_pending(paths, &txn_dir, &txn, "")?;
    let stopped = active;
    if active {
        stop_service(&entry.service)?;
    }
    // The owner's service is down and nothing is recorded yet: recovery must
    // either finish the adoption or bring the unit back.
    crate::failpoint::crash_at("adopt-stop");
    let result = (|| -> Result<Installed> {
        fs::create_dir_all(&snapshot)?;
        let mut files = Vec::new();
        for file in &entry.managed {
            let host = checked_host(paths, &file.path)?;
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
            let host = checked_host(paths, path)?;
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
            replaced_service_states: Vec::new(),
            // An adopted legacy inventory has no source pin: it was not
            // installed from a repository by this manager.
            source: None,
            legacy_service: if entry.service.is_empty() {
                None
            } else {
                Some(entry.service.clone())
            },
            legacy_service_active: active,
        };
        crate::util::fsync_tree(&snapshot)?;
        // The snapshot's own directory entries are new; without their parents
        // a power loss can leave the tree unreachable behind the receipt.
        crate::util::fsync_dir(snapshot.parent().unwrap_or(&snapshot))?;
        let backups = paths.backups();
        crate::util::fsync_dir(&backups)?;
        // The receipt write is the adoption commit point.
        crate::failpoint::crash_at("adopt-save");
        receipt.save(paths)?;
        crate::failpoint::crash_at("adopt-saved");
        let _ = atomic_write(&txn_dir.join("complete"), b"complete\n", 0o644, 0, 0, None);
        crate::guard::clear_pending(&txn_dir);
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
            prune_empty_package_backups(&snapshot);
            if stopped {
                // A restart that does not bring the unit back leaves the owner
                // without the service they had. Keep the pending record so
                // `Engine::recover` retries it, and report both failures.
                if let Err(restart) = restore_service(&entry.service) {
                    return Err(anyhow::anyhow!(
                        "{error:#}; legacy service {} was not restored: {restart:#}",
                        entry.service
                    ));
                }
            }
            crate::guard::clear_pending(&txn_dir);
            let _ = fs::remove_dir_all(&txn_dir);
            Err(error)
        }
    }
}

/// A rolled-back adoption leaves nothing behind: once its snapshot is gone the
/// package's backup directory has no restore point left either, and an empty
/// one is state the pre-adoption tree never had.
fn prune_empty_package_backups(snapshot: &Path) {
    let Some(parent) = snapshot.parent() else {
        return;
    };
    if fs::read_dir(parent)
        .map(|mut rest| rest.next().is_none())
        .unwrap_or(false)
    {
        let _ = fs::remove_dir(parent);
    }
}

/// Finish an adoption interrupted after its pending marker was written.
/// A saved receipt means adoption committed and its snapshot stays; anything
/// else restores the legacy service and removes the partial snapshot.
pub fn recover_pending(paths: &Paths, dir: &Path) -> Result<String> {
    let record_path = dir.join("adoption.json");
    let text = fs::read_to_string(&record_path)
        .with_context(|| format!("cannot read {}", record_path.display()))?;
    let record: AdoptionPending = serde_json::from_str(&text)
        .with_context(|| format!("malformed {}", record_path.display()))?;
    // A pending record can predate the service gate in `adopt`; recovery
    // restarts the recorded unit, so it applies the same reservation.
    reject_reserved_service(&record.service)?;
    let txn = dir
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "adoption".into());
    // The recorded snapshot is deleted on rollback. Accept only the exact
    // path this transaction created, so a corrupt record can never point the
    // delete at the backups root or another package's restore point.
    let snapshot = PathBuf::from(&record.snapshot);
    if !Paths::id_is_safe(&record.package)
        || snapshot != paths.backups().join(&record.package).join(&txn)
    {
        bail!(
            "pending adoption {txn}: {} is not this transaction's snapshot",
            snapshot.display()
        );
    }
    if let Some(receipt) = Installed::load(paths, &record.package)? {
        let matches = receipt.legacy_id == record.legacy_id
            && receipt.adoption_backup.as_deref() == Some(record.snapshot.as_str());
        if !matches {
            bail!(
                "pending adoption {} conflicts with an existing receipt for {}",
                txn,
                record.package
            );
        }
        atomic_write(&dir.join("complete"), b"complete\n", 0o644, 0, 0, None)?;
        crate::guard::clear_pending(dir);
        return Ok(format!("{txn}: adoption committed"));
    }
    if snapshot.is_dir() {
        fs::remove_dir_all(&snapshot)
            .with_context(|| format!("cannot remove {}", snapshot.display()))?;
        prune_empty_package_backups(&snapshot);
    }
    if record.active && !record.service.is_empty() {
        restore_service(&record.service)?;
    }
    atomic_write(&dir.join("rolled-back"), b"rolled-back\n", 0o644, 0, 0, None)?;
    crate::guard::clear_pending(dir);
    Ok(format!("{txn}: adoption rolled back"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::sha256_bytes;

    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        crate::test_env::lock()
    }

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
    fn failed_legacy_service_restart_keeps_the_pending_record() {
        use std::os::unix::fs::PermissionsExt;
        let _env = env_lock();
        let root = unique("restart-fail");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let hash = sha256_bytes(b"legacy");
        write_catalog(&paths, &root, &hash);
        // Give the catalog a legacy service so adoption stops and must
        // restore it.
        let mut catalog: serde_json::Value =
            serde_json::from_slice(&fs::read(paths.legacy_catalog_path()).unwrap()).unwrap();
        catalog["packages"][0]["service"] = serde_json::json!("legacy-daemon.service");
        fs::write(
            paths.legacy_catalog_path(),
            serde_json::to_vec_pretty(&catalog).unwrap(),
        )
        .unwrap();

        let active = root.join("legacy-active");
        let no_start = root.join("no-start");
        let script = root.join("restart-failing-systemctl");
        fs::write(&active, b"active\n").unwrap();
        fs::write(&no_start, b"fail\n").unwrap();
        fs::write(
            &script,
            format!(
                "#!/bin/sh\ncase \"$1\" in\n  is-active) [ -f \"{}\" ] && exit 0 || exit 1 ;;\n  stop) rm -f \"{}\"; exit 0 ;;\n  start) [ -f \"{}\" ] && exit 1; touch \"{}\"; exit 0 ;;\n  *) exit 0 ;;\nesac\n",
                active.display(),
                active.display(),
                no_start.display(),
                active.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("SCOURGE_SYSTEMCTL", &script);

        // Block the snapshot directory so adoption fails after the service was
        // stopped, which is the failure that must keep the record.
        fs::write(paths.backups().join("legacy-app"), b"not a directory").unwrap();
        park(&paths);
        let err = adopt(&paths, "legacy", true).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("was not restored"), "{text}");
        assert!(text.contains("did not become active"), "{text}");
        let txn = crate::transaction::pending_transaction(&paths)
            .unwrap()
            .expect("a failed restart must keep the pending record");
        assert!(Path::new(&txn).join("adoption.json").exists());
        assert!(Path::new(&txn).join("pending").exists());

        // Recovery retries the restart and only then clears the marker.
        fs::remove_file(&no_start).unwrap();
        let out = crate::transaction::Engine::for_test(&paths)
            .recover()
            .unwrap();
        assert!(out.iter().any(|line| line.contains("rolled back")), "{out:?}");
        assert!(active.is_file(), "recovery did not restart the legacy service");
        assert!(crate::transaction::pending_transaction(&paths).unwrap().is_none());
        std::env::remove_var("SCOURGE_SYSTEMCTL");
    }

    #[test]
    fn verifies_snapshots_and_writes_adopted_receipt() {
        let _env = env_lock();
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
        let _env = env_lock();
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
        let _env = env_lock();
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
        let _env = env_lock();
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
        let _env = env_lock();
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
        let held = crate::guard::MutationGuard::acquire(&paths, "test-holder").unwrap();
        let err = adopt(&paths, "legacy", true).unwrap_err();
        assert!(format!("{err:#}").contains("another SCOURGE"), "{err:#}");
        drop(held);
    }

    #[test]
    fn active_service_is_stopped_and_verified() {
        let _env = env_lock();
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
    fn pending_adoption_without_receipt_rolls_back_and_cleans_the_snapshot() {
        let _env = env_lock();
        let root = unique("pending-rollback");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let snapshot = paths.backups().join("legacy-app/adopt-legacy-1");
        fs::create_dir_all(&snapshot).unwrap();
        fs::write(snapshot.join("partial"), b"partial").unwrap();
        let txn = paths.transactions().join("adopt-legacy-1");
        fs::create_dir_all(&txn).unwrap();
        let record = AdoptionPending {
            package: "legacy-app".into(),
            legacy_id: "legacy".into(),
            snapshot: snapshot.to_string_lossy().to_string(),
            service: String::new(),
            active: false,
        };
        fs::write(
            txn.join("adoption.json"),
            serde_json::to_vec_pretty(&record).unwrap(),
        )
        .unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();

        let out = crate::transaction::Engine::for_test(&paths).recover().unwrap();
        assert_eq!(out.len(), 1);
        assert!(out[0].contains("rolled back"), "{out:?}");
        assert!(!snapshot.exists());
        assert!(!txn.join("pending").exists());
        assert!(txn.join("rolled-back").exists());
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
    }

    #[test]
    fn pending_adoption_with_receipt_is_completed_and_keeps_the_snapshot() {
        let _env = env_lock();
        let root = unique("pending-commit");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let hash = sha256_bytes(b"legacy");
        write_catalog(&paths, &root, &hash);
        park(&paths);
        let adopted = adopt(&paths, "legacy", true).unwrap();
        let snapshot = PathBuf::from(adopted.snapshot.unwrap());
        let txn_name = snapshot.file_name().unwrap().to_string_lossy().to_string();
        let txn = paths.transactions().join(&txn_name);
        fs::create_dir_all(&txn).unwrap();
        let _ = fs::remove_file(txn.join("complete"));
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        let record = AdoptionPending {
            package: receipt.id.clone(),
            legacy_id: receipt.legacy_id.clone(),
            snapshot: snapshot.to_string_lossy().to_string(),
            service: String::new(),
            active: false,
        };
        fs::write(
            txn.join("adoption.json"),
            serde_json::to_vec_pretty(&record).unwrap(),
        )
        .unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();

        let out = crate::transaction::Engine::for_test(&paths).recover().unwrap();
        assert_eq!(out.len(), 1);
        assert!(out[0].contains("committed"), "{out:?}");
        assert!(snapshot.is_dir());
        assert!(!txn.join("pending").exists());
        assert!(txn.join("complete").exists());
    }

    fn pending_adoption(paths: &Paths, txn: &str, record: &AdoptionPending) -> PathBuf {
        let dir = paths.transactions().join(txn);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("adoption.json"),
            serde_json::to_vec_pretty(record).unwrap(),
        )
        .unwrap();
        fs::write(dir.join("pending"), b"pending\n").unwrap();
        dir
    }

    #[test]
    fn pending_adoption_with_a_foreign_snapshot_is_rejected() {
        let _env = env_lock();
        let root = unique("pending-foreign");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let backups = paths.backups();
        fs::write(backups.join("keep"), b"keep").unwrap();
        let txn = pending_adoption(
            &paths,
            "adopt-legacy-9",
            &AdoptionPending {
                package: "legacy-app".into(),
                legacy_id: "legacy".into(),
                snapshot: backups.to_string_lossy().to_string(),
                service: String::new(),
                active: false,
            },
        );
        let err = crate::transaction::Engine::for_test(&paths)
            .recover()
            .unwrap_err();
        assert!(format!("{err:#}").contains("snapshot"), "{err:#}");
        assert!(
            backups.join("keep").exists(),
            "a foreign snapshot path must never delete the backups root"
        );
        assert!(txn.join("pending").exists());
    }

    #[test]
    fn pending_adoption_with_a_malformed_record_is_rejected() {
        let _env = env_lock();
        let root = unique("pending-malformed");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let txn = paths.transactions().join("adopt-legacy-8");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("adoption.json"), b"{ broken").unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        let err = crate::transaction::Engine::for_test(&paths)
            .recover()
            .unwrap_err();
        assert!(format!("{err:#}").contains("malformed"), "{err:#}");
        assert!(txn.join("pending").exists());
        assert!(!txn.join("rolled-back").exists());
    }

    #[test]
    fn unknown_variant_and_unknown_file_stop_without_writes() {
        let _env = env_lock();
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

    fn set_catalog_service(paths: &Paths, service: &str) {
        let mut catalog: serde_json::Value =
            serde_json::from_slice(&fs::read(paths.legacy_catalog_path()).unwrap()).unwrap();
        catalog["packages"][0]["service"] = serde_json::json!(service);
        fs::write(
            paths.legacy_catalog_path(),
            serde_json::to_vec_pretty(&catalog).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn a_catalog_naming_a_manager_unit_is_refused_before_any_probe() {
        let _env = env_lock();
        let root = unique("reserved-service");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let hash = sha256_bytes(b"legacy");
        write_catalog(&paths, &root, &hash);
        park(&paths);
        for service in [
            "scourged.service",
            "scourge-term.service",
            "scourge-manager-ctl.service",
            "scourge-recover.service",
        ] {
            set_catalog_service(&paths, service);
            // The dry run probes the unit; the check must fire before that.
            let err = adopt(&paths, "legacy", false).unwrap_err();
            let text = format!("{err:#}");
            assert!(text.contains("reserved manager unit"), "{service}: {text}");
            // An approved run would stop the unit; it is refused too, with no
            // receipt and no pending transaction written.
            let err = adopt(&paths, "legacy", true).unwrap_err();
            assert!(format!("{err:#}").contains("reserved manager unit"), "{service}");
            assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
            assert!(crate::transaction::pending_transaction(&paths)
                .unwrap()
                .is_none());
        }
        set_catalog_service(&paths, "legacy-daemon.service");
        let verified = adopt(&paths, "legacy", false).unwrap();
        assert_eq!(verified.status, "verified");
    }

    #[test]
    fn recovery_refuses_a_pending_record_that_names_a_manager_unit() {
        let _env = env_lock();
        let root = unique("reserved-recovery");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let txn = "adopt-reserved";
        let record = AdoptionPending {
            package: "legacy-app".into(),
            legacy_id: "legacy".into(),
            snapshot: paths
                .backups()
                .join("legacy-app")
                .join(txn)
                .to_string_lossy()
                .to_string(),
            service: "scourged.service".into(),
            active: true,
        };
        let dir = pending_adoption(&paths, txn, &record);
        let err = recover_pending(&paths, &dir).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("reserved manager unit"), "{text}");
        assert!(Path::new(&record.snapshot).starts_with(paths.backups()));
    }
}
