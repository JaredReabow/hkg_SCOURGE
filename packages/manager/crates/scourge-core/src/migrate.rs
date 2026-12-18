// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! A2 legacy migration: replace a catalogued legacy install with a managed
//! package in one journaled plan (docs/25 §4).
//!
//! `migrate` is deliberately separate from `apply`. An apply installs bytes
//! over a destination it can predict from the manifest; a migration also
//! stops the legacy writer, restores a host file the legacy installer patched
//! in place, deletes exactly the catalogued legacy files and records the
//! legacy receipt it replaced. Those effects are not expressible as a manifest
//! system change, because HomeScreen host files are platform-owned.
//!
//! The gate order is:
//!
//! 1. the owner's digest for the catalog bytes (`--catalog-sha256`),
//! 2. one complete catalogued set, verified byte for byte,
//! 3. refusal on any state that already records this migration,
//! 4. the host variant mapping (`host_variants[]`, never a search),
//! 5. quiesce, snapshot and capacity preflight before the first write,
//! 6. one journaled plan whose rollback inverts every mutation.
//!
//! Nothing here authenticates the catalog: `catalog.unsigned` is an H1 the
//! owner accepts separately, and the digest only proves the bytes are the ones
//! that were approved.

use crate::adopt::{self, LegacyCatalog, LegacyPackage, ServiceProbe};
use crate::gates::Gates;
use crate::manifest::Bundle;
use crate::state::{
    Config, FileRecord, HostQmlRecord, Installed, MigrationRecord, OwnerLinkRecord, Paths, Receipt,
    TRUST_MANAGER,
};
use crate::transaction::{pending_transaction, Engine, Expected, Mutation, Plan, ServicePriorState};
use crate::util::{
    atomic_write, copy_file_with_metadata, free_space, fsync_dir, fsync_tree, now_epoch,
    reject_symlink_destination, sha256_bytes, sha256_file,
};
use crate::warnings::{
    AcceptedWarning, Consent, MigrationFacts, PlanKind, PlanWarning, WarningFacts,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The migration snapshot format. Bumping it is a new on-disk contract; an
/// unknown version stops the restore path instead of guessing.
pub const SNAPSHOT_SCHEMA: u32 = 1;

/// The one HomeScreen host surface the legacy Battery installer patched in
/// place. It is a platform constant, not a catalog field: the adapter owns
/// HomeScreen integration, so a catalog cannot point the migration at another
/// host file and nothing is ever searched for.
pub const LEGACY_HOST_QML: &str =
    "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml";

/// Mutation descriptions the transaction uses to keep migration bookkeeping out
/// of the new package receipt. A receipt that recorded the restored host QML
/// would "restore" the legacy patch on removal, and one that recorded a retired
/// legacy file would recreate the legacy install.
pub const STEP_HOST_RESTORE: &str = "migrate: restore host variant";
pub const STEP_LEGACY_RETIRE: &str = "migrate: retire legacy file";
pub const STEP_MARKER: &str = "migrate: marker";

/// The platform-owned step name for the post-commit UI refresh.
pub const STEP_HOME_UI_REFRESH: &str = "home-ui-refresh";

/// A migration request as both surfaces build it. The CLI fills it from flags
/// and `POST /migrate` from its JSON body, so the plan and consent a client
/// sees are the same document.
#[derive(Debug, Clone, Default)]
pub struct MigrationRequest {
    pub legacy_id: String,
    pub bundle: String,
    /// Path to the owner's schema-2 catalog document.
    pub catalog: String,
    /// The owner's digest of those catalog bytes, lowercase hex.
    pub catalog_sha256: String,
    pub allow_unsigned: bool,
    /// Restore the host file from this exact path instead of the catalog's
    /// `restore_source`. Never searched.
    pub restore_source: Option<String>,
    /// Confirmation of the catalog's restore hash. A different value fails;
    /// it is not a re-pin.
    pub restore_sha256: Option<String>,
    pub approve: bool,
}

/// One host QML restore as the plan publishes it: the patched bytes that are
/// present now, the restored bytes that replace them, and where those bytes
/// come from.
///
/// `patched_size` is the file the snapshot copies, so it is what the capacity
/// preflight counts. `size` and `restore_sha256` are the catalog's pin for the
/// restore source: they describe the bytes written over the patched file, not
/// the bytes captured from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostQmlVariant {
    pub path: String,
    pub patched_sha256: String,
    pub patched_size: u64,
    pub restore_sha256: String,
    pub restore_source: String,
    pub size: u64,
    pub mode: u32,
}

/// One catalogued legacy file the plan retires. `mode` and `size` are part of
/// the consent so a catalog cannot quietly widen what is deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyFileFact {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub mode: u32,
}

/// Everything the consent covers about a migration. It is part of
/// [`Plan::canonical_bytes`], so the catalog digest, the selected set, the
/// restored host variant and the retired files are all inside `plan_sha256`
/// and `consent_fp`: a changed catalog or a different set is a different
/// fingerprint, never an inherited acceptance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanMigration {
    pub legacy_id: String,
    pub package: String,
    pub set_id: String,
    pub catalog_sha256: String,
    pub inventory_path: String,
    /// The legacy unit stopped, disabled and verified quiesced. Empty when the
    /// catalog declares no unit.
    pub service: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_probe: Option<ServiceProbe>,
    /// Closed port and absent process the quiesce verifies, flattened for the
    /// canonical plan so the probe is part of consent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_process: Option<String>,
    pub host_qml: Vec<HostQmlVariant>,
    /// Every file of the selected set. They are all snapshotted; `retired`
    /// names the subset the plan deletes.
    pub legacy_files: Vec<LegacyFileFact>,
    /// Legacy paths the plan removes. A legacy file the bundle installs at the
    /// same path is replaced by that write instead, and is only listed in
    /// `legacy_files`.
    pub retired: Vec<String>,
    pub owner_data: Vec<String>,
    pub owner_links: Vec<OwnerLinkRecord>,
    /// Receipt id the legacy receipt is stored under in `replaced_receipts`.
    pub legacy_receipt: String,
    /// True when this migration synthesises the legacy receipt because no
    /// adoption receipt exists yet.
    pub creates_legacy_receipt: bool,
    /// True when the catalog bytes are recorded but not authenticated.
    pub catalog_unsigned: bool,
}

/// The committed migration: the audit record the receipt carries, the legacy
/// receipt(s) it replaced and the synthetic receipt itself.
#[derive(Debug, Clone)]
pub struct MigrationCommit {
    pub record: MigrationRecord,
    pub replaced_receipts: Vec<Installed>,
    pub legacy_receipt: Installed,
    /// The live receipt file this commit retires, when there is one. A
    /// synthesised legacy receipt has no live file (its id is the catalog's
    /// legacy id); a retained adoption *is* the file the new package receipt
    /// replaces, so it is dropped by that write and must never be deleted
    /// afterwards — its id is the package id.
    pub retire_receipt: Option<String>,
}

/// One entry of `snapshot.json`. The snapshot is a restore point, so it carries
/// the hash it was verified against, not just a path.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SnapshotEntry {
    source: String,
    copy: String,
    sha256: String,
    size: u64,
    mode: u32,
}

/// The durable description of a migration snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SnapshotDocument {
    schema: u32,
    captured_at: u64,
    legacy_id: String,
    package: String,
    set_id: String,
    catalog_sha256: String,
    service: String,
    service_active: bool,
    #[serde(default)]
    service_enabled: Option<bool>,
    managed: Vec<SnapshotEntry>,
    host_qml: Vec<SnapshotEntry>,
    owner_data: Vec<String>,
    owner_links: Vec<OwnerLinkRecord>,
}

/// The dry-run document. The CLI (`--json`) and `POST /migrate` return the same
/// shape, so a client cannot see a different plan than the one it approves.
#[derive(Debug, Serialize)]
pub struct MigrationView<'a> {
    pub status: &'static str,
    pub legacy_id: &'a str,
    pub package: &'a str,
    pub set_id: &'a str,
    pub catalog_sha256: &'a str,
    pub plan_id: &'a str,
    pub plan_sha256: &'a str,
    pub consent_fp: &'a str,
    pub registry_rev: u64,
    pub trust: &'a str,
    pub warnings: &'a [PlanWarning],
    pub accept_required: Vec<String>,
    pub accepted_warnings: Vec<AcceptedWarning>,
    pub variant: Option<&'a HostQmlVariant>,
    pub legacy_service: &'a str,
    pub legacy_files: &'a [LegacyFileFact],
    pub owner_data: &'a [String],
    pub legacy_receipt: &'a str,
    pub creates_legacy_receipt: bool,
    pub system_steps: &'a [String],
}

/// The marker's contract path: a dotfile inside the package's own data
/// directory, next to the owner data it protects. The name is derived from the
/// package id, so a catalog or a receipt cannot redirect it.
pub fn marker_contract_path(package: &str) -> Result<String> {
    if !Paths::id_is_safe(package) || package.contains('/') || package == "." || package == ".." {
        bail!("package id {package:?} is not a safe path component");
    }
    Ok(format!("/rw_data/{package}/.scourge-{package}-package"))
}

/// The marker's host path for the check that refuses a second migration.
pub fn marker_path(paths: &Paths, package: &str) -> Result<PathBuf> {
    Ok(paths.host(&marker_contract_path(package)?)?)
}

/// The documented reason a package's marker exists, written as the marker body.
fn marker_body(migration: &PlanMigration) -> Vec<u8> {
    format!(
        "schema=1\npackage={}\nlegacy_id={}\nset_id={}\ncatalog_sha256={}\n",
        migration.package,
        migration.legacy_id,
        migration.set_id,
        migration.catalog_sha256
    )
    .into_bytes()
}

/// Read the catalog and prove it is the document the owner approved. A
/// mismatch stops here, before any path is read for a set match and before any
/// write.
fn read_catalog(request: &MigrationRequest) -> Result<Vec<u8>> {
    if request.catalog_sha256.len() != 64
        || !request
            .catalog_sha256
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        bail!(
            "--catalog-sha256 must be 64 lowercase hex characters (got {:?}); the digest is the \
             only thing that binds the approval to these bytes",
            request.catalog_sha256
        );
    }
    if request.catalog.is_empty() {
        bail!("--catalog names the schema-2 catalog document to migrate from");
    }
    let bytes = fs::read(&request.catalog)
        .with_context(|| format!("cannot read catalog {}", request.catalog))?;
    let got = sha256_bytes(&bytes);
    if got != request.catalog_sha256 {
        bail!(
            "catalog {} has sha256 {got}, not the approved {}; refusing to migrate from a \
             changed catalog",
            request.catalog,
            request.catalog_sha256
        );
    }
    Ok(bytes)
}

/// Pick the entry a `--legacy` value names. Exactly one entry may match.
fn select_package<'a>(catalog: &'a LegacyCatalog, legacy_id: &str) -> Result<&'a LegacyPackage> {
    let matches: Vec<&LegacyPackage> = catalog
        .packages
        .iter()
        .filter(|package| package.legacy_id == legacy_id)
        .collect();
    match matches.as_slice() {
        [package] => Ok(*package),
        [] => {
            let known: Vec<&str> = catalog
                .packages
                .iter()
                .map(|package| package.legacy_id.as_str())
                .collect();
            bail!(
                "legacy id {legacy_id} is not in the catalog (it declares: {})",
                known.join(", ")
            )
        }
        _ => bail!("legacy id {legacy_id} is declared more than once; refusing to guess"),
    }
}

/// True when this receipt is the A1 adoption of `legacy_id`. `adopt` writes the
/// package id as the receipt id and the catalogued legacy id in `legacy_id`, so
/// the pair — never the id alone — identifies an adoption: the id alone is the
/// managed package of the same name.
fn is_legacy_adoption(receipt: &Installed, legacy_id: &str) -> bool {
    receipt.provenance == "legacy-adopted" && receipt.legacy_id == legacy_id
}

/// The prior legacy receipt for this catalog entry, if the owner adopted it
/// first. It is retained in the migrated receipt, never left as a second live
/// package. It is found by provenance plus legacy id, because `adopt` stores it
/// under the package id.
fn prior_legacy_receipt(
    receipts: &[Installed],
    entry: &LegacyPackage,
) -> Result<Option<Installed>> {
    let prior: Vec<&Installed> = receipts
        .iter()
        .filter(|receipt| is_legacy_adoption(receipt, &entry.legacy_id))
        .collect();
    let Some(first) = prior.first() else {
        return Ok(None);
    };
    if prior.len() > 1 {
        let ids: Vec<&str> = prior.iter().map(|receipt| receipt.id.as_str()).collect();
        bail!(
            "receipts {} all describe legacy install {}; refusing to pick one",
            ids.join(", "),
            entry.legacy_id
        );
    }
    if first.id != entry.package {
        bail!(
            "receipt {} records an adoption of legacy install {}, but the catalog maps it to \
             package {}; refusing to migrate a different package id",
            first.id,
            entry.legacy_id,
            entry.package
        );
    }
    if !first.lineage.is_empty() && !entry.lineage.is_empty() && first.lineage != entry.lineage {
        bail!(
            "lineage conflict: receipt {} records {}, the catalog records {}",
            first.id,
            first.lineage,
            entry.lineage
        );
    }
    Ok(Some((*first).clone()))
}

/// Prove the adoption this migration retains is still restorable before
/// anything is written.
///
/// The retained receipt is carried into `replaced_receipts` byte for byte, and
/// removing that retained adoption later restores the legacy bytes from its
/// snapshot. A snapshot directory or file backup that is gone, outside the
/// snapshot or unreadable is therefore a hard stop: migrating would keep a
/// receipt whose restore point no longer exists. The checks mirror the
/// manifest-adopt path and `remove` (present directory, every file backup
/// inside it and readable), so plan time and commit time agree.
fn verify_adoption_intact(adopted: &Installed) -> Result<()> {
    verify_adoption_snapshot(adopted, "migrate")
}

/// The shared check above, named for the operation that is about to rely on the
/// snapshot. The ordered inverse verifies the retained receipt with it too: a
/// migration that reuses an A1 adoption keeps the adoption's own snapshot,
/// which is a different directory from the migration snapshot, so equality is
/// never the test — the restore point has to be present and complete.
pub(crate) fn verify_adoption_snapshot(adopted: &Installed, action: &str) -> Result<()> {
    let snapshot = adopted
        .adoption_backup
        .as_deref()
        .filter(|path| Path::new(path).is_dir())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "adoption snapshot for {} is missing; refusing to {action} an adoption whose \
                 restore point is gone",
                adopted.id
            )
        })?;
    let snapshot = Path::new(snapshot);
    for file in &adopted.files {
        let backup = file.backup.as_deref().ok_or_else(|| {
            anyhow::anyhow!(
                "adoption backup for {} is missing; refusing to {action} an incomplete adoption \
                 snapshot",
                file.destination
            )
        })?;
        let backup = Path::new(backup);
        if !backup.is_file() {
            bail!(
                "adoption snapshot for {} is missing: {}; refusing to {action}",
                file.destination,
                backup.display()
            );
        }
        resolve_inside_snapshot(
            snapshot,
            backup,
            &format!("the adoption backup for {}", file.destination),
        )?;
        if fs::File::open(backup).is_err() {
            bail!(
                "adoption snapshot for {} is unreadable: {}; refusing to {action}",
                file.destination,
                backup.display()
            );
        }
    }
    Ok(())
}

/// Refuse every state that already records this migration. The checks are
/// ordered so a receipt conflict is reported before any file is verified.
///
/// A receipt under the target package's id is a conflict only when it is not
/// this legacy install's adoption: an A1-adopted receipt *is* the documented
/// starting point of a migration, so it is reused instead of refused.
fn refuse_existing(
    paths: &Paths,
    receipts: &[Installed],
    package: &str,
    entry: &LegacyPackage,
    bundle: &Bundle,
) -> Result<()> {
    if let Some(existing) = receipts.iter().find(|receipt| receipt.id == package) {
        if !is_legacy_adoption(existing, &entry.legacy_id) {
            bail!(
                "package {package} already has a receipt ({} {}); a migration replaces an \
                 unmanaged legacy install, not an installed package",
                existing.version,
                existing.provenance
            );
        }
    }
    // A live package whose id is the catalog's legacy id would be deleted as
    // the synthetic legacy receipt's own id: the migration would remove a
    // package the owner never named.
    if let Some(existing) = receipts
        .iter()
        .find(|receipt| receipt.id == entry.legacy_id && receipt.id != package)
    {
        bail!(
            "package {} is installed under the catalog's legacy id {} ({} {}); a migration \
             records the legacy receipt under that id, so it would delete the installed package",
            existing.id,
            entry.legacy_id,
            existing.version,
            existing.provenance
        );
    }
    for receipt in receipts {
        if let Some(migration) = &receipt.migration {
            if migration.id == package || migration.legacy_id == entry.legacy_id {
                bail!(
                    "{} already records a migration of legacy install {} to {}; refusing to \
                     migrate it twice",
                    receipt.id,
                    migration.legacy_id,
                    migration.id
                );
            }
        }
    }
    if bundle
        .manifest
        .relations
        .replaces
        .iter()
        .any(|replace| replace.id() == entry.legacy_id)
    {
        bail!(
            "package {} declares `replaces` {}; a legacy install is migrated, never replaced by \
             an identity edge",
            bundle.manifest.id,
            entry.legacy_id
        );
    }
    if let Some(active) = pending_transaction(paths)? {
        bail!(
            "transaction {active} is pending; run `scourge-pkg recover` before a migration"
        );
    }
    let marker = marker_path(paths, package)?;
    if marker.exists() || fs::symlink_metadata(&marker).is_ok() {
        bail!(
            "migration marker {} exists; this package was already migrated once",
            marker.display()
        );
    }
    Ok(())
}

/// Resolve the host restore variant from the catalog. One patched hash maps to
/// exactly one restore variant; an unknown hash, a missing source, a source
/// that is not the declared file, a wrong `--restore-sha256` or an ambiguous
/// mapping all stop. The manager never searches for the restore bytes.
fn resolve_host_variant(
    paths: &Paths,
    entry: &LegacyPackage,
    request: &MigrationRequest,
    max_bytes: u64,
) -> Result<(HostQmlVariant, Option<Vec<u8>>)> {
    let host = paths.host(LEGACY_HOST_QML)?;
    let meta = fs::symlink_metadata(&host).with_context(|| {
        format!("host QML {LEGACY_HOST_QML} is missing; the legacy installer patched it in place")
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        bail!("host QML {LEGACY_HOST_QML} is a symlink or not a regular file");
    }
    let patched = sha256_file(&host)?;
    // The snapshot copies these bytes, so they are bounded here as well as
    // counted by the preflight: a host file the payload gate would reject is
    // never captured.
    if meta.len() > max_bytes {
        bail!(
            "host QML {LEGACY_HOST_QML} is {} bytes, above the payload gate limit {max_bytes}",
            meta.len()
        );
    }
    let matches: Vec<&adopt::HostVariant> = entry
        .host_variants
        .iter()
        .filter(|variant| variant.patched_sha256 == patched)
        .collect();
    let variant = match matches.as_slice() {
        [variant] => *variant,
        [] => bail!(
            "host QML {LEGACY_HOST_QML} has sha256 {patched}, which no host_variants[] entry \
             maps; the catalog does not describe this patched variant"
        ),
        _ => bail!(
            "host QML {LEGACY_HOST_QML} has sha256 {patched}, which {} host_variants[] entries \
             map; the mapping is ambiguous",
            matches.len()
        ),
    };
    if let Some(declared) = &request.restore_sha256 {
        if declared != &variant.restore_sha256 {
            bail!(
                "--restore-sha256 {declared} does not match the catalog's restore hash {} for \
                 patched {patched}; it confirms the variant, it does not re-pin it",
                variant.restore_sha256
            );
        }
    }
    let source = match &request.restore_source {
        Some(source) => source.clone(),
        None => variant.restore_source.clone(),
    };
    adopt::validate_restore_source(&source, &entry.inventory_path, "host restore_source")?;
    let resolved = HostQmlVariant {
        path: LEGACY_HOST_QML.to_string(),
        patched_sha256: patched.clone(),
        patched_size: meta.len(),
        restore_sha256: variant.restore_sha256.clone(),
        restore_source: source.clone(),
        size: variant.size,
        mode: variant.mode,
    };
    if patched == variant.restore_sha256 {
        // The host file already carries the restore bytes: an earlier attempt
        // rolled back after the restore, or the owner restored it by hand.
        return Ok((resolved, None));
    }
    let source_host = adopt::host_path(paths, &source);
    let source_meta = fs::symlink_metadata(&source_host).with_context(|| {
        format!(
            "restore source {source} is missing; name the exact file with --restore-source (the \
             manager never searches for it)"
        )
    })?;
    if source_meta.file_type().is_symlink() || !source_meta.is_file() {
        bail!(
            "restore source {source} is a symlink or not a regular file; name the exact restore \
             file, not a directory"
        );
    }
    // The variant describes the host file it restores: the restored bytes are
    // written with the declared mode, and the file they replace must already
    // be that same mode. An owner copy on /media only donates bytes.
    if (meta.mode() & 0o7777) != variant.mode {
        bail!(
            "host QML {LEGACY_HOST_QML} has mode {:o}, the catalog maps {:o}; refusing to restore \
             over a file that is not the declared variant",
            meta.mode() & 0o7777,
            variant.mode
        );
    }
    let blob = fs::read(&source_host)
        .with_context(|| format!("cannot read restore source {source}"))?;
    if blob.len() as u64 != variant.size {
        bail!(
            "restore source {source} is {} bytes, the catalog pins {}; refusing a partial restore",
            blob.len(),
            variant.size
        );
    }
    if blob.len() as u64 > max_bytes {
        bail!(
            "restore source {source} is {} bytes, above the payload gate limit {max_bytes}",
            blob.len()
        );
    }
    let got = sha256_bytes(&blob);
    if got != variant.restore_sha256 {
        bail!(
            "restore source {source} has sha256 {got}, the catalog pins {}; refusing to restore \
             unverified bytes",
            variant.restore_sha256
        );
    }
    Ok((resolved, Some(blob)))
}

/// Build the migration plan: verify the catalog digest, select one complete
/// set, refuse recorded state, resolve the host variant, then extend the
/// ordinary package plan with the migration mutations and warnings.
pub fn plan(paths: &Paths, gates: &Gates, request: &MigrationRequest) -> Result<Plan> {
    if request.legacy_id.is_empty() {
        bail!("--legacy names the catalogued legacy install to migrate");
    }
    let catalog_bytes = read_catalog(request)?;
    let catalog = LegacyCatalog::parse(&catalog_bytes)
        .with_context(|| format!("invalid catalog {}", request.catalog))?;
    let entry = select_package(&catalog, &request.legacy_id)?;
    // The same unit gate as adoption, before any state-directory creation,
    // any inventory probe and any quiesce: the migration stops and disables
    // this unit, so a catalog that names a manager or recovery unit would hand
    // a package the daemon that authorises it.
    adopt::validate_service_unit(&entry.service)?;
    adopt::reject_reserved_service(&entry.service)?;
    // The digest and the catalog are verified before the first state-directory
    // creation, so a changed catalog cannot leave anything behind.
    paths.ensure_dirs()?;

    let bundle = Bundle::open(Path::new(&request.bundle))?;
    if bundle.manifest.id != entry.package {
        bail!(
            "bundle {} installs package {}, but the catalog maps legacy {} to {}; refusing to \
             migrate to a different package",
            request.bundle,
            bundle.manifest.id,
            entry.legacy_id,
            entry.package
        );
    }
    let receipts = Installed::all(paths)?;
    refuse_existing(paths, &receipts, &entry.package, entry, &bundle)?;
    let prior = prior_legacy_receipt(&receipts, entry)?;
    // An adoption this migration retains must still have every byte its
    // restore point names, or the plan is refused before any write.
    if let Some(adopted) = &prior {
        verify_adoption_intact(adopted)?;
    }

    // Same inventory/territory gate as adoption, then exactly one complete set.
    adopt::check_inventory(paths, entry)?;
    let set = adopt::select_set(paths, entry)?;
    let owner_links = adopt::verify_owner_links(paths, set)?;

    let trust_dir = paths.trust();
    let key_id = bundle.verify_signature(&trust_dir, request.allow_unsigned)?;
    let trust = if key_id == "unsigned" {
        "unsigned".to_string()
    } else {
        format!("signed:{key_id}")
    };
    let (variant, restore_bytes) = resolve_host_variant(
        paths,
        entry,
        request,
        gates.limits.max_payload_file_bytes,
    )?;

    // The adopted receipt is not an installed package this bundle upgrades: it
    // is the legacy install the migration replaces, and it is retained in
    // `replaced_receipts`. The planner reads every receipt itself, so the
    // adoption's id is excluded as well as left out of `installed`: treated as
    // an upgrade it would compare the manifest against the legacy file
    // inventory and reject the package's own lineage.
    let unmanaged: Vec<&str> = prior.iter().map(|receipt| receipt.id.as_str()).collect();
    let mut plan = crate::transaction::build_plan_ignoring(
        &bundle,
        gates,
        paths,
        None,
        &trust,
        None,
        &unmanaged,
    )?;

    // The A2 inverse restores only this migration's own legacy adoption. A
    // plan that also replaces another installed package would create an
    // installation `remove` cannot invert (remove_migrated refuses it after
    // the fact), so refuse the forward operation before any write.
    let extra: Vec<&str> = plan
        .replaces
        .iter()
        .filter(|id| id.as_str() != request.legacy_id)
        .map(String::as_str)
        .collect();
    if !extra.is_empty() {
        bail!(
            "migration-additional-replaces: this migration would also replace {}; \
             restoring an additional replaced package is not implemented, so the \
             migration is refused before any write",
            extra.join(", ")
        );
    }

    let mut legacy_files: Vec<LegacyFileFact> = Vec::new();
    for file in set.files.iter().chain(set.external_files.iter()) {
        legacy_files.push(LegacyFileFact {
            path: file.path.clone(),
            sha256: file.sha256.clone(),
            size: file.size,
            mode: file.mode,
        });
    }

    let mut mutations: Vec<Mutation> = plan.mutations.clone();
    let installed: std::collections::HashSet<String> = plan
        .mutations
        .iter()
        .map(|mutation| mutation.destination.clone())
        .collect();
    let mut owner_data = set.owner_data.clone();
    owner_data.sort();
    owner_data.dedup();
    let mut host_qml = Vec::new();
    if let Some(bytes) = restore_bytes {
        let host = paths.host(LEGACY_HOST_QML)?;
        let meta = fs::metadata(&host)?;
        mutations.push(Mutation {
            destination: variant.path.clone(),
            expected: Expected::Sha256 {
                value: variant.patched_sha256.clone(),
            },
            result_sha256: Some(variant.restore_sha256.clone()),
            contents: Some(bytes),
            mode: variant.mode,
            uid: meta.uid(),
            gid: meta.gid(),
            preserve_xattrs: true,
            xattr_source: None,
            description: STEP_HOST_RESTORE.into(),
            remove: false,
        });
        host_qml.push(variant.clone());
    }

    let marker = marker_contract_path(&entry.package)?;
    let mut retired: Vec<String> = Vec::new();
    let mut migration = PlanMigration {
        legacy_id: entry.legacy_id.clone(),
        package: entry.package.clone(),
        set_id: set.set_id.clone(),
        catalog_sha256: request.catalog_sha256.clone(),
        inventory_path: entry.inventory_path.clone(),
        service: entry.service.clone(),
        service_probe: entry.service_probe.clone(),
        probe_port: entry.service_probe.as_ref().and_then(|probe| probe.port),
        probe_process: entry
            .service_probe
            .as_ref()
            .and_then(|probe| probe.process.clone()),
        host_qml: host_qml.clone(),
        legacy_files: legacy_files.clone(),
        retired: Vec::new(),
        owner_data: owner_data.clone(),
        owner_links: owner_links.clone(),
        // A retained adoption keeps its own receipt id, which is the package
        // id `adopt` wrote; a synthesised one is stored under the legacy id.
        legacy_receipt: prior
            .as_ref()
            .map(|receipt| receipt.id.clone())
            .unwrap_or_else(|| entry.legacy_id.clone()),
        creates_legacy_receipt: prior.is_none(),
        catalog_unsigned: true,
    };

    // A path the incoming bundle's vendor-copy writes belongs to that system
    // change, not to the legacy install. The legacy bytes are still
    // snapshotted (the inverse restores them), but a retire mutation would
    // delete the vendor copy the package just installed.
    let vendor_copy = vendor_copy_destinations(&bundle.manifest);
    for file in &legacy_files {
        if vendor_copy.iter().any(|destination| destination == &file.path) {
            plan.notes.push(format!(
                "legacy {} is the incoming bundle's vendor-copy destination; \
                 the vendor copy owns the path, so it is snapshotted but not retired",
                file.path
            ));
            continue;
        }
        if installed.contains(&file.path) {
            // The bundle installs this path too (the legacy unit and the new
            // unit share a name). The package write retires the legacy bytes:
            // its transaction backup is the restore point, so a separate
            // delete would only fight the write.
            plan.notes.push(format!(
                "legacy {} is replaced by the package file at the same path",
                file.path
            ));
            continue;
        }
        mutations.push(Mutation {
            destination: file.path.clone(),
            expected: Expected::Sha256 {
                value: file.sha256.clone(),
            },
            result_sha256: None,
            contents: None,
            mode: 0,
            uid: 0,
            gid: 0,
            preserve_xattrs: false,
            xattr_source: None,
            description: format!("{STEP_LEGACY_RETIRE} {}", file.path),
            remove: true,
        });
        retired.push(file.path.clone());
    }
    migration.retired = retired.clone();
    let marker_bytes = marker_body(&migration);
    mutations.push(Mutation {
        destination: marker.clone(),
        expected: Expected::Absent,
        result_sha256: Some(sha256_bytes(&marker_bytes)),
        contents: Some(marker_bytes),
        mode: 0o600,
        uid: 0,
        gid: 0,
        preserve_xattrs: false,
        xattr_source: None,
        description: STEP_MARKER.into(),
        remove: false,
    });

    // A duplicate destination would make the journal ambiguous: the manager
    // would not know whether to restore or delete it. The manifest planner
    // already refuses duplicates inside its own mutations; the migration
    // additions are checked against the whole set.
    let mut destinations = std::collections::HashSet::new();
    for mutation in &mutations {
        if !destinations.insert(mutation.destination.clone()) {
            bail!(
                "the migration plan names {} twice; the catalog and the bundle disagree about who \
                 owns it",
                mutation.destination
            );
        }
    }
    plan.mutations = mutations;

    // Retire the legacy writer before the new unit starts. The legacy and the
    // new unit may share a name (the Battery pattern): `prepare_services` stops
    // and disables it, the plan replaces the unit file, and `activate_services`
    // enables and starts the new one. The captured prior state restores it in
    // both directions if the plan fails.
    if !entry.service.is_empty() && !plan.retire_services.contains(&entry.service) {
        plan.retire_services.push(entry.service.clone());
    }
    if !plan
        .system_steps
        .iter()
        .any(|step| step == STEP_HOME_UI_REFRESH)
    {
        // The tile, page and restored host QML only load after the running
        // AppHomeScreen drops its QML cache. A missing helper is a Soft
        // warning recorded by the commit, never a success claim.
        plan.system_steps.push(STEP_HOME_UI_REFRESH.into());
    }
    plan.notes.push(format!(
        "migration of legacy install {} (set {}) from catalog sha256 {}",
        entry.legacy_id, set.set_id, request.catalog_sha256
    ));

    // Recompute the classifier with the migration facts so the stable
    // migration codes are the ones the owner accepts. The inputs are the ones
    // the manifest planner used (manifest, receipts, trust, package mode) with
    // the replaced adoption excluded, so this is the same plan with its
    // migration families added.
    let mode = Config::load(paths)?.package_mode;
    let installed_state: Vec<Installed> = receipts
        .iter()
        .filter(|receipt| !unmanaged.contains(&receipt.id.as_str()))
        .cloned()
        .collect();
    let mut facts = WarningFacts::from_context(&bundle.manifest, &installed_state, &trust, &mode);
    facts.plan_kind = PlanKind::Migrate;
    facts.migration = Some(MigrationFacts {
        legacy_id: entry.legacy_id.clone(),
        host_qml: host_qml.iter().map(|variant| variant.path.clone()).collect(),
        legacy_service: entry.service.clone(),
        legacy_files: retired.clone(),
        owner_data: owner_data.clone(),
        vendor_copy: vendor_copy_destinations(&bundle.manifest),
        catalog_unsigned: true,
    });
    plan.warnings = crate::warnings::build(&facts);
    plan.migration = Some(migration);
    plan.reseal(paths)?;
    Ok(plan)
}

/// The `vendor-copy` destinations the manifest declares, for the migration
/// warning family. They come from the manifest system changes, not from the
/// mutation descriptions, so the warning names exactly what the package asks
/// for.
fn vendor_copy_destinations(manifest: &crate::manifest::Manifest) -> Vec<String> {
    manifest
        .system_changes
        .iter()
        .filter_map(|change| match change {
            crate::manifest::SystemChange::VendorCopy { destination, .. } => {
                Some(destination.clone())
            }
            _ => None,
        })
        .collect()
}

/// Measure what the snapshot copies, in bytes and inodes.
///
/// The host entry counts the patched file the snapshot captures, not the
/// restore variant written over it: those are different bytes and the restore
/// size is not what lands in `backups/`.
fn snapshot_need(paths: &Paths, migration: &PlanMigration) -> Result<adopt::CapacityNeed> {
    let mut need = adopt::CapacityNeed::default();
    for file in &migration.legacy_files {
        need.add(file.size, 1);
    }
    for variant in &migration.host_qml {
        need.add(variant.patched_size, 1);
    }
    for path in &migration.owner_data {
        let host = paths.host(path)?;
        if host.exists() || fs::symlink_metadata(&host).is_ok() {
            adopt::measure(&host, &mut need)?;
        }
    }
    Ok(need)
}

/// Free bytes and inodes for the snapshot, the reserve and the log headroom.
/// There is no override: a plan that cannot fit stops with the shortfall.
fn preflight(paths: &Paths, gates: &Gates, plan: &Plan) -> Result<()> {
    let migration = plan
        .migration
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("not a migration plan"))?;
    let need = snapshot_need(paths, migration)?;
    let log_headroom = Config::load(paths)?.log_total_max_bytes;
    let available = free_space(&paths.backups())?;
    adopt::check_capacity(need, &gates.limits, log_headroom, available, "the migration snapshot")
}

/// Run the migration: one guard, a fresh plan under the lock, the consent the
/// owner gave, then the transaction. A changed catalog, set or live state
/// re-plans to a different fingerprint and the consent validation reports a
/// stale plan before the first write.
pub fn apply(
    paths: &Paths,
    gates: &Gates,
    request: &MigrationRequest,
    consent: &Consent,
) -> Result<Receipt> {
    if !request.approve {
        bail!("refusing to migrate without --approve");
    }
    let guard = crate::guard::MutationGuard::acquire(paths, "migrate")?;
    let plan = plan(paths, gates, request)?;
    // The typed `StalePlan` error is returned unchanged: the HTTP surface maps
    // it to `409 stale_plan`, and re-wrapping it in a fresh `anyhow` error
    // would lose the downcast.
    plan.validate_consent(consent, paths)?;
    preflight(paths, gates, &plan)?;
    Engine::with_guard(paths, &guard).apply_consented(&plan, consent)
}

/// The dry-run document for one plan.
pub fn view(plan: &Plan) -> Result<MigrationView<'_>> {
    let migration = plan
        .migration
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("not a migration plan"))?;
    Ok(MigrationView {
        status: "planned",
        legacy_id: &migration.legacy_id,
        package: &migration.package,
        set_id: &migration.set_id,
        catalog_sha256: &migration.catalog_sha256,
        plan_id: &plan.plan_id,
        plan_sha256: &plan.plan_sha256,
        consent_fp: &plan.consent_fp,
        registry_rev: plan.registry_rev,
        trust: &plan.trust_decision,
        warnings: &plan.warnings,
        accept_required: crate::warnings::acceptance_values(&plan.warnings),
        accepted_warnings: crate::warnings::accepted_warning_pairs(&plan.warnings),
        variant: migration.host_qml.first(),
        legacy_service: &migration.service,
        legacy_files: &migration.legacy_files,
        owner_data: &migration.owner_data,
        legacy_receipt: &migration.legacy_receipt,
        creates_legacy_receipt: migration.creates_legacy_receipt,
        system_steps: &plan.system_steps,
    })
}

/// Verify the legacy writer actually stopped: the unit is inactive, the
/// declared port is closed and the declared process is gone. Stop and quiesce
/// are one path, so a failure here rolls the plan back and restores the
/// captured active/enabled state.
pub fn verify_quiesced(migration: &PlanMigration) -> Result<()> {
    if !migration.service.is_empty() && adopt::service_active(&migration.service)? {
        bail!(
            "legacy service {} is still active after stop",
            migration.service
        );
    }
    if let Some(port) = migration.probe_port {
        if adopt::port_is_open(port) {
            bail!(
                "declared legacy port {port} still accepts connections; the prior daemon is not \
                 quiesced"
            );
        }
    }
    if let Some(process) = &migration.probe_process {
        if let Some(pid) = adopt::find_process(process)? {
            bail!(
                "declared legacy process {process} is still running (pid {pid}); the prior daemon \
                 is not quiesced"
            );
        }
    }
    Ok(())
}

/// Snapshot the pre-migration state and build the legacy receipt. It runs
/// after the quiesce and before the first mutation, so the snapshot is the
/// pre-state and its hashes are re-verified against the plan.
pub fn prepare_commit(
    paths: &Paths,
    plan: &Plan,
    txn: &str,
    prior: Option<&ServicePriorState>,
) -> Result<MigrationCommit> {
    let migration = plan
        .migration
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("not a migration plan"))?;
    // The live receipt of this package id can only be the legacy adoption the
    // plan decided to reuse: a genuine managed receipt was refused at plan
    // time. Re-read it here and fail closed if it disagrees with the plan, so
    // the retained receipt and the approved `creates_legacy_receipt` are the
    // same fact.
    let live = Installed::load(paths, &migration.package)?;
    if migration.creates_legacy_receipt {
        // A managed receipt planted between the plan and this commit is not
        // the adoption the plan approved: writing the migration would replace
        // it without restoring what it owns.
        if let Some(receipt) = &live {
            if !is_legacy_adoption(receipt, &migration.legacy_id) {
                bail!(
                    "a managed receipt for package {} ({receipt_version} {receipt_provenance}) \
                     appeared after the plan was approved; re-plan before migrating so the \
                     installed package is not replaced",
                    migration.package,
                    receipt_version = receipt.version,
                    receipt_provenance = receipt.provenance
                );
            }
        }
    }
    let adopted = live
        .filter(|receipt| is_legacy_adoption(receipt, &migration.legacy_id));
    match (migration.creates_legacy_receipt, adopted.is_some()) {
        (true, true) => bail!(
            "package {} was adopted after the plan was approved; re-plan before migrating so \
             the adoption is retained instead of synthesised",
            migration.package
        ),
        (false, false) => bail!(
            "the adoption receipt for package {} disappeared after the plan was approved; \
             re-plan before migrating",
            migration.package
        ),
        _ => {}
    }
    // Re-verify the retained adoption here: the plan-time check and the
    // commit must agree, and the snapshot is the only copy of the bytes the
    // retained receipt restores.
    if let Some(receipt) = &adopted {
        verify_adoption_intact(receipt)?;
    }
    let snapshot = paths.backup_txn_dir(&plan.id, txn)?.join("migration");
    fs::create_dir_all(&snapshot)?;
    let mut managed = Vec::new();
    let mut files = Vec::new();
    for (index, file) in migration.legacy_files.iter().enumerate() {
        let host = paths.host(&file.path)?;
        reject_symlink_destination(&host)?;
        let meta = fs::symlink_metadata(&host)
            .with_context(|| format!("legacy file {} is missing", file.path))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            bail!("legacy file {} is not a regular file", file.path);
        }
        let copy = snapshot
            .join("files")
            .join(format!("{index:03}-{}", snapshot_name(&file.path)));
        copy_file_with_metadata(&host, &copy)?;
        let got = sha256_file(&copy)?;
        if got != file.sha256 {
            bail!(
                "legacy file {} changed after the plan was approved (want {}, got {got}); \
                 refusing to snapshot bytes the owner did not approve",
                file.path,
                file.sha256
            );
        }
        files.push(FileRecord {
            destination: file.path.clone(),
            sha256: got.clone(),
            operation: "adopt".into(),
            prior_sha256: Some(file.sha256.clone()),
            backup: Some(copy.to_string_lossy().to_string()),
        });
        managed.push(SnapshotEntry {
            source: file.path.clone(),
            copy: copy.to_string_lossy().to_string(),
            sha256: got,
            size: file.size,
            mode: file.mode,
        });
    }
    let mut host_qml = Vec::new();
    for (index, variant) in migration.host_qml.iter().enumerate() {
        let host = paths.host(&variant.path)?;
        let copy = snapshot
            .join("host")
            .join(format!("{index:03}-{}", snapshot_name(&variant.path)));
        copy_file_with_metadata(&host, &copy)?;
        let got = sha256_file(&copy)?;
        if got != variant.patched_sha256 {
            bail!(
                "host QML {} changed after the plan was approved (want {}, got {got})",
                variant.path,
                variant.patched_sha256
            );
        }
        // The entry describes the copy that was made: the patched bytes the
        // preflight counted and the payload gate bounded. The restore pin for
        // the bytes written over them stays in the plan and the record.
        let size = fs::metadata(&copy)?.len();
        if size != variant.patched_size {
            bail!(
                "host QML {} is {size} bytes, the approved plan counted {}; refusing to cap a \
                 snapshot the capacity preflight did not measure",
                variant.path,
                variant.patched_size
            );
        }
        host_qml.push(SnapshotEntry {
            source: variant.path.clone(),
            copy: copy.to_string_lossy().to_string(),
            sha256: got,
            size,
            mode: variant.mode,
        });
    }
    for path in &migration.owner_data {
        let host = paths.host(path)?;
        if host.exists() || fs::symlink_metadata(&host).is_ok() {
            adopt::snapshot_owner(&host, &snapshot, path)?;
        }
    }
    let active = prior.and_then(|state| state.active).unwrap_or(false);
    let enabled = prior.and_then(|state| state.enabled);
    let document = SnapshotDocument {
        schema: SNAPSHOT_SCHEMA,
        captured_at: now_epoch(),
        legacy_id: migration.legacy_id.clone(),
        package: migration.package.clone(),
        set_id: migration.set_id.clone(),
        catalog_sha256: migration.catalog_sha256.clone(),
        service: migration.service.clone(),
        service_active: active,
        service_enabled: enabled,
        managed,
        host_qml,
        owner_data: migration.owner_data.clone(),
        owner_links: migration.owner_links.clone(),
    };
    atomic_write(
        &snapshot.join("snapshot.json"),
        &serde_json::to_vec_pretty(&document)?,
        0o600,
        0,
        0,
        None,
    )?;
    fsync_tree(&snapshot)?;
    if let Some(parent) = snapshot.parent() {
        fsync_dir(parent)?;
    }

    // A prior adoption is retained byte for byte: its snapshot, file records
    // and captured service state are the restore point the owner already
    // approved, and rewriting them would replace that snapshot with this
    // transaction's copy. Only a direct migration synthesises a receipt.
    let (legacy_receipt, retire_receipt) = match adopted {
        Some(receipt) => (receipt, None),
        None => {
            let receipt = Installed {
                id: migration.legacy_receipt.clone(),
                version: migration.set_id.clone(),
                display_name: format!("{} (legacy installer)", migration.package),
                manifest_sha256: String::new(),
                provenance: "legacy-adopted".into(),
                trust: TRUST_MANAGER.into(),
                protected: false,
                removable: true,
                requires_reboot: false,
                installed_at: now_epoch(),
                files,
                operations: Vec::new(),
                services: Vec::new(),
                service_specs: Vec::new(),
                data: migration.owner_data.clone(),
                micom: Vec::new(),
                lineage: String::new(),
                class: "app".into(),
                scope: "system".into(),
                provides: Vec::new(),
                requires: Vec::new(),
                conflicts: Vec::new(),
                replaces: Vec::new(),
                ui_tiles: Vec::new(),
                ui_contributions: Vec::new(),
                legacy_id: migration.legacy_id.clone(),
                adoption_backup: Some(snapshot.to_string_lossy().to_string()),
                replaced_receipts: Vec::new(),
                replaced_service_states: Vec::new(),
                owner_links: migration.owner_links.clone(),
                legacy_service: if migration.service.is_empty() {
                    None
                } else {
                    Some(migration.service.clone())
                },
                legacy_service_active: active,
                legacy_service_enabled: enabled,
                source: None,
                migration: None,
            };
            // The synthesised receipt is stored under the legacy id and has no
            // live file of its own; the retained adoption is the live file
            // this transaction replaces, so there is nothing to drop. A
            // catalog whose legacy id equals the package id would name the
            // receipt this commit just wrote, so it is never retired either.
            let retire = (receipt.id != migration.package).then(|| receipt.id.clone());
            (receipt, retire)
        }
    };
    let record = MigrationRecord {
        id: migration.package.clone(),
        legacy_id: migration.legacy_id.clone(),
        set_id: migration.set_id.clone(),
        catalog_sha256: migration.catalog_sha256.clone(),
        snapshot: snapshot.to_string_lossy().to_string(),
        host_qml: migration
            .host_qml
            .iter()
            .map(|variant| HostQmlRecord {
                path: variant.path.clone(),
                patched_sha256: variant.patched_sha256.clone(),
                restore_sha256: variant.restore_sha256.clone(),
                restore_source: variant.restore_source.clone(),
            })
            .collect(),
        // The inverse re-verifies the same quiesce facts after it stops the new
        // unit, so the receipt carries the declared probe instead of relying on
        // a catalog that may no longer be on the device.
        service_probe: migration.service_probe.clone(),
    };
    Ok(MigrationCommit {
        record,
        replaced_receipts: vec![legacy_receipt.clone()],
        legacy_receipt,
        retire_receipt,
    })
}

/// A snapshot file name that cannot escape the snapshot directory and cannot
/// collide for two paths with the same basename.
fn snapshot_name(path: &str) -> String {
    path.trim_start_matches('/')
        .replace('/', "_")
        .replace("..", "_")
}

/// Drop a snapshot for a migration that rolled back. The legacy state is back
/// in place, so the restore point is dead scratch; recovery removes it the
/// same way for a crashed transaction.
pub fn discard_snapshot(paths: &Paths, package: &str, txn: &str) {
    if let Ok(dir) = paths.backup_txn_dir(package, txn) {
        let _ = fs::remove_dir_all(dir.join("migration"));
    }
}

/// One file a completed migration snapshotted, as the ordered inverse restores
/// it: where it belongs, the copy that holds the pre-migration bytes, and the
/// metadata that copy carries.
///
/// `uid`/`gid` come from the copy, not from a catalog: `copy_file_with_metadata`
/// preserved them, so the receipt is the only source needed for an exact
/// restore. `mode` is the snapshotted mode, verified against the copy so a
/// tampered snapshot cannot silently change a unit's mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotRestore {
    pub path: String,
    pub copy: String,
    pub sha256: String,
    pub size: u64,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
}

/// The verified contents of one migration snapshot.
#[derive(Debug, Clone)]
pub struct MigrationSnapshot {
    /// SHA-256 of `snapshot.json` itself: the value the inverse's dry run
    /// prints and its consent fingerprint covers, so a rewritten snapshot is a
    /// stale plan rather than an inherited acceptance.
    pub document_sha256: String,
    pub package: String,
    pub legacy_id: String,
    pub set_id: String,
    /// The legacy unit the snapshot describes, and its captured state.
    pub service: String,
    pub service_active: bool,
    pub service_enabled: Option<bool>,
    /// The legacy files, including the legacy unit's own file.
    pub managed: Vec<SnapshotRestore>,
    /// The patched host QML the migration replaced.
    pub host_qml: Vec<SnapshotRestore>,
    pub owner_data: Vec<String>,
    pub owner_links: Vec<OwnerLinkRecord>,
}

impl MigrationSnapshot {
    /// The one snapshot entry that restores the legacy unit.
    ///
    /// The exact `/etc/systemd/system/<service>` path wins. If it is absent,
    /// a basename match is accepted only when it is unique: a catalog that
    /// also ships an inventory file with the same name must not let the restore
    /// pick one silently, because the unit has to be written before
    /// `daemon-reload`.
    pub fn unit_file(&self, service: &str) -> Option<&SnapshotRestore> {
        if service.is_empty() {
            return None;
        }
        let exact = format!("/etc/systemd/system/{service}");
        if let Some(entry) = self.managed.iter().find(|entry| entry.path == exact) {
            return Some(entry);
        }
        let mut matches = self.managed.iter().filter(|entry| {
            Path::new(&entry.path).file_name().and_then(|name| name.to_str()) == Some(service)
        });
        let first = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        Some(first)
    }
}

/// Prove `path` really is below `root`, after resolving every component.
///
/// `Path::starts_with` is lexical: `<root>/files/../../outside` starts with
/// `<root>` and is not inside it. A restore point therefore rejects an explicit
/// `..` component, canonicalizes both sides and requires the resolved path to
/// stay under the resolved root, so a symlinked directory cannot smuggle a copy
/// out either. A path that cannot be resolved fails closed.
fn resolve_inside_snapshot(root: &Path, path: &Path, what: &str) -> Result<PathBuf> {
    if path
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(crate::transaction::stale_plan(format!(
            "{what} names {} with a `..` component, which is outside the snapshot {}; refusing to \
             restore it",
            path.display(),
            root.display()
        )));
    }
    let resolved_root = fs::canonicalize(root).map_err(|error| {
        crate::transaction::stale_plan(format!(
            "the snapshot {} cannot be resolved ({error}); refusing to restore {what}",
            root.display()
        ))
    })?;
    let resolved = fs::canonicalize(path).map_err(|error| {
        crate::transaction::stale_plan(format!(
            "{what} names {}, which cannot be resolved ({error}); refusing to restore it",
            path.display()
        ))
    })?;
    if !resolved.starts_with(&resolved_root) {
        return Err(crate::transaction::stale_plan(format!(
            "{what} names {}, which is outside the snapshot {}; refusing to restore it",
            path.display(),
            root.display()
        )));
    }
    Ok(resolved)
}

fn snapshot_restore(
    snapshot: &Path,
    entry: &SnapshotEntry,
    label: &str,
) -> Result<SnapshotRestore> {
    let copy = PathBuf::from(&entry.copy);
    let meta = match fs::symlink_metadata(&copy) {
        Ok(meta) => meta,
        Err(error) => {
            return Err(crate::transaction::stale_plan(format!(
                "migration snapshot for {label} {} is missing ({}): {error}",
                entry.source,
                copy.display()
            )))
        }
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(crate::transaction::stale_plan(format!(
            "migration snapshot for {label} {} is not a regular file: {}",
            entry.source,
            copy.display()
        )));
    }
    // Containment is proven on the resolved path, not on the lexical prefix.
    resolve_inside_snapshot(
        snapshot,
        &copy,
        &format!("the migration snapshot copy of {label} {}", entry.source),
    )?;
    if meta.len() != entry.size {
        return Err(crate::transaction::stale_plan(format!(
            "migration snapshot for {label} {} is {} bytes, the record says {}; the snapshot was \
             rewritten",
            entry.source,
            meta.len(),
            entry.size
        )));
    }
    if meta.mode() & 0o7777 != entry.mode {
        return Err(crate::transaction::stale_plan(format!(
            "migration snapshot for {label} {} has mode {:o}, the record says {:o}; refusing to \
             restore metadata the owner did not approve",
            entry.source,
            meta.mode() & 0o7777,
            entry.mode
        )));
    }
    let got = sha256_file(&copy)?;
    if got != entry.sha256 {
        return Err(crate::transaction::stale_plan(format!(
            "migration snapshot for {label} {} was modified (want {}, got {got}); refusing to \
             restore unverified bytes",
            entry.source,
            entry.sha256
        )));
    }
    Ok(SnapshotRestore {
        path: entry.source.clone(),
        copy: copy.to_string_lossy().to_string(),
        sha256: got,
        size: meta.len(),
        mode: entry.mode,
        uid: meta.uid(),
        gid: meta.gid(),
    })
}

/// Read and verify one migration snapshot before anything is written.
///
/// The document must describe the package and legacy install the receipt names,
/// and every copy must be inside the snapshot directory, readable, and still
/// the size, mode and hash the document recorded. A snapshot that fails any of
/// these is not a restore point, so the inverse stops instead of restoring
/// unverified bytes.
pub fn verify_snapshot(record: &MigrationRecord) -> Result<MigrationSnapshot> {
    if record.snapshot.is_empty() {
        bail!(
            "the migration record for {} names no snapshot; refusing to remove without the \
             restore point",
            record.id
        );
    }
    let snapshot = PathBuf::from(&record.snapshot);
    let meta = fs::symlink_metadata(&snapshot).with_context(|| {
        format!(
            "migration snapshot {} is missing; refusing to remove {}",
            snapshot.display(),
            record.id
        )
    })?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        bail!(
            "migration snapshot {} is not a directory; refusing to remove {}",
            snapshot.display(),
            record.id
        );
    }
    let document_path = snapshot.join("snapshot.json");
    let bytes = fs::read(&document_path)
        .with_context(|| format!("cannot read {}", document_path.display()))?;
    let document: SnapshotDocument = serde_json::from_slice(&bytes)
        .with_context(|| format!("invalid snapshot document {}", document_path.display()))?;
    if document.schema != SNAPSHOT_SCHEMA {
        bail!(
            "migration snapshot {} has schema {}, this manager build understands {}",
            document_path.display(),
            document.schema,
            SNAPSHOT_SCHEMA
        );
    }
    if document.package != record.id || document.legacy_id != record.legacy_id {
        return Err(crate::transaction::stale_plan(format!(
            "migration snapshot {} describes {} -> {}, the receipt says {} -> {}; refusing to \
             restore a different migration",
            document_path.display(),
            document.legacy_id,
            document.package,
            record.legacy_id,
            record.id
        )));
    }
    if document.set_id != record.set_id {
        return Err(crate::transaction::stale_plan(format!(
            "migration snapshot {} records set {}, the receipt says {}",
            document_path.display(),
            document.set_id,
            record.set_id
        )));
    }
    let mut managed = Vec::new();
    for entry in &document.managed {
        managed.push(snapshot_restore(&snapshot, entry, "legacy file")?);
    }
    let mut host_qml = Vec::new();
    for entry in &document.host_qml {
        host_qml.push(snapshot_restore(&snapshot, entry, "host QML")?);
    }
    // The record's host variants and the snapshot's patched copies are two
    // descriptions of the same restore; a disagreement is a rewritten record.
    for variant in &record.host_qml {
        let entry = host_qml
            .iter()
            .find(|entry| entry.path == variant.path)
            .ok_or_else(|| {
                crate::transaction::stale_plan(format!(
                    "the migration record names host QML {}, the snapshot has no copy of it",
                    variant.path
                ))
            })?;
        if entry.sha256 != variant.patched_sha256 {
            return Err(crate::transaction::stale_plan(format!(
                "the migration record pins host QML {} at {}, the snapshot holds {}",
                variant.path,
                variant.patched_sha256,
                entry.sha256
            )));
        }
    }
    // The reverse direction too: a snapshot entry the record never described
    // would be restored without the owner having approved it.
    for entry in &host_qml {
        if !record.host_qml.iter().any(|variant| variant.path == entry.path) {
            return Err(crate::transaction::stale_plan(format!(
                "the migration snapshot holds host QML {}, the record describes no such restore",
                entry.path
            )));
        }
    }
    Ok(MigrationSnapshot {
        document_sha256: sha256_bytes(&bytes),
        package: document.package,
        legacy_id: document.legacy_id,
        set_id: document.set_id,
        service: document.service,
        service_active: document.service_active,
        service_enabled: document.service_enabled,
        managed,
        host_qml,
        owner_data: document.owner_data,
        owner_links: document.owner_links,
    })
}

#[cfg(test)]
mod tests {
    fn restore(path: &str) -> SnapshotRestore {
        SnapshotRestore {
            path: path.into(),
            copy: "files/000".into(),
            sha256: "a".repeat(64),
            size: 1,
            mode: 0o644,
            uid: 0,
            gid: 0,
        }
    }

    fn snapshot(managed: Vec<SnapshotRestore>) -> MigrationSnapshot {
        MigrationSnapshot {
            document_sha256: "d".repeat(64),
            package: "battery".into(),
            legacy_id: "battery.legacy".into(),
            set_id: "s2".into(),
            service: "battery-daemon.service".into(),
            service_active: true,
            service_enabled: Some(true),
            managed,
            owner_data: Vec::new(),
            owner_links: Vec::new(),
            host_qml: Vec::new(),
        }
    }

    /// The unit must be the exact `/etc/systemd/system/<service>` entry. A
    /// catalog that also ships an inventory file with the same basename must
    /// not let the restore pick one silently, because the unit is written
    /// before `daemon-reload`.
    #[test]
    fn the_unit_restore_is_unambiguous() {
        let exact = snapshot(vec![
            restore("/rw_data/battery/battery-daemon.service"),
            restore("/etc/systemd/system/battery-daemon.service"),
        ]);
        assert_eq!(
            exact
                .unit_file("battery-daemon.service")
                .unwrap()
                .path,
            "/etc/systemd/system/battery-daemon.service"
        );

        let ambiguous = snapshot(vec![
            restore("/rw_data/a/battery-daemon.service"),
            restore("/rw_data/b/cattery-daemon.service".replace("cattery", "battery").as_str()),
        ]);
        assert!(
            ambiguous.unit_file("battery-daemon.service").is_none(),
            "two basename matches must not pick one"
        );

        let single = snapshot(vec![restore("/rw_data/a/battery-daemon.service")]);
        assert_eq!(
            single
                .unit_file("battery-daemon.service")
                .unwrap()
                .path,
            "/rw_data/a/battery-daemon.service"
        );
    }


    use super::apply as migrate_apply;
    use super::plan as migrate_plan;
    use super::*;
    use crate::gates::{Gates, Limits, SmackGate};
    use crate::state::Paths;
    use crate::util::sha256_bytes;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;

    const LEGACY_ID: &str = "battery.legacy";
    const PACKAGE: &str = "battery";
    const UNIT: &str = "battery-daemon.service";
    const LEGACY_DAEMON: &str = "/rw_data/battery/battery_daemon";
    const LEGACY_UNIT: &str = "/etc/systemd/system/battery-daemon.service";
    const LEGACY_DATA: &str = "/rw_data/battery";
    const RESTORE_SOURCE: &str = "/rw_data/battery/backup/latest/Advanced.qml";
    const PACKAGE_DAEMON: &str = "/app/share/scourge/packages/battery/bin/battery_daemon";
    const TILE_QML_PATH: &str =
        "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/Tile.qml";
    const PAGE_QML_PATH: &str =
        "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/battery/Page.qml";
    const ICON_PATH: &str =
        "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/assets/battery_icon_n.png";
    /// A loopback port nothing listens on in a test process. The quiesce probe
    /// reads it; the open-port case binds it explicitly.
    const PROBE_PORT: u16 = 46_999;

    const PATCHED_QML: &[u8] = b"patched-advanced-qml\n";
    const RESTORED_QML: &[u8] = b"restored-advanced-qml\n";
    const LEGACY_DAEMON_BYTES: &[u8] = b"legacy-daemon";
    const LEGACY_UNIT_BYTES: &[u8] = b"[Service]\nExecStart=/rw_data/battery/battery_daemon\n";
    const NEW_UNIT_BYTES: &[u8] =
        b"[Service]\nExecStart=/app/share/scourge/packages/battery/bin/battery_daemon\n";
    const NEW_DAEMON_BYTES: &[u8] = b"managed-daemon";
    const TILE_QML: &[u8] = b"import QtQuick 2.0\nItem { signal activated() }\n";
    const PAGE_QML: &[u8] = b"import QtQuick 2.0\nItem { property bool requested: false }\n";
    const ICON_PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

    /// Scratch root that removes itself: these tests copy whole trees.
    struct TempRoot {
        path: PathBuf,
    }

    impl std::ops::Deref for TempRoot {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn unique(prefix: &str) -> TempRoot {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "scourge-migrate-{prefix}-{}-{}-{}",
            std::process::id(),
            now_epoch(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        TempRoot { path }
    }

    fn write_file(root: &Path, path: &str, data: &[u8], mode: u32) -> PathBuf {
        let host = root.join(path.trim_start_matches('/'));
        fs::create_dir_all(host.parent().unwrap()).unwrap();
        fs::write(&host, data).unwrap();
        fs::set_permissions(&host, fs::Permissions::from_mode(mode)).unwrap();
        host
    }

    fn copy_tree(source: &Path, destination: &Path) {
        fs::create_dir_all(destination).unwrap();
        for entry in fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let target = destination.join(entry.file_name());
            if entry.path().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), &target).unwrap();
            }
        }
    }

    /// Rewrite a bundle manifest in place. The fixture builds one bundle per
    /// test, so the edit is scoped to that test.
    fn rewrite_manifest(bundle: &Path, mutate: impl FnOnce(&mut serde_json::Value)) {
        let path = bundle.join("manifest.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        mutate(&mut manifest);
        fs::write(&path, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
    }

    fn gates() -> Gates {
        Gates {
            schema: 1,
            firmware: "TEST".into(),
            generated_by: "test".into(),
            binary_order: Vec::new(),
            binaries: Vec::new(),
            smack_permissive: SmackGate {
                script: "/etc/smack_setup.sh".into(),
                flag: "/etc/smack_permissive".into(),
                flag_text: "flag\n".into(),
                stock_sha256: None,
                provisioned: true,
                replacements: Vec::new(),
            },
            limits: Limits {
                max_payload_file_bytes: 64 * 1024,
                max_total_backup_bytes: 4 * 1024 * 1024,
                free_space_margin_bytes: 0,
            },
        }
    }

    /// A receipt with the minimum shape, for tests that only need "a receipt
    /// exists" state.
    fn bare_receipt(id: &str) -> Installed {
        Installed {
            id: id.into(),
            version: "0.0.1".into(),
            display_name: id.into(),
            manifest_sha256: String::new(),
            provenance: "manager".into(),
            trust: TRUST_MANAGER.into(),
            protected: false,
            removable: true,
            requires_reboot: false,
            installed_at: 1,
            files: Vec::new(),
            operations: Vec::new(),
            services: Vec::new(),
            service_specs: Vec::new(),
            data: Vec::new(),
            micom: Vec::new(),
            lineage: String::new(),
            class: String::new(),
            scope: String::new(),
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
            migration: None,
            source: None,
        }
    }

    /// Restores the process-wide seams on drop, so one test's fake
    /// `systemctl` or `/proc` root never reaches the next one.
    struct Seams {
        _env: crate::test_env::Env,
    }

    impl Drop for Seams {
        fn drop(&mut self) {
            std::env::remove_var(crate::homeui::PROC_ROOT_ENV);
            std::env::remove_var(crate::homeui::HELPER_ENV);
        }
    }

    /// Everything a test needs, plus the seams that keep the host out of it.
    struct Fixture {
        root: TempRoot,
        /// Fake `systemctl`, its log and per-unit state. Kept outside the fs
        /// root so a "no writes" assertion sees only machine state.
        seams: TempRoot,
        homeui_proc: PathBuf,
        paths: Paths,
        catalog: PathBuf,
        catalog_sha256: String,
        bundle: PathBuf,
        host: PathBuf,
        restore: PathBuf,
        legacy_daemon: PathBuf,
        unit: PathBuf,
    }

    /// A removal engine with the fixture's fake systemd, so the S3b removal
    /// pre-flight can see the migrated package's units as inactive.
    fn removal_engine<'a>(paths: &'a Paths) -> Engine<'a> {
        let mut engine = Engine::new(paths);
        engine.no_systemd = false;
        engine.remove_confirm = std::time::Duration::from_millis(300);
        engine
    }

    impl Fixture {
        fn new(prefix: &str) -> Fixture {
            let root = unique(prefix);
            let seams = unique(&format!("{prefix}-seams"));
            let homeui_proc = seams.join("proc");
            fs::create_dir_all(&homeui_proc).unwrap();
            let paths = Paths::for_test(&root);
            paths.ensure_dirs().unwrap();
            // Parked: every mutation is server-side Park-gated.
            fs::create_dir_all(root.join("run")).unwrap();
            fs::write(
                crate::vehicle::vehicle_path(&paths),
                br#"{"gear":"P","known":true,"age_ms":0}"#,
            )
            .unwrap();

            let legacy_daemon = write_file(&root, LEGACY_DAEMON, LEGACY_DAEMON_BYTES, 0o755);
            let unit = write_file(&root, LEGACY_UNIT, LEGACY_UNIT_BYTES, 0o644);
            let host = write_file(&root, LEGACY_HOST_QML, PATCHED_QML, 0o644);
            let restore = write_file(&root, RESTORE_SOURCE, RESTORED_QML, 0o644);
            write_file(
                &root,
                "/rw_data/battery/state/owner.json",
                b"{\"owner\":true}\n",
                0o644,
            );

            let catalog = root.join("legacy_catalog.json");
            let bytes = serde_json::to_vec_pretty(&catalog_document(&host, &restore)).unwrap();
            fs::write(&catalog, &bytes).unwrap();

            let bundle = bundle_dir(&root);
            Fixture {
                root,
                seams,
                homeui_proc,
                paths,
                catalog,
                catalog_sha256: sha256_bytes(&bytes),
                bundle,
                host,
                restore,
                legacy_daemon,
                unit,
            }
        }

        fn request(&self) -> MigrationRequest {
            MigrationRequest {
                legacy_id: LEGACY_ID.into(),
                bundle: self.bundle.to_string_lossy().to_string(),
                catalog: self.catalog.to_string_lossy().to_string(),
                catalog_sha256: self.catalog_sha256.clone(),
                allow_unsigned: true,
                restore_source: None,
                restore_sha256: None,
                approve: false,
            }
        }

        /// The same request with the owner's approval, for the apply paths.
        fn approved(&self) -> MigrationRequest {
            MigrationRequest {
                approve: true,
                ..self.request()
            }
        }

        fn host_paths(&self, path: &str) -> PathBuf {
            self.root.join(path.trim_start_matches('/'))
        }

        fn catalog_document(&self) -> serde_json::Value {
            serde_json::from_slice(&fs::read(&self.catalog).unwrap()).unwrap()
        }

        fn write_catalog(&mut self, document: &serde_json::Value) {
            let bytes = serde_json::to_vec_pretty(document).unwrap();
            fs::write(&self.catalog, &bytes).unwrap();
            self.catalog_sha256 = sha256_bytes(&bytes);
        }

        fn restore_catalog(&mut self) {
            let document = catalog_document(&self.host, &self.restore);
            self.write_catalog(&document);
        }

        fn rewrite_catalog(&mut self, mutate: impl FnOnce(&mut serde_json::Value)) {
            let mut document = self.catalog_document();
            mutate(&mut document);
            self.write_catalog(&document);
        }

        fn marker(&self) -> PathBuf {
            marker_path(&self.paths, PACKAGE).unwrap()
        }

        /// Fake `systemctl` plus the seams, installed for one test. Every
        /// service action is logged and the per-unit state is a file, so the
        /// captured/restored active+enabled state is observable.
        fn install_seams(&self) -> Seams {
            let env = crate::test_env::Env::with_systemctl(&self.fake_systemctl());
            std::env::remove_var(crate::homeui::HELPER_ENV);
            std::env::set_var(crate::homeui::PROC_ROOT_ENV, &self.homeui_proc);
            Seams { _env: env }
        }

        fn fake_systemctl(&self) -> PathBuf {
            let state = self.seams.join("units");
            fs::create_dir_all(&state).unwrap();
            let log = self.seams.join("systemctl.log");
            let script = self.seams.join("fake-systemctl");
            fs::write(
                &script,
                format!(
                    "#!/bin/sh\n\
                     echo \"$@\" >> \"{log}\"\n\
                     cmd=$1\n\
                     shift\n\
                     unit=\"\"\n\
                     quiet=0\n\
                     for a in \"$@\"; do\n\
                       case \"$a\" in --quiet) quiet=1 ;; --*) ;; *) unit=\"$a\" ;; esac\n\
                     done\n\
                     if [ \"$cmd\" = \"--no-block\" ]; then cmd=$1; fi\n\
                     active=\"{state}/$unit.active\"\n\
                     enabled=\"{state}/$unit.enabled\"\n\
                     case \"$cmd\" in\n\
                       is-active)\n\
                         if [ -f \"$active\" ]; then\n\
                           [ \"$quiet\" = 1 ] || echo active\n\
                           exit 0\n\
                         else\n\
                           [ \"$quiet\" = 1 ] || echo inactive\n\
                           exit 1\n\
                         fi ;;\n\
                       is-enabled) if [ -f \"$enabled\" ]; then exit 0; else exit 1; fi ;;\n\
                       stop) rm -f \"$active\" ;;\n\
                       start) touch \"$active\" ;;\n\
                       enable) touch \"$enabled\" ;;\n\
                       disable) rm -f \"$enabled\" ;;\n\
                       restart) if [ -f \"{state}/restart-fails\" ]; then rm -f \"$active\"; exit 1; fi; touch \"$active\" ;;\n\
                       *) ;;\n\
                     esac\n\
                     exit 0\n",
                    log = log.display(),
                    state = state.display()
                ),
            )
            .unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            script
        }

        /// The legacy unit is running and enabled before the migration, which
        /// is the state a rollback has to put back.
        fn legacy_unit_running(&self) {
            let state = self.seams.join("units");
            fs::create_dir_all(&state).unwrap();
            fs::write(state.join(format!("{UNIT}.active")), b"").unwrap();
            fs::write(state.join(format!("{UNIT}.enabled")), b"").unwrap();
        }

        fn set_restart_fails(&self) {
            fs::write(self.seams.join("units/restart-fails"), b"").unwrap();
        }

        /// Stop through the fake, as the owner would through `/service` before
        /// a removal that now refuses a running declared unit.
        fn stop_unit(&self, unit: &str) {
            let status = std::process::Command::new(self.fake_systemctl())
                .args(["stop", unit])
                .status()
                .expect("fake systemctl");
            assert!(status.success(), "fake stop {unit} failed");
        }

        fn systemctl_log(&self) -> String {
            fs::read_to_string(self.seams.join("systemctl.log")).unwrap_or_default()
        }

        fn unit_active(&self) -> bool {
            self.seams
                .join("units")
                .join(format!("{UNIT}.active"))
                .exists()
        }

        fn unit_enabled(&self) -> bool {
            self.seams
                .join("units")
                .join(format!("{UNIT}.enabled"))
                .exists()
        }

        /// Every path and content hash under the fs root, sorted.
        fn tree(&self) -> Vec<String> {
            fn walk(root: &Path, current: &Path, out: &mut Vec<String>) {
                let Ok(entries) = fs::read_dir(current) else {
                    return;
                };
                let mut paths: Vec<PathBuf> =
                    entries.flatten().map(|entry| entry.path()).collect();
                paths.sort();
                for path in paths {
                    let Ok(meta) = fs::symlink_metadata(&path) else {
                        continue;
                    };
                    let rel = path
                        .strip_prefix(root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .to_string();
                    if meta.is_dir() {
                        out.push(format!("{rel}/"));
                        walk(root, &path, out);
                    } else if meta.file_type().is_symlink() {
                        out.push(format!("{rel}@{}", fs::read_link(&path).unwrap().display()));
                    } else {
                        out.push(format!(
                            "{rel}:{}:{:o}",
                            sha256_file(&path).unwrap(),
                            meta.mode() & 0o7777
                        ));
                    }
                }
            }
            let mut out = Vec::new();
            walk(&self.root, &self.root, &mut out);
            out
        }

        /// The machine state a migration may touch. The manager's own state
        /// tree is excluded: a refused plan may legitimately journal a failed
        /// attempt there, and this assertion is about the target device.
        fn machine_tree(&self) -> Vec<String> {
            self.tree()
                .into_iter()
                .filter(|line| !line.starts_with("rw_data/scourge/"))
                .collect()
        }

        fn plan_dry(&self) -> Plan {
            migrate_plan(&self.paths, &gates(), &self.request()).expect("the fixture plans")
        }

        fn consent(plan: &Plan) -> Consent {
            let mut consent = crate::warnings::consent_for(
                &plan.warnings,
                &crate::warnings::acceptance_values(&plan.warnings),
                true,
            )
            .unwrap();
            consent.plan_id = plan.plan_id.clone();
            consent.consent_fp = plan.consent_fp.clone();
            consent
        }

        fn apply(&self, plan: &Plan) -> Result<Receipt> {
            migrate_apply(&self.paths, &gates(), &self.approved(), &Self::consent(plan))
        }
    }

    /// A schema-2 catalog whose one captured set is the legacy Battery install.
    fn catalog_document(host: &Path, restore: &Path) -> serde_json::Value {
        json!({
            "schema": 2,
            "packages": [{
                "legacy_id": LEGACY_ID,
                "package": PACKAGE,
                "lineage": "scourge.legacy.battery",
                "display_name": "Battery (legacy installer)",
                "inventory_path": LEGACY_DATA,
                "service": UNIT,
                "service_probe": {"port": PROBE_PORT},
                "sets": [{
                    "set_id": "s2-b16a",
                    "set_source": format!("owner-asset:{}", "a".repeat(64)),
                    "capture_status": "captured",
                    "files": [{
                        "path": LEGACY_DAEMON,
                        "sha256": sha256_bytes(LEGACY_DAEMON_BYTES),
                        "size": LEGACY_DAEMON_BYTES.len(),
                        "mode": 0o755,
                    }],
                    "external_files": [{
                        "path": LEGACY_UNIT,
                        "sha256": sha256_bytes(LEGACY_UNIT_BYTES),
                        "size": LEGACY_UNIT_BYTES.len(),
                        "mode": 0o644,
                    }],
                    "owner_links": [],
                    "owner_data": [LEGACY_DATA],
                    "accounts": [],
                }],
                "host_variants": [{
                    "patched_sha256": sha256_file(host).unwrap(),
                    "restore_sha256": sha256_file(restore).unwrap(),
                    "restore_source": RESTORE_SOURCE,
                    "size": RESTORED_QML.len(),
                    "mode": 0o644,
                }],
                "restore_source": "/rw_data/battery/backup/latest",
                "migration": {},
                "provides": [],
            }],
        })
    }

    fn bundle_dir(root: &Path) -> PathBuf {
        let bundle = root.join("bundle");
        fs::create_dir_all(bundle.join("payload")).unwrap();
        let image_tile = TILE_QML_PATH;
        let page = PAGE_QML_PATH;
        let files: [(&str, &[u8], serde_json::Value); 5] = [
            (PACKAGE_DAEMON, NEW_DAEMON_BYTES, json!({"kind": "absent"})),
            (
                LEGACY_UNIT,
                NEW_UNIT_BYTES,
                // The package's unit shares the legacy path, so its prior gate
                // names the exact legacy hash.
                json!({"kind": "sha256", "value": sha256_bytes(LEGACY_UNIT_BYTES)}),
            ),
            (image_tile, TILE_QML, json!({"kind": "absent"})),
            (page, PAGE_QML, json!({"kind": "absent"})),
            (ICON_PATH, ICON_PNG, json!({"kind": "absent"})),
        ];
        let mut payload = Vec::new();
        let mut specs = Vec::new();
        for (index, (destination, data, prior)) in files.iter().enumerate() {
            let name = format!("p{index}");
            fs::write(bundle.join("payload").join(&name), data).unwrap();
            payload.push(json!({
                "path": name,
                "sha256": sha256_bytes(data),
                "size": data.len(),
            }));
            specs.push(json!({
                "payload": name,
                "destination": destination,
                "sha256": sha256_bytes(data),
                "size": data.len(),
                "mode": if *destination == LEGACY_UNIT { 420 } else { 493 },
                "prior": prior,
            }));
        }
        let manifest = json!({
            "schema": 2,
            "id": PACKAGE,
            "version": "1.0.0",
            "lineage": "scourge.battery",
            "display_name": "Battery",
            "description": "Battery care and charge estimate.",
            "class": "app",
            "scope": "package",
            "firmware": ["TEST"],
            "arch": ["x86_64"],
            "manager_min": "0.8.0",
            "protected": false,
            "removable": true,
            "requires_reboot": false,
            "ui": {
                "tiles": [{
                    "tile_id": "battery",
                    "order": 60,
                    "display_name": "Battery",
                    "tile_qml": TILE_QML_PATH,
                    "page_qml": PAGE_QML_PATH,
                    "icon": ICON_PATH,
                }],
                "contributions": [],
            },
            "relations": {"provides": [], "requires": [], "conflicts": [], "replaces": []},
            "system_changes": [],
            "payload": payload,
            "files": specs,
            "permissions": {"micom": []},
            "services": [{"unit": UNIT, "enable": true, "start": "require"}],
            "data": [{"path": LEGACY_DATA, "purge_on_remove": false}],
            "adopt": [],
            "validation": {"level": "offline-only", "facets": ["manager plan/apply"]},
        });
        fs::write(
            bundle.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        bundle
    }

    /// A real A1 adoption of the fixture's legacy install. `adopt` reads the
    /// catalog from `paths.legacy_catalog_path()`, so the fixture's document is
    /// copied there: this is the manager's own adoption path and its receipt
    /// shape (`id` = package, `legacy_id` = legacy), not a hand-built receipt.
    fn adopt_now(fixture: &Fixture) -> Installed {
        fs::copy(&fixture.catalog, fixture.paths.legacy_catalog_path()).unwrap();
        let result = crate::adopt::adopt(&fixture.paths, LEGACY_ID, true)
            .expect("the fixture's legacy install is adoptable");
        assert_eq!(result.status, "adopted");
        assert_eq!(result.package, PACKAGE);
        Installed::load(&fixture.paths, PACKAGE)
            .expect("the adopted receipt is readable")
            .expect("the adopted receipt exists")
    }

    /// One migration invocation: plan, consent to every hard warning with the
    /// typed confirmation, then apply. Every attempt re-plans, because a failed
    /// transaction bumps the registry revision and that clears consent.
    fn attempt(fixture: &Fixture, gates: &Gates) -> Result<Receipt> {
        let planned = migrate_plan(&fixture.paths, gates, &fixture.approved())?;
        let consent = Fixture::consent(&planned);
        migrate_apply(&fixture.paths, gates, &fixture.approved(), &consent)
    }

    fn error_text(error: &anyhow::Error) -> String {
        format!("{error:#}")
    }

    /// Drop the migration audit record, keeping the retained legacy receipt
    /// (and the snapshot it names). Used only by the tests that exercise the
    /// generic prune path on a receipt surgery has made non-migrated; the real
    /// inverse is `crate::remove_migrated`.
    fn clear_migration_record(paths: &Paths) -> Installed {
        let mut installed = Installed::load(paths, PACKAGE).unwrap().unwrap();
        installed.migration = None;
        installed.save(paths).unwrap();
        installed
    }

    /// A second bundle for the same package: a new version and one new payload
    /// file whose prior state is the installed file. This is an ordinary
    /// upgrade of the package a migration installed, not a migration.
    fn upgrade_bundle(fixture: &Fixture) -> PathBuf {
        let bundle = fixture.root.join("bundle-upgrade");
        copy_tree(&fixture.bundle, &bundle);
        let data = b"tile-qml-v2\n";
        fs::write(bundle.join("payload").join("p2"), data).unwrap();
        rewrite_manifest(&bundle, |manifest| {
            manifest["version"] = json!("1.1.0");
            for entry in manifest["payload"].as_array_mut().unwrap() {
                if entry["path"] == json!("p2") {
                    entry["sha256"] = json!(sha256_bytes(data));
                    entry["size"] = json!(data.len());
                }
            }
            for spec in manifest["files"].as_array_mut().unwrap() {
                if spec["payload"] == json!("p2") {
                    spec["sha256"] = json!(sha256_bytes(data));
                    spec["size"] = json!(data.len());
                    spec["prior"] = json!({"kind": "installed"});
                }
            }
        });
        bundle
    }

    fn last_receipt(paths: &Paths) -> Receipt {
        let path = paths.receipts().join("last.json");
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    // 1 — the catalog digest.
    #[test]
    fn catalog_digest_is_verified_recorded_and_binds_consent() {
        let _env = crate::test_env::Env::lock();
        let fixture = Fixture::new("digest");
        let planned = fixture.plan_dry();
        let migration = planned.migration.as_ref().expect("a migration plan");
        assert_eq!(migration.catalog_sha256, fixture.catalog_sha256);
        assert_eq!(migration.set_id, "s2-b16a");
        assert_eq!(migration.legacy_id, LEGACY_ID);
        assert_eq!(migration.package, PACKAGE);
        // The digest is inside the canonical plan, so it is inside both hashes.
        let canonical = String::from_utf8(planned.canonical_bytes().unwrap()).unwrap();
        assert!(canonical.contains(&fixture.catalog_sha256), "{canonical}");
        assert!(canonical.contains("\"migration\""), "{canonical}");

        // A changed digest fails closed before anything is written.
        let before = fixture.tree();
        let mut request = fixture.request();
        request.catalog_sha256 = "b".repeat(64);
        let error = migrate_plan(&fixture.paths, &gates(), &request).unwrap_err();
        assert!(error_text(&error).contains("not the approved"), "{error:#}");
        assert_eq!(fixture.tree(), before, "a bad digest wrote something");

        // A malformed digest is refused as such, not treated as a mismatch.
        let mut request = fixture.request();
        request.catalog_sha256 = "ABC".into();
        let error = migrate_plan(&fixture.paths, &gates(), &request).unwrap_err();
        assert!(error_text(&error).contains("64 lowercase hex"), "{error:#}");

        // Changing the catalog bytes changes the digest and the fingerprint.
        let mut fixture = fixture;
        fixture.rewrite_catalog(|document| {
            document["packages"][0]["display_name"] = json!("Battery legacy v2");
        });
        let replanned = fixture.plan_dry();
        assert_ne!(replanned.plan_sha256, planned.plan_sha256);
        assert_ne!(replanned.consent_fp, planned.consent_fp);
    }

    // 2 — exactly one complete captured set.
    #[test]
    fn exactly_one_complete_captured_set_is_required() {
        let _env = crate::test_env::Env::lock();
        let mut fixture = Fixture::new("sets");

        // Capture-pending only: the set is recorded, never used.
        let mut pending = fixture.catalog_document();
        pending["packages"][0]["sets"][0]["capture_status"] = json!("capture-pending");
        fixture.write_catalog(&pending);
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(error_text(&error).contains("capture-pending"), "{error:#}");
        assert!(!fixture.marker().exists());

        // A tampered managed file: the set no longer verifies.
        fixture.restore_catalog();
        write_file(&fixture.root, LEGACY_DAEMON, b"tampered", 0o755);
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(
            error_text(&error).contains("refusing a partial set"),
            "{error:#}"
        );

        // Two complete sets: ambiguous, never "first match wins".
        let mut fixture = Fixture::new("sets-two");
        let mut twice = fixture.catalog_document();
        let only = twice["packages"][0]["sets"][0].clone();
        twice["packages"][0]["sets"] = json!([only.clone(), only]);
        twice["packages"][0]["sets"][1]["set_id"] = json!("s2-second");
        fixture.write_catalog(&twice);
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(error_text(&error).contains("ambiguous"), "{error:#}");

        // Mixed files: one set matches and another set's external file exists.
        let mut fixture = Fixture::new("sets-mixed");
        let mut mixed = fixture.catalog_document();
        let mut other = mixed["packages"][0]["sets"][0].clone();
        other["set_id"] = json!("s2-other");
        other["files"] = json!([{
            "path": format!("{LEGACY_DATA}/other"),
            "sha256": sha256_bytes(b"other"),
            "size": 5,
            "mode": 0o644,
        }]);
        // Another set for the same unit, with different bytes: the path is
        // present, so the inventory is mixed and never a match.
        other["external_files"] = json!([{
            "path": LEGACY_UNIT,
            "sha256": sha256_bytes(b"other-unit"),
            "size": 11,
            "mode": 0o644,
        }]);
        mixed["packages"][0]["sets"] = json!([mixed["packages"][0]["sets"][0].clone(), other]);
        fixture.write_catalog(&mixed);
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(
            error_text(&error).contains("files from different sets never combine"),
            "{error:#}"
        );
    }

    // 3 — recorded state refuses the migration.
    #[test]
    fn recorded_state_refuses_the_migration() {
        let _env = crate::test_env::Env::lock();
        let fixture = Fixture::new("refuse");
        assert!(fixture.plan_dry().migration.is_some());

        // A `battery` receipt exists.
        let mut receipt = bare_receipt(PACKAGE);
        receipt.version = "0.9.0".into();
        receipt.save(&fixture.paths).unwrap();
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(
            error_text(&error).contains("already has a receipt"),
            "{error:#}"
        );

        // A receipt that already records this migration (`migration_to`).
        Installed::remove_file(&fixture.paths, PACKAGE).unwrap();
        let mut migrated = bare_receipt("other");
        migrated.migration = Some(MigrationRecord {
            id: PACKAGE.into(),
            legacy_id: LEGACY_ID.into(),
            set_id: "s2-b16a".into(),
            catalog_sha256: fixture.catalog_sha256.clone(),
            snapshot: "/backups/other/txn/migration".into(),
            host_qml: Vec::new(),
            service_probe: None,
        });
        migrated.save(&fixture.paths).unwrap();
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(
            error_text(&error).contains("refusing to migrate it twice"),
            "{error:#}"
        );

        // A lineage conflict on the prior legacy receipt. The receipt carries
        // the adoption shape `adopt` writes: the package id, the legacy id in
        // `legacy_id`.
        Installed::remove_file(&fixture.paths, "other").unwrap();
        let mut adopted = bare_receipt(PACKAGE);
        adopted.provenance = "legacy-adopted".into();
        adopted.legacy_id = LEGACY_ID.into();
        adopted.lineage = "scourge.legacy.other".into();
        adopted.adoption_backup = Some(fixture.paths.backups().to_string_lossy().to_string());
        adopted.save(&fixture.paths).unwrap();
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(error_text(&error).contains("lineage conflict"), "{error:#}");

        // `replaces` naming the legacy id is not a migration.
        Installed::remove_file(&fixture.paths, PACKAGE).unwrap();
        let bundle = fixture.root.join("bundle-replaces");
        copy_tree(&fixture.bundle, &bundle);
        let manifest_path = bundle.join("manifest.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        manifest["relations"]["replaces"] = json!([{"id": LEGACY_ID, "range": ">=0.0.1"}]);
        fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
        let mut request = fixture.request();
        request.bundle = bundle.to_string_lossy().to_string();
        let error = migrate_plan(&fixture.paths, &gates(), &request).unwrap_err();
        assert!(
            error_text(&error).contains("never replaced by an identity edge"),
            "{error:#}"
        );

        // A pending transaction refuses even the dry run.
        let txn = fixture.paths.transactions().join("migrate-pending");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(error_text(&error).contains("pending"), "{error:#}");
        fs::remove_dir_all(&txn).unwrap();

        // An existing marker refuses a second migration.
        write_file(
            &fixture.root,
            "/rw_data/battery/.scourge-battery-package",
            b"m",
            0o600,
        );
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(
            error_text(&error).contains("already migrated once"),
            "{error:#}"
        );
    }

    // 4 — the legacy receipt is created or retained, and stored in the receipt.
    #[test]
    fn direct_migrate_creates_the_legacy_receipt() {
        let fixture = Fixture::new("direct");
        let _seams = fixture.install_seams();
        fixture.legacy_unit_running();
        let planned = fixture.plan_dry();
        assert!(planned.migration.as_ref().unwrap().creates_legacy_receipt);
        let receipt = fixture.apply(&planned).expect("the migration commits");
        assert_eq!(receipt.status, "ok");

        let installed = Installed::load(&fixture.paths, PACKAGE).unwrap().unwrap();
        assert_eq!(installed.provenance, "manager");
        let record = installed.migration.as_ref().expect("the migration record");
        assert_eq!(record.id, PACKAGE);
        assert_eq!(record.legacy_id, LEGACY_ID);
        assert_eq!(record.set_id, "s2-b16a");
        assert_eq!(record.catalog_sha256, fixture.catalog_sha256);
        assert!(Path::new(&record.snapshot).is_dir(), "{}", record.snapshot);
        assert_eq!(record.host_qml.len(), 1);
        assert_eq!(record.host_qml[0].patched_sha256, sha256_bytes(PATCHED_QML));

        // The synthetic legacy receipt carries the set id, files, snapshot and
        // the captured service state, and it is retained for audit.
        assert_eq!(installed.replaced_receipts.len(), 1);
        let legacy = &installed.replaced_receipts[0];
        assert_eq!(legacy.id, LEGACY_ID);
        assert_eq!(legacy.provenance, "legacy-adopted");
        assert_eq!(legacy.version, "s2-b16a");
        assert_eq!(legacy.legacy_service.as_deref(), Some(UNIT));
        assert!(legacy.legacy_service_active);
        assert_eq!(legacy.legacy_service_enabled, Some(true));
        assert_eq!(
            legacy.adoption_backup.as_deref(),
            Some(record.snapshot.as_str())
        );
        assert_eq!(legacy.files.len(), 2);
        for file in &legacy.files {
            let backup = file.backup.as_deref().unwrap();
            assert!(backup.starts_with(&record.snapshot), "{backup}");
            assert_eq!(sha256_file(Path::new(backup)).unwrap(), file.sha256);
        }
        // The legacy receipt is not a second live package.
        assert!(Installed::load(&fixture.paths, LEGACY_ID).unwrap().is_none());

        // The snapshot document describes what was captured.
        let document: serde_json::Value = serde_json::from_slice(
            &fs::read(Path::new(&record.snapshot).join("snapshot.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(document["schema"], json!(SNAPSHOT_SCHEMA));
        assert_eq!(document["service_active"], json!(true));
        assert_eq!(document["managed"].as_array().unwrap().len(), 2);
        assert_eq!(document["host_qml"].as_array().unwrap().len(), 1);
    }

    /// Finding 1 + 2: `adopt` records the package id as the receipt id and the
    /// catalogued legacy id in `legacy_id`. That receipt is the documented
    /// starting point of a migration, so it must be reused — never refused as
    /// "already installed", never rewritten into a synthetic receipt.
    #[test]
    fn an_adopted_receipt_is_reused_byte_for_byte_and_restored_by_remove() {
        let fixture = Fixture::new("prior");
        let _seams = fixture.install_seams();
        fixture.legacy_unit_running();
        let adopted = adopt_now(&fixture);
        // The real adoption shape: id is the package, legacy_id is the
        // catalogued legacy install.
        assert_eq!(adopted.id, PACKAGE);
        assert_eq!(adopted.legacy_id, LEGACY_ID);
        assert_eq!(adopted.provenance, "legacy-adopted");
        let adopted_snapshot = PathBuf::from(adopted.adoption_backup.clone().unwrap());
        assert!(adopted_snapshot.is_dir(), "{}", adopted_snapshot.display());
        assert!(!adopted.files.is_empty());

        let planned = fixture.plan_dry();
        let migration = planned.migration.as_ref().expect("a migration plan");
        assert!(
            !migration.creates_legacy_receipt,
            "an existing adoption is reused, never synthesised"
        );
        assert_eq!(migration.legacy_receipt, PACKAGE);
        let receipt = fixture.apply(&planned).expect("the migration commits");
        assert_eq!(receipt.status, "ok");

        let installed = Installed::load(&fixture.paths, PACKAGE).unwrap().unwrap();
        assert_eq!(installed.provenance, "manager");
        assert_eq!(installed.replaced_receipts.len(), 1);
        let retained = &installed.replaced_receipts[0];
        assert_eq!(
            serde_json::to_value(retained).unwrap(),
            serde_json::to_value(&adopted).unwrap(),
            "the adoption receipt is retained byte for byte, not rebuilt"
        );
        assert_eq!(
            retained.adoption_backup.as_deref(),
            Some(adopted_snapshot.to_string_lossy().as_ref())
        );
        for file in &retained.files {
            let backup = file.backup.as_deref().expect("an adoption file record");
            assert!(Path::new(backup).is_file(), "{backup}");
        }
        // The migration snapshot is this transaction's own copy; it never
        // replaces the adoption snapshot.
        let record = installed.migration.as_ref().expect("the migration record");
        assert_ne!(record.snapshot, adopted_snapshot.to_string_lossy());
        assert!(Path::new(&record.snapshot).is_dir());

        // Ordering finding: `remove` of a migrated package refuses until the
        // ordered inverse lands. The generic path would restore (start) the
        // legacy unit before the legacy daemon file is back, so it is never
        // attempted.
        let refusal = crate::transaction::Engine::for_test(&fixture.paths)
            .remove(PACKAGE)
            .expect_err("a migrated receipt is not removable yet");
        assert!(
            error_text(&refusal).contains("remove_migrated"),
            "{refusal:#}"
        );
        // The inverse the migrated path will run: drop the audit record, keep
        // the retained adoption, then the generic restore. Removing the
        // migrated package restores the adoption record and keeps every path
        // it references.
        clear_migration_record(&fixture.paths);
        fixture.stop_unit(UNIT);
        let removed = removal_engine(&fixture.paths)
            .remove(PACKAGE)
            .expect("the removal commits once the migration record is gone");
        assert_eq!(removed.status, "ok");
        let restored = Installed::load(&fixture.paths, PACKAGE)
            .unwrap()
            .expect("the adoption receipt is restored");
        assert_eq!(
            serde_json::to_value(&restored).unwrap(),
            serde_json::to_value(&adopted).unwrap()
        );
        assert!(adopted_snapshot.is_dir(), "the adoption snapshot was pruned");
        for file in &restored.files {
            let backup = file.backup.as_deref().unwrap();
            assert!(Path::new(backup).is_file(), "{backup}");
        }

        // A later removal of the restored adoption still restores the legacy
        // bytes from that snapshot.
        assert!(!fixture.legacy_daemon.exists());
        crate::transaction::Engine::for_test(&fixture.paths)
            .remove(PACKAGE)
            .expect("the restored adoption is removable");
        assert_eq!(fs::read(&fixture.legacy_daemon).unwrap(), LEGACY_DAEMON_BYTES);
        assert_eq!(fs::read(&fixture.unit).unwrap(), LEGACY_UNIT_BYTES);
        assert!(Installed::load(&fixture.paths, PACKAGE).unwrap().is_none());
    }

    /// Finding 3: the migration stops and disables the catalogued unit, so a
    /// reserved manager or recovery unit is refused before any probe or write,
    /// exactly as adoption refuses it.
    #[test]
    fn a_reserved_manager_unit_is_refused_before_any_probe() {
        let mut fixture = Fixture::new("reserved-unit");
        let _seams = fixture.install_seams();
        // The catalog stays internally consistent: the reserved unit is also
        // the declared external file, so only the unit gate can refuse it.
        fixture.rewrite_catalog(|document| {
            document["packages"][0]["service"] = json!("scourged.service");
            document["packages"][0]["sets"][0]["external_files"][0]["path"] =
                json!("/etc/systemd/system/scourged.service");
        });
        let before = fixture.machine_tree();
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(
            error_text(&error).contains("reserved manager unit"),
            "{error:#}"
        );
        assert_eq!(
            fixture.machine_tree(),
            before,
            "a reserved unit plan wrote something"
        );
        assert_eq!(
            fixture.systemctl_log(),
            "",
            "a reserved unit was probed or stopped"
        );
        assert!(!fixture.marker().exists());

        // A suffixless `scourged` normalises to the same unit: it is refused by
        // the unit-name gate, still before any probe.
        fixture.restore_catalog();
        fixture.rewrite_catalog(|document| {
            document["packages"][0]["service"] = json!("scourged");
        });
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(
            error_text(&error).contains("systemd unit name"),
            "{error:#}"
        );
        assert_eq!(fixture.systemctl_log(), "", "a suffixless unit was probed");

        // A reserved unit hidden behind a path is refused by its basename.
        fixture.restore_catalog();
        fixture.rewrite_catalog(|document| {
            document["packages"][0]["service"] = json!("/etc/systemd/system/scourged.service");
        });
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        let text = error_text(&error);
        assert!(
            text.contains("systemd unit name") || text.contains("reserved manager unit"),
            "{text}"
        );
        assert_eq!(fixture.systemctl_log(), "", "a unit path was probed");
    }

    /// Finding 4: `remove` restores the legacy receipt, so the snapshot that
    /// receipt names lives under the removed package's backup tree and must
    /// survive the removal. A later removal has to restore bytes from it.
    ///
    /// `remove` of a migrated receipt refuses today, so the inverse the
    /// migrated path runs is simulated: the audit record goes, the retained
    /// legacy receipt — which names the snapshot — stays, then the removal
    /// prunes what nothing references.
    #[test]
    fn removing_a_migrated_package_keeps_the_snapshot_the_legacy_receipt_names() {
        let fixture = Fixture::new("keep-snapshot");
        let _seams = fixture.install_seams();
        fixture.legacy_unit_running();
        let planned = fixture.plan_dry();
        fixture.apply(&planned).expect("the migration commits");
        let installed = Installed::load(&fixture.paths, PACKAGE).unwrap().unwrap();
        let snapshot = PathBuf::from(installed.migration.as_ref().unwrap().snapshot.clone());
        assert!(snapshot.is_dir());

        clear_migration_record(&fixture.paths);
        fixture.stop_unit(UNIT);
        let removed = removal_engine(&fixture.paths)
            .remove(PACKAGE)
            .expect("the removal commits");
        assert_eq!(removed.status, "ok");

        let legacy = Installed::load(&fixture.paths, LEGACY_ID)
            .unwrap()
            .expect("the legacy receipt is restored");
        assert_eq!(
            legacy.adoption_backup.as_deref(),
            Some(snapshot.to_string_lossy().as_ref())
        );
        assert!(snapshot.is_dir(), "the restored receipt's snapshot was deleted");
        for file in &legacy.files {
            let backup = file.backup.as_deref().expect("a legacy file record");
            assert!(Path::new(backup).is_file(), "{backup}");
        }
        // The migrated package's own transaction directory is gone.
        assert!(
            !fixture
                .paths
                .backup_txn_dir(PACKAGE, &removed.transaction)
                .unwrap()
                .exists(),
            "the removed transaction's own backups were kept"
        );

        // The restored legacy receipt can still restore the bytes it snapshotted.
        assert!(!fixture.legacy_daemon.exists());
        crate::transaction::Engine::for_test(&fixture.paths)
            .remove(LEGACY_ID)
            .expect("the restored legacy receipt is removable");
        assert_eq!(fs::read(&fixture.legacy_daemon).unwrap(), LEGACY_DAEMON_BYTES);
        assert!(snapshot.is_dir(), "the snapshot was deleted with its receipt");
    }

    /// Removal of a migrated package cannot succeed through the generic path.
    /// The legacy unit is in `replaced_service_states`, so its captured
    /// `active=true` makes generic removal start the unit before the legacy
    /// daemon file is restored — the migration deleted that file — and the
    /// failed start rolls the whole transaction back. `remove` therefore
    /// dispatches the migrated receipt to the ordered inverse, which needs the
    /// owner's consent; without it nothing is planned, journaled or touched.
    #[test]
    fn removing_a_migrated_package_dispatches_to_the_inverse_and_refuses_without_consent() {
        let fixture = Fixture::new("refuse-remove");
        let _seams = fixture.install_seams();
        fixture.legacy_unit_running();
        let planned = fixture.plan_dry();
        fixture.apply(&planned).expect("the migration commits");
        let installed = Installed::load(&fixture.paths, PACKAGE).unwrap().unwrap();
        let record = installed.migration.clone().expect("the migration record");
        let snapshot = PathBuf::from(&record.snapshot);
        assert!(snapshot.is_dir());
        // The migration deleted the legacy daemon the retained unit runs.
        assert!(!fixture.legacy_daemon.exists());

        let before = fixture.machine_tree();
        let receipt_before = fs::read(fixture.paths.installed_path(PACKAGE).unwrap()).unwrap();
        let log_before = fixture.systemctl_log();
        let txns_before = fs::read_dir(fixture.paths.transactions()).unwrap().count();

        let error = crate::transaction::Engine::new(&fixture.paths)
            .remove(PACKAGE)
            .expect_err("remove of a migrated package must stop for consent");
        let text = error_text(&error);
        assert!(text.contains("remove_migrated"), "{text}");
        assert!(text.contains("ordered inverse"), "{text}");
        assert!(text.contains(&record.legacy_id), "{text}");
        assert!(text.contains("remove.migration-inverse"), "{text}");

        assert_eq!(
            fixture.machine_tree(),
            before,
            "a refused removal wrote to the machine"
        );
        assert_eq!(
            fs::read(fixture.paths.installed_path(PACKAGE).unwrap()).unwrap(),
            receipt_before,
            "the migrated receipt changed"
        );
        assert_eq!(
            fixture.systemctl_log(),
            log_before,
            "a refused removal talked to systemctl"
        );
        assert!(
            !fixture
                .systemctl_log()
                .lines()
                .any(|line| line.trim() == format!("start {UNIT}")),
            "the deleted legacy unit was started: {}",
            fixture.systemctl_log()
        );
        assert_eq!(
            fs::read_dir(fixture.paths.transactions()).unwrap().count(),
            txns_before,
            "a refused removal opened a transaction"
        );
        let still = Installed::load(&fixture.paths, PACKAGE).unwrap().unwrap();
        assert_eq!(still.migration.as_ref(), Some(&record));
        assert!(snapshot.is_dir(), "the restore point was dropped");
    }

    /// MEDIUM delta finding: a migration retains an existing adoption byte for
    /// byte, and removing that retained receipt later restores the legacy bytes
    /// from its snapshot. A file backup that is gone — or the whole snapshot
    /// directory — must stop the plan before any write, exactly as the
    /// manifest-adopt path and `remove` already check.
    #[test]
    fn a_missing_adoption_snapshot_stops_the_migration() {
        let fixture = Fixture::new("adoption-gone");
        let _seams = fixture.install_seams();
        fixture.legacy_unit_running();
        let adopted = adopt_now(&fixture);
        let snapshot = PathBuf::from(adopted.adoption_backup.clone().unwrap());
        assert!(snapshot.is_dir());
        let backup = PathBuf::from(adopted.files[0].backup.clone().unwrap());
        assert!(backup.is_file());
        let log_before = fixture.systemctl_log();

        // One file backup of the adopted set is gone; the directory stays.
        fs::remove_file(&backup).unwrap();
        let before = fixture.machine_tree();
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        let text = error_text(&error);
        assert!(text.contains("adoption snapshot"), "{text}");
        assert_eq!(
            fixture.systemctl_log(),
            log_before,
            "a missing snapshot was probed"
        );
        assert_eq!(fixture.machine_tree(), before, "a missing snapshot migrated");

        // The whole snapshot directory is gone.
        fs::remove_dir_all(&snapshot).unwrap();
        let before = fixture.machine_tree();
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(
            error_text(&error).contains("adoption snapshot"),
            "{error:#}"
        );
        assert_eq!(
            fixture.systemctl_log(),
            log_before,
            "a missing snapshot was probed"
        );
        assert_eq!(fixture.machine_tree(), before, "a missing snapshot migrated");
        // The adoption receipt is untouched: it still records the snapshot.
        let kept = Installed::load(&fixture.paths, PACKAGE).unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(&kept).unwrap(),
            serde_json::to_value(&adopted).unwrap()
        );
        assert!(!fixture.marker().exists());
    }

    /// The same gate runs again at commit: a snapshot deleted between the plan
    /// and the journal is refused before the migration snapshot is written, and
    /// the rollback leaves the captured service state and the adoption intact.
    #[test]
    fn a_snapshot_deleted_after_the_plan_stops_the_commit() {
        let fixture = Fixture::new("adoption-gone-at-commit");
        let _seams = fixture.install_seams();
        fixture.legacy_unit_running();
        let adopted = adopt_now(&fixture);
        let planned = fixture.plan_dry();
        let snapshot = PathBuf::from(adopted.adoption_backup.clone().unwrap());
        fs::remove_dir_all(&snapshot).unwrap();
        let before = fixture.machine_tree();
        let active_before = fixture.unit_active();
        let enabled_before = fixture.unit_enabled();

        let error = crate::transaction::Engine::new(&fixture.paths)
            .apply_consented(&planned, &Fixture::consent(&planned))
            .expect_err("a snapshot deleted after the plan must stop the commit");
        assert!(
            error_text(&error).contains("adoption snapshot"),
            "{error:#}"
        );

        assert_eq!(
            fixture.machine_tree(),
            before,
            "a refused commit wrote to the machine"
        );
        // The adoption is still the live receipt and the captured service
        // state is back.
        let kept = Installed::load(&fixture.paths, PACKAGE).unwrap().unwrap();
        assert_eq!(kept.provenance, "legacy-adopted");
        assert_eq!(
            serde_json::to_value(&kept).unwrap(),
            serde_json::to_value(&adopted).unwrap()
        );
        assert_eq!(fixture.unit_active(), active_before);
        assert_eq!(fixture.unit_enabled(), enabled_before);
        assert!(!fixture.marker().exists());
        assert!(Installed::load(&fixture.paths, LEGACY_ID).unwrap().is_none());
    }

    /// LOW delta finding: a plan that synthesises the legacy receipt must fail
    /// closed if a live *managed* receipt for the package appears between the
    /// plan and the commit. It is not the adoption the plan approved, and
    /// writing the migration would replace it without restoring what it owns.
    #[test]
    fn a_managed_receipt_planted_after_the_plan_stops_the_commit() {
        let fixture = Fixture::new("planted-receipt");
        let _seams = fixture.install_seams();
        fixture.legacy_unit_running();
        let planned = fixture.plan_dry();
        assert!(planned.migration.as_ref().unwrap().creates_legacy_receipt);

        let mut planted = bare_receipt(PACKAGE);
        planted.version = "0.9.0".into();
        planted.save(&fixture.paths).unwrap();
        let before = fixture.machine_tree();

        let error = crate::transaction::Engine::new(&fixture.paths)
            .apply(&planned)
            .expect_err("a managed receipt planted after the plan must stop the commit");
        let text = error_text(&error);
        assert!(
            text.contains("appeared after the plan was approved"),
            "{text}"
        );
        assert_eq!(
            fixture.machine_tree(),
            before,
            "a refused commit wrote to the machine"
        );

        let kept = Installed::load(&fixture.paths, PACKAGE).unwrap().unwrap();
        assert_eq!(kept.version, "0.9.0");
        assert_eq!(kept.provenance, "manager");
        assert!(kept.migration.is_none(), "a migration record was written");
        assert!(Installed::load(&fixture.paths, LEGACY_ID).unwrap().is_none());
        assert!(!fixture.marker().exists());
    }

    /// LOW delta finding: an ordinary upgrade writes a fresh file inventory, but
    /// it must not drop the migration record — the only description of what the
    /// install replaced, and the only reference to the snapshot holding the
    /// patched host QML — or the prune deletes that snapshot as unreferenced.
    #[test]
    fn an_upgrade_of_a_migrated_package_keeps_the_migration_record_and_snapshot() {
        let fixture = Fixture::new("upgrade-migrated");
        let _seams = fixture.install_seams();
        fixture.legacy_unit_running();
        let planned = fixture.plan_dry();
        fixture.apply(&planned).expect("the migration commits");
        let migrated = Installed::load(&fixture.paths, PACKAGE).unwrap().unwrap();
        let record = migrated.migration.clone().expect("the migration record");
        let snapshot = PathBuf::from(&record.snapshot);
        assert!(snapshot.is_dir());

        let bundle = Bundle::open(&upgrade_bundle(&fixture)).unwrap();
        let upgrade = crate::transaction::build_plan(&bundle, &gates(), &fixture.paths, None)
            .expect("the upgrade plans");
        assert!(upgrade.migration.is_none(), "an upgrade is not a migration");
        assert!(
            !upgrade.mutations.is_empty(),
            "the upgrade must write something"
        );
        let receipt = crate::transaction::Engine::for_test(&fixture.paths)
            .apply(&upgrade)
            .expect("the upgrade commits");
        assert_eq!(receipt.status, "ok");
        assert_eq!(receipt.action, "apply");

        let after = Installed::load(&fixture.paths, PACKAGE).unwrap().unwrap();
        assert_eq!(after.version, "1.1.0");
        assert_eq!(
            after.migration.as_ref(),
            Some(&record),
            "the upgrade dropped the migration audit record"
        );
        assert!(
            snapshot.is_dir(),
            "the migration snapshot was pruned as unreferenced"
        );
        assert_eq!(after.replaced_receipts.len(), 1);
        assert_eq!(
            after.replaced_receipts[0].adoption_backup.as_deref(),
            Some(record.snapshot.as_str())
        );
        assert_eq!(
            after.migration.as_ref().unwrap().host_qml,
            record.host_qml,
            "the carried record lost the restored host variants"
        );
    }

    /// A legacy file at a path the incoming bundle's vendor-copy writes is
    /// snapshotted for the inverse but never retired: the vendor copy owns the
    /// path after the migration. A normal legacy file still retires.
    #[test]
    fn a_legacy_file_at_a_vendor_copy_destination_is_snapshotted_not_retired() {
        let mut fixture = Fixture::new("vendor-overlap");
        let _seams = fixture.install_seams();
        fixture.legacy_unit_running();
        let vendor = b"vendor-dbus-send-overlap\n";
        let vendor_dest = "/rw_data/battery/bin/CANService";
        write_file(&fixture.root, "/usr/bin/dbus-send", vendor, 0o755);
        let vendor_file = write_file(&fixture.root, vendor_dest, vendor, 0o755);
        let vendor_sha = sha256_bytes(vendor);
        fixture.rewrite_catalog(|document| {
            document["packages"][0]["sets"][0]["files"]
                .as_array_mut()
                .unwrap()
                .push(json!({
                    "path": vendor_dest,
                    "sha256": vendor_sha,
                    "size": vendor.len(),
                    "mode": 0o755,
                }));
        });
        rewrite_manifest(&fixture.bundle, |manifest| {
            manifest["system_changes"] = json!([{
                "kind": "vendor-copy",
                "source": "/usr/bin/dbus-send",
                "destination": vendor_dest,
                "sha256": vendor_sha,
                "mode": 0o755,
            }]);
        });

        let planned = fixture.plan_dry();
        let record = planned.migration.as_ref().expect("the migration record");
        assert_eq!(
            record.retired,
            vec![LEGACY_DAEMON.to_string()],
            "the vendor-copy destination was added to the retire set"
        );
        assert!(
            !planned
                .mutations
                .iter()
                .any(|mutation| mutation.remove && mutation.destination == vendor_dest),
            "the vendor-copy destination is scheduled for deletion"
        );
        let warning = planned
            .warnings
            .iter()
            .find(|warning| warning.code == crate::warnings::MIGRATION_LEGACY_FILES_RETIRE)
            .expect("the legacy-files warning");
        assert!(warning
            .changes
            .iter()
            .any(|change| change == &format!("retire: {LEGACY_DAEMON}")));
        assert!(
            !warning
                .changes
                .iter()
                .any(|change| change.contains(vendor_dest)),
            "the warning still claims the vendor path is retired"
        );

        fixture.apply(&planned).expect("the migration commits");
        assert_eq!(fs::read(&vendor_file).unwrap(), vendor);
        assert!(!fixture.legacy_daemon.exists());
        let migrated = Installed::load(&fixture.paths, PACKAGE).unwrap().unwrap();
        let record = migrated.migration.clone().expect("the migration record");
        assert!(PathBuf::from(&record.snapshot).is_dir());

        // The inverse restores the snapshotted vendor path and the ordinary
        // legacy daemon/unit, then starts the legacy unit again.
        let request = crate::remove_migrated::RemoveRequest {
            package: PACKAGE.into(),
            allow_unsigned: true,
            approve: true,
        };
        let inverse =
            crate::remove_migrated::plan(&fixture.paths, &gates(), &request)
                .expect("the inverse plans");
        crate::remove_migrated::apply(
            &fixture.paths,
            &gates(),
            &request,
            &Fixture::consent(&inverse),
        )
        .expect("the inverse commits");
        assert_eq!(fs::read(&vendor_file).unwrap(), vendor);
        assert_eq!(
            fs::read(&fixture.legacy_daemon).unwrap(),
            LEGACY_DAEMON_BYTES
        );
        assert_eq!(fs::read(&fixture.unit).unwrap(), LEGACY_UNIT_BYTES);
        assert!(fixture.unit_active(), "the inverse did not restart the legacy unit");
        assert!(fixture.unit_enabled(), "the inverse did not re-enable the legacy unit");
        let restored = Installed::load(&fixture.paths, LEGACY_ID)
            .unwrap()
            .expect("the inverse restored the legacy receipt");
        assert_eq!(restored.provenance, "legacy-adopted");
        assert!(restored.migration.is_none());
    }

    /// Finding 5: two vendor copies are two warnings with distinct IDs but one
    /// stable code, and `--accept-warning` resolves a code to exactly one
    /// warning. The family is aggregated, so one value accepts both.
    #[test]
    fn two_vendor_copies_are_one_stable_code() {
        let fixture = Fixture::new("vendor-copy");
        let _seams = fixture.install_seams();
        let source_a = b"vendor-a\n";
        let source_b = b"vendor-b\n";
        write_file(&fixture.root, "/app/bin/vendor-a", source_a, 0o644);
        write_file(&fixture.root, "/app/bin/vendor-b", source_b, 0o644);
        let destination_a = "/app/share/scourge/packages/battery/share/vendor-a.conf";
        let destination_b = "/app/share/scourge/packages/battery/share/vendor-b.conf";
        rewrite_manifest(&fixture.bundle, |manifest| {
            manifest["system_changes"] = json!([
                {
                    "kind": "vendor-copy",
                    "source": "/app/bin/vendor-a",
                    "destination": destination_a,
                    "sha256": sha256_bytes(source_a),
                },
                {
                    "kind": "vendor-copy",
                    "source": "/app/bin/vendor-b",
                    "destination": destination_b,
                    "sha256": sha256_bytes(source_b),
                },
            ]);
        });

        let planned = fixture.plan_dry();
        let coded: Vec<&crate::warnings::PlanWarning> = planned
            .warnings
            .iter()
            .filter(|warning| warning.code == crate::warnings::MIGRATION_VENDOR_COPY)
            .collect();
        assert_eq!(coded.len(), 1, "{:?}", planned.warnings);
        // One warning names both destinations.
        let changes = &coded[0].changes;
        assert!(changes.iter().any(|line| line.contains(destination_a)), "{changes:?}");
        assert!(changes.iter().any(|line| line.contains(destination_b)), "{changes:?}");
        // Exactly one acceptance value, and it resolves to one warning.
        let values = crate::warnings::acceptance_values(&planned.warnings);
        assert_eq!(
            values
                .iter()
                .filter(|value| *value == crate::warnings::MIGRATION_VENDOR_COPY)
                .count(),
            1,
            "{values:?}"
        );
        let pairs = crate::warnings::resolve_acceptance(
            &planned.warnings,
            &[crate::warnings::MIGRATION_VENDOR_COPY.to_string()],
        )
        .expect("one vendor-copy code accepts the family");
        assert_eq!(pairs.len(), 1);

        // The plan applies with that one acceptance.
        let receipt = fixture.apply(&planned).expect("the migration commits");
        assert_eq!(receipt.status, "ok");
        assert_eq!(fs::read(fixture.host_paths(destination_a)).unwrap(), source_a);
        assert_eq!(fs::read(fixture.host_paths(destination_b)).unwrap(), source_b);
    }

    /// Finding 7a: the migration stores the synthesised legacy receipt under
    /// the catalog's legacy id, so a live package living under that id would be
    /// deleted. It refuses instead of planning.
    #[test]
    fn a_package_under_the_legacy_id_refuses_the_migration() {
        let fixture = Fixture::new("legacy-collision");
        let mut receipt = bare_receipt(LEGACY_ID);
        receipt.version = "3.1.0".into();
        receipt.save(&fixture.paths).unwrap();
        let before = fixture.machine_tree();
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        let text = error_text(&error);
        assert!(text.contains("legacy id"), "{text}");
        assert!(text.contains(LEGACY_ID), "{text}");
        assert!(text.contains("installed package"), "{text}");
        assert_eq!(
            fixture.machine_tree(),
            before,
            "the refused plan wrote something"
        );
        assert!(!fixture.marker().exists());
    }

    /// Delta review finding 1 / Sol gate: a migration bundle may declare
    /// `replaces` for another installed package, but the A2 inverse restores
    /// only the legacy adoption. The forward plan now refuses that bundle
    /// before any write, so the manager cannot create an installation remove
    /// cannot invert.
    #[test]
    fn a_migration_that_replaces_another_package_is_refused_at_plan() {
        let fixture = Fixture::new("replaces");
        let _seams = fixture.install_seams();
        let mut other = bare_receipt("tweaks");
        other.version = "1.4.0".into();
        // A file the migration never touches, so removal must keep it and keep
        // the record that names it.
        let other_backup = fixture.paths.backups().join("tweaks/tweaks.conf");
        fs::create_dir_all(other_backup.parent().unwrap()).unwrap();
        write_file(&fixture.root, "/app/share/scourge/tweaks.conf", b"tweaks\n", 0o644);
        fs::write(&other_backup, b"tweaks\n").unwrap();
        other.files.push(crate::state::FileRecord {
            destination: "/app/share/scourge/tweaks.conf".into(),
            sha256: sha256_bytes(b"tweaks\n"),
            operation: "write".into(),
            prior_sha256: None,
            backup: Some(other_backup.to_string_lossy().to_string()),
        });
        other.save(&fixture.paths).unwrap();
        rewrite_manifest(&fixture.bundle, |manifest| {
            manifest["relations"]["replaces"] = json!([{"id": "tweaks", "range": ">=1.0.0"}]);
        });

        let before = fixture.machine_tree();
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request())
            .expect_err("the plan refuses a second replaced package");
        let text = error_text(&error);
        assert!(text.contains("migration-additional-replaces"), "{text}");
        assert!(text.contains("tweaks"), "{text}");
        assert_eq!(
            fixture.machine_tree(),
            before,
            "the refusal wrote something"
        );
        assert!(!fixture.marker().exists(), "the refused plan wrote a marker");
        assert!(Installed::load(&fixture.paths, PACKAGE).unwrap().is_none());
        assert!(
            Installed::load(&fixture.paths, "tweaks").unwrap().is_some(),
            "the refused plan removed the other package"
        );
        assert_eq!(
            fs::read(fixture.root.join("app/share/scourge/tweaks.conf")).unwrap(),
            b"tweaks\n"
        );
        assert!(other_backup.is_file(), "the refused plan pruned the backup");
    }

    /// Finding 8: the snapshot copies the patched host file, not the restore
    /// variant written over it. The preflight counts and bounds those bytes and
    /// the snapshot entry records them.
    #[test]
    fn the_capacity_preflight_counts_the_patched_host_file() {
        let mut fixture = Fixture::new("capacity-patched");
        let _seams = fixture.install_seams();
        // Patched bytes larger than the restore variant.
        let patched = vec![b'p'; 4096];
        write_file(&fixture.root, LEGACY_HOST_QML, &patched, 0o644);
        fixture.rewrite_catalog(|document| {
            document["packages"][0]["host_variants"][0]["patched_sha256"] =
                json!(sha256_bytes(&patched));
        });
        let planned = fixture.plan_dry();
        let migration = planned.migration.as_ref().expect("a migration plan");
        assert_eq!(migration.host_qml[0].patched_size, patched.len() as u64);
        assert_eq!(migration.host_qml[0].size, RESTORED_QML.len() as u64);

        let need = snapshot_need(&fixture.paths, migration).unwrap();
        // What counting the restore variant instead would have measured.
        let restore_only = need.bytes() - patched.len() as u64 + RESTORED_QML.len() as u64;
        assert!(need.bytes() > restore_only);

        // A budget that fits the restore variant but not the patched file is
        // refused: the preflight counts what the snapshot copies.
        let mut tight = gates();
        tight.limits.max_total_backup_bytes = restore_only;
        let before = fixture.machine_tree();
        let error = attempt(&fixture, &tight).unwrap_err();
        assert!(
            error_text(&error).contains("above max_total_backup_bytes"),
            "{error:#}"
        );
        assert_eq!(
            fixture.machine_tree(),
            before,
            "a refused preflight wrote something"
        );
        assert!(!fixture.marker().exists());

        // The patched file is bounded by the payload gate too.
        let mut bounded = gates();
        bounded.limits.max_payload_file_bytes = patched.len() as u64 - 1;
        let error = migrate_plan(&fixture.paths, &bounded, &fixture.request()).unwrap_err();
        assert!(
            error_text(&error).contains("above the payload gate limit"),
            "{error:#}"
        );

        // With room for both, the snapshot entry records the patched bytes.
        let receipt = fixture.apply(&planned).expect("the migration commits");
        assert_eq!(receipt.status, "ok");
        let installed = Installed::load(&fixture.paths, PACKAGE).unwrap().unwrap();
        let record = installed.migration.as_ref().expect("the migration record");
        let document: serde_json::Value = serde_json::from_slice(
            &fs::read(Path::new(&record.snapshot).join("snapshot.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(document["host_qml"][0]["size"], json!(patched.len()));
        assert_eq!(
            document["host_qml"][0]["sha256"],
            json!(sha256_bytes(&patched))
        );
    }

    // 5 — the host variant mapping, never a search.
    #[test]
    fn host_restore_needs_the_exact_variant() {
        // Unknown patched hash.
        let fixture = Fixture::new("host");
        write_file(&fixture.root, LEGACY_HOST_QML, b"unknown-patch\n", 0o644);
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(
            error_text(&error).contains("no host_variants[] entry maps"),
            "{error:#}"
        );

        // Wrong --restore-sha256: a confirmation, not a re-pin.
        let fixture = Fixture::new("host-wrong");
        let mut request = fixture.request();
        request.restore_sha256 = Some("c".repeat(64));
        let error = migrate_plan(&fixture.paths, &gates(), &request).unwrap_err();
        assert!(
            error_text(&error).contains("does not match the catalog"),
            "{error:#}"
        );

        // Missing restore source: no search, no fallback.
        fs::remove_file(&fixture.restore).unwrap();
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(error_text(&error).contains("never searches"), "{error:#}");

        // Restore bytes that do not match the pin.
        write_file(&fixture.root, RESTORE_SOURCE, b"restored-but-different\n", 0o644);
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        let text = error_text(&error);
        assert!(
            text.contains("refusing a partial restore")
                || text.contains("refusing to restore unverified bytes"),
            "{text}"
        );

        // A declared restore source that is a directory is not searched.
        let fixture = Fixture::new("host-dir");
        fs::remove_file(&fixture.restore).unwrap();
        fs::create_dir_all(&fixture.restore).unwrap();
        let error = migrate_plan(&fixture.paths, &gates(), &fixture.request()).unwrap_err();
        assert!(
            error_text(&error).contains("name the exact restore file"),
            "{error:#}"
        );

        // An owner copy named with --restore-source applies when it is the
        // declared file; the host path is still the platform constant.
        let fixture = Fixture::new("host-override");
        let _seams = fixture.install_seams();
        write_file(&fixture.root, "/media/usb/Advanced.qml", RESTORED_QML, 0o644);
        let mut request = fixture.approved();
        request.restore_source = Some("/media/usb/Advanced.qml".into());
        request.restore_sha256 = Some(sha256_bytes(RESTORED_QML));
        let planned = migrate_plan(&fixture.paths, &gates(), &request).unwrap();
        assert_eq!(
            planned.migration.as_ref().unwrap().host_qml[0].restore_source,
            "/media/usb/Advanced.qml"
        );
        let consent = Fixture::consent(&planned);
        migrate_apply(&fixture.paths, &gates(), &request, &consent).expect("the override applies");
        assert_eq!(fs::read(&fixture.host).unwrap(), RESTORED_QML);
    }

    // 6 — quiesce, snapshot and the capacity preflight.
    #[test]
    fn quiesce_and_preflight_stop_before_any_write() {
        let fixture = Fixture::new("quiesce");
        let _seams = fixture.install_seams();
        let before = fixture.machine_tree();

        // The declared port is open: the legacy writer is not quiesced.
        let listener = std::net::TcpListener::bind(("127.0.0.1", PROBE_PORT)).unwrap();
        let error = attempt(&fixture, &gates()).unwrap_err();
        assert!(
            error_text(&error).contains("still accepts connections"),
            "{error:#}"
        );
        drop(listener);
        assert_eq!(
            fixture.machine_tree(),
            before,
            "a failed quiesce wrote something"
        );
        assert!(!fixture.marker().exists());

        // The new unit cannot be started: the plan rolls back.
        fixture.set_restart_fails();
        let error = attempt(&fixture, &gates()).unwrap_err();
        assert!(
            error_text(&error).contains("did not become active"),
            "{error:#}"
        );
        assert_eq!(
            fixture.machine_tree(),
            before,
            "a failed start wrote something"
        );
        assert!(!fixture.marker().exists());

        // The snapshot cannot fit: the shortfall names itself, nothing is
        // written.
        fs::remove_file(fixture.seams.join("units/restart-fails")).unwrap();
        let mut tiny = gates();
        tiny.limits.max_total_backup_bytes = 1;
        let error = attempt(&fixture, &tiny).unwrap_err();
        assert!(
            error_text(&error).contains("above max_total_backup_bytes"),
            "{error:#}"
        );
        assert_eq!(
            fixture.machine_tree(),
            before,
            "a failed preflight wrote something"
        );
        assert!(!fixture.marker().exists());
    }

    // 7 — one journaled commit.
    #[test]
    fn commit_writes_the_plan_the_receipt_and_the_marker() {
        let fixture = Fixture::new("commit");
        let _seams = fixture.install_seams();
        fixture.legacy_unit_running();
        let planned = fixture.plan_dry();
        let receipt = fixture.apply(&planned).expect("the migration commits");
        assert_eq!(receipt.status, "ok");

        // Package files are installed.
        assert_eq!(
            fs::read(fixture.host_paths(PACKAGE_DAEMON)).unwrap(),
            NEW_DAEMON_BYTES
        );
        // The host variant is restored.
        assert_eq!(fs::read(&fixture.host).unwrap(), RESTORED_QML);
        // The exact legacy file is retired; the shared unit path carries the
        // package's bytes.
        assert!(!fixture.legacy_daemon.exists());
        assert_eq!(fs::read(&fixture.unit).unwrap(), NEW_UNIT_BYTES);
        // Owner data survives.
        assert!(fixture
            .host_paths("/rw_data/battery/state/owner.json")
            .exists());
        // The legacy unit is stopped and disabled, the new one is up.
        let log = fixture.systemctl_log();
        assert!(log.contains(&format!("stop {UNIT}")), "{log}");
        assert!(log.contains(&format!("disable {UNIT}")), "{log}");
        assert!(log.contains(&format!("enable {UNIT}")), "{log}");
        assert!(log.contains(&format!("restart {UNIT}")), "{log}");
        assert!(fixture.unit_active());
        assert!(fixture.unit_enabled());
        // The marker is written with the approved digest.
        let marker = fixture.marker();
        let text = fs::read_to_string(&marker).unwrap();
        assert!(
            text.contains(&format!("catalog_sha256={}", fixture.catalog_sha256)),
            "{text}"
        );
        assert!(text.contains(&format!("legacy_id={LEGACY_ID}")), "{text}");
        // The receipt, the migration record and the replaced legacy receipt.
        let installed = Installed::load(&fixture.paths, PACKAGE).unwrap().unwrap();
        assert!(installed.migration.is_some());
        assert_eq!(installed.replaced_receipts.len(), 1);
        // The transaction is complete and nothing is left pending.
        let txn = fixture.paths.transactions().join(&receipt.transaction);
        assert!(txn.join("complete").exists());
        assert!(crate::transaction::pending_transaction(&fixture.paths)
            .unwrap()
            .is_none());
        // Every journaled step reached a terminal state, and the migration
        // steps are in the journal.
        let journal = fs::read_to_string(txn.join("journal.jsonl")).unwrap();
        assert_eq!(
            journal.matches("\"status\":\"intent\"").count(),
            journal.matches("\"status\":\"applied\"").count(),
            "every journaled intent reached a terminal state"
        );
        assert!(!journal.contains("\"status\":\"rolled-back\""), "{journal}");
        assert!(journal.contains(LEGACY_HOST_QML), "{journal}");
        assert!(journal.contains(".scourge-battery-package"), "{journal}");
        assert!(journal.contains(LEGACY_DAEMON), "{journal}");
    }

    // 8 — the refresh is a Soft warning, never a fake success.
    #[test]
    fn home_ui_refresh_is_a_soft_warning_not_a_success_claim() {
        let fixture = Fixture::new("refresh");
        let _seams = fixture.install_seams();
        let planned = fixture.plan_dry();
        assert!(planned
            .system_steps
            .iter()
            .any(|step| step == STEP_HOME_UI_REFRESH));
        let receipt = fixture.apply(&planned).expect("the migration commits");
        assert_eq!(receipt.status, "ok");
        let soft = receipt.soft_warnings.join("; ");
        assert!(
            soft.contains("home-ui-refresh: AppLauncher is not running"),
            "{soft}"
        );
        // It runs after the commit: the warning is on the committed receipt and
        // the transaction is already complete, so it can never roll back.
        let committed: Receipt = serde_json::from_slice(
            &fs::read(
                fixture
                    .paths
                    .receipts()
                    .join(format!("{}.json", receipt.transaction)),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(
            committed.soft_warnings.join("; ").contains("home-ui-refresh"),
            "{:?}",
            committed.soft_warnings
        );
        assert!(fixture
            .paths
            .transactions()
            .join(&receipt.transaction)
            .join("complete")
            .exists());
        // The refresh never rolls the transaction back.
        assert!(fixture.marker().exists());
        assert_eq!(fs::read(&fixture.host).unwrap(), RESTORED_QML);
    }

    // 9 — failure inverts every mutation and restores the live state.
    #[test]
    fn failure_rolls_back_every_mutation_and_the_live_state() {
        let fixture = Fixture::new("rollback");
        let _seams = fixture.install_seams();
        fixture.legacy_unit_running();
        let planned = fixture.plan_dry();
        let consent = Fixture::consent(&planned);
        let before = fixture.machine_tree();
        // The new unit fails to become active: every file mutation has already
        // landed, so the rollback has to invert all of them.
        fixture.set_restart_fails();
        let error =
            migrate_apply(&fixture.paths, &gates(), &fixture.approved(), &consent).unwrap_err();
        assert!(
            error_text(&error).contains("did not become active"),
            "{error:#}"
        );
        assert!(
            !error_text(&error).contains("rollback incomplete"),
            "{error:#}"
        );
        // Files, host QML, legacy files and the marker are back.
        assert_eq!(
            fixture.machine_tree(),
            before,
            "the rollback did not restore the machine state"
        );
        assert_eq!(
            fs::read(&fixture.legacy_daemon).unwrap(),
            LEGACY_DAEMON_BYTES
        );
        assert_eq!(fs::read(&fixture.unit).unwrap(), LEGACY_UNIT_BYTES);
        assert_eq!(fs::read(&fixture.host).unwrap(), PATCHED_QML);
        assert!(!fixture.marker().exists());
        assert!(!fixture.host_paths(PACKAGE_DAEMON).exists());
        // The legacy service is running and enabled again.
        assert!(fixture.unit_active(), "{}", fixture.systemctl_log());
        assert!(fixture.unit_enabled(), "{}", fixture.systemctl_log());
        // Neither receipt exists: the legacy install was never adopted and the
        // package never installed.
        assert!(Installed::load(&fixture.paths, LEGACY_ID).unwrap().is_none());
        assert!(Installed::load(&fixture.paths, PACKAGE).unwrap().is_none());
        // The failure is reported, not silently swallowed.
        assert_eq!(last_receipt(&fixture.paths).status, "failed");
    }

    // 10 — stable codes, separate acceptance, stale state.
    #[test]
    fn warnings_are_stable_codes_accepted_separately() {
        let _env = crate::test_env::Env::lock();
        let fixture = Fixture::new("warnings");
        let planned = fixture.plan_dry();
        let codes: Vec<&str> = planned
            .warnings
            .iter()
            .map(|warning| warning.code.as_str())
            .collect();
        for expected in [
            crate::warnings::BUNDLE_UNSIGNED,
            crate::warnings::CATALOG_UNSIGNED,
            crate::warnings::MIGRATION_HOST_QML_RESTORE,
            crate::warnings::MIGRATION_LEGACY_SERVICE_STOP,
            crate::warnings::MIGRATION_LEGACY_FILES_RETIRE,
            crate::warnings::MIGRATION_PACKAGE_UI,
            crate::warnings::MIGRATION_OWNER_DATA_SNAPSHOT,
            crate::warnings::MIGRATION_MULTI_STEP,
        ] {
            assert!(
                codes.contains(&expected),
                "{expected} missing from {codes:?}"
            );
        }
        // The generic families are not duplicated into a migration plan.
        assert!(!codes.contains(&"package-ui"), "{codes:?}");
        assert!(!codes.contains(&"multi-step"), "{codes:?}");
        // Each family is one hard warning; the H1 set matches the destructive
        // ones and each still needs the typed confirmation.
        for warning in &planned.warnings {
            match warning.severity {
                crate::warnings::WarningSeverity::Soft => continue,
                crate::warnings::WarningSeverity::Hard => {}
            }
            match warning.code.as_str() {
                crate::warnings::MIGRATION_OWNER_DATA_SNAPSHOT
                | crate::warnings::MIGRATION_MULTI_STEP
                | "" => assert!(!warning.h1, "{} is not h1", warning.code),
                _ => assert!(warning.h1, "{} is not h1", warning.code),
            }
        }

        // A missing consent code fails and names the warning.
        let mut values = crate::warnings::acceptance_values(&planned.warnings);
        let missing = values.pop().unwrap();
        let partial = crate::warnings::consent_for(&planned.warnings, &values, true).unwrap();
        let error =
            crate::warnings::validate_accepted(&planned.warnings, &partial).unwrap_err();
        assert!(
            error_text(&error).contains("must be accepted separately"),
            "{missing}: {error:#}"
        );
        assert!(!values.contains(&missing), "{missing}");
        // An unknown code is not silently ignored.
        let mut bad = values.clone();
        bad.push("migration.not-a-code".into());
        let error = crate::warnings::consent_for(&planned.warnings, &bad, true).unwrap_err();
        assert!(
            error_text(&error).contains("unknown warning ID"),
            "{error:#}"
        );
        // Accepting every code without the boolean confirmation fails on the H1.
        let mut consent =
            crate::warnings::consent_for(&planned.warnings, &values, true).unwrap();
        let error = crate::warnings::validate_accepted(&planned.warnings, &consent).unwrap_err();
        assert!(
            error_text(&error).contains("must be accepted separately"),
            "{error:#}"
        );
        consent = Fixture::consent(&planned);
        crate::warnings::validate_accepted(&planned.warnings, &consent).unwrap();
    }

    #[test]
    fn stale_state_fails_the_plan_and_writes_nothing() {
        let fixture = Fixture::new("stale");
        let _seams = fixture.install_seams();
        let planned = fixture.plan_dry();
        let consent = Fixture::consent(&planned);
        let before = fixture.machine_tree();
        // Another package lands between plan and apply: the live-state identity
        // changes and the consent no longer describes the target.
        bare_receipt("tweaks").save(&fixture.paths).unwrap();
        let error =
            migrate_apply(&fixture.paths, &gates(), &fixture.approved(), &consent).unwrap_err();
        // A live-state change moves `consent_fp`, so the stale plan is reported
        // before any mutation and nothing is written.
        assert!(crate::transaction::is_stale_plan(&error), "{error:#}");
        assert!(
            error_text(&error).contains("consent fingerprint changed"),
            "{error:#}"
        );
        assert_eq!(
            fixture.machine_tree(),
            before,
            "a stale plan wrote something"
        );
        assert!(!fixture.marker().exists());
    }

    #[test]
    fn snapshot_names_stay_inside_the_snapshot() {
        assert_eq!(
            snapshot_name("/rw_data/battery/battery_daemon"),
            "rw_data_battery_battery_daemon"
        );
        assert!(!snapshot_name("/rw_data/../etc/passwd").contains(".."));
        assert!(!snapshot_name("/rw_data/x/../../etc/passwd").contains('/'));
    }

    #[test]
    fn marker_path_is_derived_from_the_package_id() {
        let root = unique("marker");
        let paths = Paths::for_test(&root);
        assert_eq!(
            marker_path(&paths, "battery").unwrap(),
            paths
                .host("/rw_data/battery/.scourge-battery-package")
                .unwrap()
        );
        assert!(marker_path(&paths, "..").is_err());
        assert!(marker_path(&paths, "a/b").is_err());
        assert!(marker_path(&paths, "").is_err());
    }
}
