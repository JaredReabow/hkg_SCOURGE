// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! The ordered inverse of an A2 migration: remove a package `migrate`
//! installed and put the legacy install back (docs/25 §4).
//!
//! Removal of a migrated package is **not** generic removal. The migrated
//! receipt records the legacy unit in `replaced_service_states`, so the
//! generic path would restore (start) a unit whose daemon the migration
//! deleted, fail the start, and roll the removal back — the package could
//! never be removed. The inverse is therefore one plan with one asserted
//! order:
//!
//! 1. stop the new unit and verify it is inactive, its declared port is
//!    closed and its declared process is gone,
//! 2. disable it and verify it is disabled,
//! 3. remove the package files, keeping owner data and the shared unit file,
//! 4. write the previous unit back from the migration snapshot (mode, owner
//!    and SMACK label taken from the snapshot copy),
//! 5. `daemon-reload`,
//! 6. write the patched host QML and the legacy QML/daemon/helpers back,
//! 7. revoke the migrated package's grant — its unit is already stopped — and
//!    issue the grant of the receipt being restored, the order the generic
//!    removal path uses, so a restored service never starts without the grant
//!    it runs under; then enable and start the legacy unit when the migration
//!    captured it enabled and active, never before its bytes and its grant are
//!    back,
//! 8. restore the legacy receipt the migration replaced, remove the migration
//!    marker, publish the registry and layout.
//!
//! Restoring an **additional** replaced package is not implemented. A bundle
//! `replaces` edge merges another installed package's receipt into the migrated
//! one, and the inverse restores bytes only for the legacy install; replaying
//! that receipt would leave it pointing at files, a unit and a service state
//! nothing put back. A migrated receipt that retains one is therefore refused
//! at plan time (WIP, docs/25 §4.2) and stays installed, instead of being
//! removed through a path that would corrupt the state it restored.
//!
//! The plan is the consent document: the migration id, the snapshot digest,
//! the exact files it removes and restores, the captured service state and
//! every receipt it restores all enter [`Plan::canonical_bytes`]. A changed
//! host QML, snapshot, service or registry is a different `consent_fp`, so a
//! stale approval is refused before the first write instead of being
//! inherited. Every one of those mismatches is reported as
//! [`crate::transaction::stale_plan`], which both surfaces map to
//! `409 stale_plan`.

use crate::adopt;
use crate::gates::Gates;
use crate::migrate::{self, MigrationSnapshot, SnapshotRestore};
use crate::manifest::ServiceSpec;
use crate::state::{Installed, MigrationRecord, OwnerLinkRecord, Paths, TRUST_MANAGER};
use crate::transaction::{stale_plan, Expected, Mutation, Plan, ServicePriorState};
use crate::util::{sha256_bytes, sha256_file, validate_destination};
use crate::warnings::{
    AcceptedWarning, Consent, PlanKind, PlanWarning, RemoveMigrationFacts, WarningFacts,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

/// Mutation descriptions. They are the executor's phase boundaries: everything
/// up to the first [`STEP_RESTORE_UNIT`] is step 3, the unit write is step 4,
/// `daemon-reload` is step 5, and everything from [`STEP_RESTORE_FILE`] on is
/// step 6. They are also kept out of the migrated package's file inventory.
pub const STEP_REMOVE_FILE: &str = "remove-migrated: remove package file";
pub const STEP_RESTORE_UNIT: &str = "remove-migrated: restore legacy unit";
pub const STEP_RESTORE_FILE: &str = "remove-migrated: restore legacy file";

/// The platform step the commit runs again after the host QML is back.
pub const STEP_HOME_UI_REFRESH: &str = crate::migrate::STEP_HOME_UI_REFRESH;

/// A removal request as both surfaces build it. The CLI fills it from flags and
/// `POST /remove` from its JSON body, so the plan and the consent a client sees
/// are the same document.
#[derive(Debug, Clone, Default)]
pub struct RemoveRequest {
    pub package: String,
    /// The owner's explicit consent to remove a receipt whose recorded trust
    /// decision is `unsigned`.
    pub allow_unsigned: bool,
    pub approve: bool,
}

impl RemoveRequest {
    pub fn for_package(package: &str) -> RemoveRequest {
        RemoveRequest {
            package: package.to_string(),
            ..RemoveRequest::default()
        }
    }
}

/// One package file the inverse removes. `sha256` is the hash the receipt
/// recorded, so a drifted file stops the removal instead of being deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveFileFact {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub mode: u32,
}

/// One receipt the inverse writes back, as the plan consents to it. A
/// migration replaces the legacy install and may replace further installed
/// packages through its bundle's `replaces` edges; every one of those receipts
/// is retained in the migrated receipt and restored by the commit.
///
/// `sha256` is the digest of the receipt document, so a receipt edited between
/// the dry run and the commit is a different fingerprint and a stale plan,
/// never an inherited acceptance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplacedReceiptFact {
    pub id: String,
    pub provenance: String,
    pub legacy_id: String,
    pub adoption_backup: Option<String>,
    pub sha256: String,
}

impl ReplacedReceiptFact {
    fn of(receipt: &Installed) -> Result<ReplacedReceiptFact> {
        Ok(ReplacedReceiptFact {
            id: receipt.id.clone(),
            provenance: receipt.provenance.clone(),
            legacy_id: receipt.legacy_id.clone(),
            adoption_backup: receipt.adoption_backup.clone(),
            sha256: hash_receipt(receipt)?,
        })
    }
}

fn hash_receipt(receipt: &Installed) -> Result<String> {
    Ok(sha256_bytes(&serde_json::to_vec(receipt)?))
}

/// A restore point that is gone or unreadable is a stale plan, not a plain
/// error: `migrate`'s verifiers report a missing snapshot as an ordinary
/// failure, while both removal surfaces promise `409 stale_plan` for a basis
/// file that changed or disappeared. The original chain stays in the message,
/// so the owner sees what stopped the removal. An error that is already a stale
/// plan keeps its own wording.
fn restore_point(error: anyhow::Error, package: &str) -> anyhow::Error {
    if crate::transaction::is_stale_plan(&error) {
        return error;
    }
    stale_plan(format!(
        "the restore point of {package} is no longer the one the plan verified: {error:#}; \
         re-plan the removal"
    ))
}

/// Everything the consent covers about the inverse. It is part of
/// [`Plan::canonical_bytes`], so the snapshot digest, the restored files, the
/// captured service state and every restored receipt are all inside
/// `plan_sha256` and `consent_fp`: a rewritten snapshot or a changed host file
/// is a different fingerprint, never an inherited acceptance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanRemoveMigrated {
    /// The migrated package being removed.
    pub package: String,
    /// The catalogued legacy install being restored.
    pub legacy_id: String,
    pub set_id: String,
    pub catalog_sha256: String,
    /// Host path of the migration snapshot and the digest of its
    /// `snapshot.json`. The digest is what the dry run prints.
    pub snapshot: String,
    pub snapshot_sha256: String,
    /// The legacy unit restored in step 4, and its captured state (step 7).
    pub service: String,
    pub service_active: bool,
    pub service_enabled: Option<bool>,
    /// The declared legacy probe re-verified after the stop (step 1).
    pub probe_port: Option<u16>,
    pub probe_process: Option<String>,
    /// Package files removed in step 3, in plan order.
    pub retire: Vec<RemoveFileFact>,
    /// The unit file written back in step 4.
    pub unit: Option<SnapshotRestore>,
    /// The patched host QML and legacy files written back in step 6.
    pub restore: Vec<SnapshotRestore>,
    /// Owner data listed and preserved, never deleted.
    pub owner_data: Vec<String>,
    /// Owner links carried by the snapshot; recreated if missing.
    pub owner_links: Vec<OwnerLinkRecord>,
    /// The legacy receipt restored by the commit (the first entry of
    /// `receipts`, kept as its own field because it is the one the inverse is
    /// named after).
    pub receipt: String,
    /// The receipts the commit writes back: exactly the legacy adoption this
    /// migration restored. A migration that also declared `replaces` for
    /// another installed package is refused at plan time, because restoring
    /// that package needs its files, its unit and its service state, which is
    /// deferred (WIP, docs/25 §4.2).
    pub receipts: Vec<ReplacedReceiptFact>,
    /// The captured service state of the units the replacement retired,
    /// excluding the legacy unit: that one is restored in step 7 from the
    /// snapshot, which is cross-checked against this list. Empty on the shipped
    /// path, because a second replaced package is refused at plan time.
    pub service_states: Vec<ServicePriorState>,
    /// Contract path of the marker the commit removes.
    pub marker: String,
    /// True when the receipt's trust decision is not a verified signature.
    pub unsigned: bool,
}

/// The dry-run document. The CLI (`--json`) and `POST /remove` return the same
/// shape, so a client cannot see a different plan than the one it approves.
#[derive(Debug, Serialize)]
pub struct RemoveMigratedView<'a> {
    pub status: &'static str,
    pub package: &'a str,
    pub migration_id: &'a str,
    pub legacy_id: &'a str,
    pub set_id: &'a str,
    pub snapshot: &'a str,
    pub snapshot_sha256: &'a str,
    pub plan_id: &'a str,
    pub plan_sha256: &'a str,
    pub consent_fp: &'a str,
    pub registry_rev: u64,
    pub trust: &'a str,
    pub warnings: &'a [PlanWarning],
    pub accept_required: Vec<String>,
    pub accepted_warnings: Vec<AcceptedWarning>,
    pub service: &'a str,
    pub service_active: bool,
    pub service_enabled: Option<bool>,
    pub remove: &'a [RemoveFileFact],
    pub restore: &'a [SnapshotRestore],
    /// The legacy unit file rewritten in step 4: its path, the verified
    /// snapshot copy, hash, size, mode and owner. It is part of the plan's
    /// canonical bytes, so the fingerprint covers it.
    pub unit: Option<&'a SnapshotRestore>,
    /// The captured state of the units the replacement retired, replayed in
    /// step 7 after the legacy unit.
    pub service_states: &'a [ServicePriorState],
    pub owner_data: &'a [String],
    pub receipt: &'a str,
    /// Every receipt the commit writes back, the legacy one first.
    pub receipts: &'a [ReplacedReceiptFact],
    pub marker: &'a str,
    pub system_steps: &'a [String],
}

/// The inverse facts of one plan, or a named error when the plan is not the
/// inverted removal. The executor never infers them from mutations.
pub fn facts(plan: &Plan) -> Result<&PlanRemoveMigrated> {
    plan.remove_migration.as_ref().ok_or_else(|| {
        anyhow::anyhow!(
            "{} is not a migrated-removal plan; the ordered inverse only runs on its own plan",
            plan.id
        )
    })
}

fn under_prefix(path: &str, prefix: &str) -> bool {
    let prefix = prefix.trim_end_matches('/');
    path == prefix || path.starts_with(&format!("{prefix}/"))
}

/// True when `path` is owner data: under a directory the migration listed, or
/// under the package's own data directory. Owner data is listed and preserved,
/// never removed and never hash-gated.
fn is_owner_data(path: &str, package: &str, owner_data: &[String]) -> bool {
    owner_data
        .iter()
        .any(|root| under_prefix(path, root))
        || under_prefix(path, &format!("/rw_data/{package}"))
}

/// The retained legacy receipt this migration replaced, and every other receipt
/// the migration merged in.
///
/// The legacy receipt is the restore point, and it is verified on its own: its
/// `adoption_backup` must be a present directory and every `files[].backup` must
/// be inside it, present and readable. It is deliberately **not** compared with
/// the migration snapshot: a migration that reuses an A1 adoption keeps the
/// adoption's own snapshot byte for byte (docs/25 §4), which is a different
/// directory from the one this transaction wrote. A synthesised legacy receipt
/// names the migration snapshot, so both shapes pass this check and neither is
/// privileged.
fn retained_legacy_receipt(installed: &Installed, record: &MigrationRecord) -> Result<Installed> {
    let matches: Vec<&Installed> = installed
        .replaced_receipts
        .iter()
        .filter(|receipt| is_restored_legacy_adoption(receipt, record))
        .collect();
    let receipt = match matches.as_slice() {
        [receipt] => (*receipt).clone(),
        [] => bail!(
            "receipt {} records a migration of legacy install {} but retains no receipt for it; \
             the restore point is gone",
            installed.id,
            record.legacy_id
        ),
        _ => bail!(
            "receipt {} retains {} receipts for legacy install {}; refusing to pick one",
            installed.id,
            matches.len(),
            record.legacy_id
        ),
    };
    migrate::verify_adoption_snapshot(&receipt, "remove")
        .map_err(|error| restore_point(error, &receipt.id))
        .with_context(|| format!("the retained receipt for {} is not restorable", record.legacy_id))?;
    Ok(receipt)
}

/// True when `receipt` is the legacy adoption this migration restored: the one
/// receipt the inverse is able to put back.
fn is_restored_legacy_adoption(receipt: &Installed, record: &MigrationRecord) -> bool {
    receipt.provenance == "legacy-adopted" && receipt.legacy_id == record.legacy_id
}

/// Refuse a migrated receipt that retained more than the one legacy adoption
/// the inverse restores.
///
/// A migration bundle may declare `replaces` for another installed package, and
/// the migrated receipt merges that package's receipt into `replaced_receipts`.
/// The inverse restores bytes only for the legacy install, so writing the other
/// receipt back would leave it pointing at files, a unit and a captured service
/// state nothing put back. Restoring those is deferred (WIP, docs/25 §4.2);
/// until then the plan refuses here, before anything is written, and the
/// package stays installed.
///
/// A receipt that retains no legacy adoption at all is left to
/// [`retained_legacy_receipt`], which reports the missing restore point instead
/// of a deferred capability.
fn refuse_additional_replaced(installed: &Installed, record: &MigrationRecord) -> Result<()> {
    if !installed
        .replaced_receipts
        .iter()
        .any(|receipt| is_restored_legacy_adoption(receipt, record))
    {
        return Ok(());
    }
    let extra: Vec<&str> = installed
        .replaced_receipts
        .iter()
        .filter(|receipt| !is_restored_legacy_adoption(receipt, record))
        .map(|receipt| receipt.id.as_str())
        .collect();
    if extra.is_empty() {
        return Ok(());
    }
    bail!(
        "receipt {} also replaced {}; restoring additional replaced packages is not implemented, \
         so removing it would restore the legacy install without their files, units and captured \
         service state. {} stays installed",
        installed.id,
        extra.join(", "),
        installed.id
    );
}

/// Every receipt the inverse restores, the legacy one first and then the rest
/// in the order the migrated receipt retained them. [`refuse_additional_replaced`]
/// has already refused a receipt that retained anything but the one legacy
/// adoption, so the shipped path restores exactly one; the list stays a `Vec`
/// so the deferred capability has one place to grow into.
fn receipts_to_restore(installed: &Installed, record: &MigrationRecord) -> Result<Vec<Installed>> {
    let legacy = retained_legacy_receipt(installed, record)?;
    let mut out = vec![legacy.clone()];
    for receipt in &installed.replaced_receipts {
        if receipt.id == legacy.id && receipt.provenance == legacy.provenance {
            continue;
        }
        out.push(receipt.clone());
    }
    Ok(out)
}

/// The captured service state of every unit the replacement retired, minus the
/// legacy unit: step 7 restores that one from the snapshot, which is
/// cross-checked against the same list. A retained state with no unit is a
/// rewritten record.
fn replaced_service_states(
    installed: &Installed,
    legacy_service: &str,
) -> Result<Vec<ServicePriorState>> {
    let mut out = Vec::new();
    for state in &installed.replaced_service_states {
        adopt::validate_service_unit(&state.unit)?;
        adopt::reject_reserved_service(&state.unit)?;
        if state.unit == legacy_service {
            continue;
        }
        out.push(state.clone());
    }
    Ok(out)
}

/// Every receipt an approved inverse plan restores, the legacy one first. The
/// executor re-reads them under the lock instead of trusting the plan, so a
/// receipt planted or edited between the plan and the commit is a stop: the
/// plan carries each receipt's digest and this re-derives it.
pub fn restored_receipts(paths: &Paths, inverse: &PlanRemoveMigrated) -> Result<Vec<Installed>> {
    let installed = Installed::load(paths, &inverse.package)?
        .ok_or_else(|| anyhow::anyhow!("package {} is not installed", inverse.package))?;
    let record = installed.migration.as_ref().ok_or_else(|| {
        stale_plan(format!(
            "package {} no longer records a migration; re-plan the removal",
            inverse.package
        ))
    })?;
    if record.legacy_id != inverse.legacy_id {
        return Err(stale_plan(format!(
            "package {} now records a migration of {}, the approved plan restores {}; re-plan the \
             removal",
            inverse.package,
            record.legacy_id,
            inverse.legacy_id
        )));
    }
    let receipts = receipts_to_restore(&installed, record)?;
    let legacy = receipts
        .first()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("the inverse plan restores no receipt"))?;
    if legacy.id != inverse.receipt {
        return Err(stale_plan(format!(
            "the retained receipt for {} is {}, the approved plan restores {}; re-plan the removal",
            inverse.legacy_id,
            legacy.id,
            inverse.receipt
        )));
    }
    let mut facts = Vec::new();
    for receipt in &receipts {
        // The commit writes each receipt back under its own id. That id is free
        // when the migration retired it, and it is the migrated package's own
        // id when the migration retained an adoption. Anything else live there
        // is a package the inverse would silently overwrite.
        if receipt.id != inverse.package {
            if let Some(live) = Installed::load(paths, &receipt.id)? {
                if hash_receipt(&live)? != hash_receipt(receipt)? {
                    bail!(
                        "package {} is installed, and restoring {} would replace it; remove it first",
                        live.id,
                        receipt.id
                    );
                }
            }
        }
        facts.push(ReplacedReceiptFact::of(receipt)?);
    }
    if facts != inverse.receipts {
        return Err(stale_plan(format!(
            "the receipts {} restores changed since the plan was approved; re-plan the removal",
            inverse.package
        )));
    }
    Ok(receipts)
}

/// The captured service state the snapshot recorded, cross-checked against the
/// receipt's `replaced_service_states`. The two are written from the same
/// capture; a disagreement is a rewritten record, so the inverse stops. A
/// missing entry is the same class of rewrite: without it the snapshot's values
/// would be replayed unchecked, so it fails closed instead of being trusted.
fn captured_service_state(
    installed: &Installed,
    snapshot: &MigrationSnapshot,
) -> Result<(bool, Option<bool>)> {
    if snapshot.service.is_empty() {
        return Ok((false, None));
    }
    let state = installed
        .replaced_service_states
        .iter()
        .find(|state| state.unit == snapshot.service)
        .ok_or_else(|| {
            stale_plan(format!(
                "the receipt records no captured state for {}, which the migration snapshot says \
                 it changed; the receipt was rewritten, re-plan the removal",
                snapshot.service
            ))
        })?;
    if let Some(active) = state.active {
        if active != snapshot.service_active {
            return Err(stale_plan(format!(
                "the receipt records {} active={}, the snapshot records {}; refusing to restore a \
                 state the owner did not approve",
                snapshot.service, active, snapshot.service_active
            )));
        }
    }
    if let (Some(enabled), Some(snapshot_enabled)) = (state.enabled, snapshot.service_enabled) {
        if enabled != snapshot_enabled {
            return Err(stale_plan(format!(
                "the receipt records {} enabled={}, the snapshot records {}; refusing to restore a \
                 state the owner did not approve",
                snapshot.service, enabled, snapshot_enabled
            )));
        }
    }
    Ok((snapshot.service_active, snapshot.service_enabled))
}

/// Cross-check the snapshot document against the receipts it restores.
///
/// [`migrate::verify_snapshot`] proves every entry it *finds* still matches its
/// copy, but the document's lists are what decide which files are restored: an
/// entry deleted from `snapshot.json` would leave a legacy file neither retired
/// nor written back, and the inverse would commit with the legacy install
/// incomplete. The expected set is therefore the retained receipt's own `files`
/// plus the migration record's host variants, and the two must agree exactly in
/// both directions. A missing entry and an extra one both fail closed.
fn cross_check_snapshot(
    legacy: &Installed,
    snapshot: &MigrationSnapshot,
    record: &MigrationRecord,
) -> Result<()> {
    for file in &legacy.files {
        let entry = snapshot
            .managed
            .iter()
            .find(|entry| entry.path == file.destination)
            .ok_or_else(|| {
                stale_plan(format!(
                    "the migration snapshot does not describe legacy file {}, which the retained \
                     receipt for {} records; the snapshot was rewritten",
                    file.destination, legacy.id
                ))
            })?;
        if entry.sha256 != file.sha256 {
            return Err(stale_plan(format!(
                "the migration snapshot holds {} for legacy file {}, the retained receipt for {} \
                 records {}; refusing to restore bytes the owner did not approve",
                entry.sha256, file.destination, legacy.id, file.sha256
            )));
        }
    }
    for entry in &snapshot.managed {
        if !legacy.files.iter().any(|file| file.destination == entry.path) {
            return Err(stale_plan(format!(
                "the migration snapshot describes {}, which the retained receipt for {} does not \
                 record; refusing to restore an unapproved file",
                entry.path, legacy.id
            )));
        }
    }
    for entry in &snapshot.host_qml {
        if !record.host_qml.iter().any(|variant| variant.path == entry.path) {
            return Err(stale_plan(format!(
                "the migration snapshot holds host QML {}, the migration record describes no such \
                 restore",
                entry.path
            )));
        }
    }
    Ok(())
}

/// Build the inverted-removal plan: load the receipt and its migration record,
/// verify the retained legacy receipt and every byte of the snapshot, then lay
/// the mutations out in the one order the executor asserts.
pub fn plan(paths: &Paths, gates: &Gates, request: &RemoveRequest) -> Result<Plan> {
    if request.package.is_empty() {
        bail!("remove names the migrated package to remove");
    }
    let installed = Installed::load(paths, &request.package)?
        .ok_or_else(|| anyhow::anyhow!("package {} is not installed", request.package))?;
    if installed.protected || !installed.removable {
        bail!(
            "{} is a protected platform package; removal is not supported",
            installed.id
        );
    }
    crate::transaction::ensure_no_installed_dependents(paths, &installed)?;
    let record = installed.migration.as_ref().ok_or_else(|| {
        anyhow::anyhow!(
            "package {} was not installed by `migrate`; an ordinary removal keeps its own path",
            installed.id
        )
    })?;
    if record.id != installed.id {
        bail!(
            "the migration record names package {}, the receipt is {}; refusing to guess which \
             package the inverse removes",
            record.id,
            installed.id
        );
    }
    if record.legacy_id.is_empty() {
        bail!(
            "receipt {} records a migration with no legacy id; there is nothing to restore",
            installed.id
        );
    }
    // One legacy install is all the inverse restores, so a receipt that merged
    // another replaced package in is refused before a plan exists.
    refuse_additional_replaced(&installed, record)?;
    let trust = if installed.trust.is_empty() {
        crate::state::TRUST_UNKNOWN
    } else {
        installed.trust.as_str()
    };
    let unsigned = trust == "unsigned";
    if unsigned && !request.allow_unsigned {
        bail!(
            "{} was installed without a verified signature (trust `unsigned`); pass \
             --allow-unsigned to remove it",
            installed.id
        );
    }
    // The receipt the inverse restores. [`refuse_additional_replaced`] has
    // already refused any other retained package, so this is the one legacy
    // adoption the snapshot and the service state describe.
    let receipts = receipts_to_restore(&installed, record)?;
    let legacy = receipts
        .first()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("receipt {} retains no receipt to restore", installed.id))?;
    let snapshot =
        migrate::verify_snapshot(record).map_err(|error| restore_point(error, &installed.id))?;
    // The snapshot document lists the files to restore, so an entry deleted
    // from it would pass `verify_snapshot` and leave a legacy file missing.
    cross_check_snapshot(&legacy, &snapshot, record)?;

    // A catalogued unit is only ever stopped, restored and re-started through
    // the same name gate adoption and migration apply: a receipt edited on disk
    // must not hand the inverse a reserved manager unit.
    adopt::validate_service_unit(&snapshot.service)?;
    adopt::reject_reserved_service(&snapshot.service)?;
    let (service_active, service_enabled) = captured_service_state(&installed, &snapshot)?;
    let service_states = replaced_service_states(&installed, &snapshot.service)?;

    let unit = snapshot.unit_file(&snapshot.service).cloned();
    if !snapshot.service.is_empty() && unit.is_none() {
        bail!(
            "the migration snapshot holds no file named {}; the legacy unit cannot be restored",
            snapshot.service
        );
    }
    let unit_path = unit.as_ref().map(|entry| entry.path.clone());

    // Step 3: the package's own files, minus owner data and every path the
    // snapshot also holds. A shared path — the unit the legacy and the package
    // installs both own, or any other file the migration replaced by a write
    // instead of a delete — is restored from the snapshot instead of being
    // deleted first, so the device never has a moment with neither file.
    let snapshotted: std::collections::HashSet<&str> = snapshot
        .managed
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    let mut retire = Vec::new();
    let mut shared = Vec::new();
    // The package's own hash for every shared path. The live file there may
    // still hold these bytes, and the restore step accepts them: a shared path
    // is written back from the snapshot, so it is never a drift.
    let mut shared_package_bytes: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for file in &installed.files {
        validate_destination(&file.destination)?;
        // A `retire` or `restore-replaced` record describes a file this package
        // replaced: the replacement already removed it or wrote the prior layer
        // back. It belongs to the replaced package's receipt, which the commit
        // restores, so the inverse never deletes or restores it again.
        if file.operation == "retire" || file.operation == "restore-replaced" {
            continue;
        }
        if is_owner_data(&file.destination, &installed.id, &snapshot.owner_data) {
            continue;
        }
        if snapshotted.contains(file.destination.as_str()) {
            shared.push(file.destination.clone());
            shared_package_bytes.insert(file.destination.clone(), file.sha256.clone());
            continue;
        }
        let host = paths.host(&file.destination)?;
        // The receipt's inventory is part of the live state the plan was
        // approved against: a file that is gone is a stale plan, not a plain
        // failure, on both surfaces.
        let meta = match fs::symlink_metadata(&host) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(stale_plan(format!(
                    "package file {} is missing; the receipt no longer describes the live state \
                     the removal was approved against; re-plan the removal",
                    file.destination
                )))
            }
            Err(error) => return Err(error).context(file.destination.clone()),
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            bail!("{} is not a regular file; refusing to remove", file.destination);
        }
        let current = sha256_file(&host)?;
        if current != file.sha256 {
            return Err(stale_plan(format!(
                "{} has drifted (want {}, got {current}); refusing to remove",
                file.destination, file.sha256
            )));
        }
        retire.push(RemoveFileFact {
            path: file.destination.clone(),
            sha256: current,
            size: meta.len(),
            mode: meta.mode() & 0o7777,
        });
    }
    // Every shared path is restored from the snapshot; the unit is the one the
    // plan restores before `daemon-reload`. More than one file at that path
    // would make the order ambiguous.
    let unit_shares = shared
        .iter()
        .filter(|path| Some(*path) == unit_path.as_ref())
        .count();
    if unit_shares > 1 {
        bail!("the receipt names {unit_shares} files at the legacy unit path; refusing to remove");
    }

    // Step 6: the patched host QML first, then the legacy QML/daemon/helpers.
    let mut restore = Vec::new();
    for entry in &snapshot.host_qml {
        let host = paths.host(&entry.path)?;
        // A host file the migration restored and the inverse overwrites is a
        // basis file: missing is the same class as changed, a stale plan.
        let current = match fs::symlink_metadata(&host) {
            Ok(_) => sha256_file(&host)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(stale_plan(format!(
                    "host QML {} is missing; the migration restored it and the inverse writes the \
                     patched bytes back over it; re-plan the removal",
                    entry.path
                )))
            }
            Err(error) => return Err(error).context(entry.path.clone()),
        };
        let expected = record
            .host_qml
            .iter()
            .find(|variant| variant.path == entry.path)
            .map(|variant| variant.restore_sha256.clone())
            .ok_or_else(|| {
                stale_plan(format!(
                    "the migration snapshot holds host QML {}, the migration record describes no \
                     such restore; re-plan the removal",
                    entry.path
                ))
            })?;
        if current != expected {
            return Err(stale_plan(format!(
                "host QML {} has sha256 {current}, the migration restored {expected}; refusing to \
                 overwrite a host file that changed after the migration",
                entry.path
            )));
        }
        restore.push(entry.clone());
    }
    for entry in &snapshot.managed {
        let host = paths.host(&entry.path)?;
        match fs::symlink_metadata(&host) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    bail!(
                        "legacy file {} exists and is not a regular file; refusing to overwrite it",
                        entry.path
                    );
                }
                // A shared path is restored from the snapshot, so the live file
                // may hold either the recorded prior bytes or the package's own
                // bytes — the migration replaced the legacy file by writing the
                // package file at the same path, and `remove` deletes exactly
                // those. Anything else is a file neither install approved.
                let current = sha256_file(&host)?;
                let package_bytes = shared_package_bytes
                    .get(&entry.path)
                    .is_some_and(|hash| *hash == current);
                if current != entry.sha256 && !package_bytes {
                    return Err(stale_plan(format!(
                        "legacy file {} exists with sha256 {current}, the snapshot holds {}; \
                         refusing to overwrite bytes the owner did not approve",
                        entry.path, entry.sha256
                    )));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context(entry.path.clone()),
        }
        if Some(&entry.path) == unit_path.as_ref() {
            // The unit is written in plan step 4, before `daemon-reload`; it is
            // validated here with the same rule as every other shared path.
            continue;
        }
        restore.push(entry.clone());
    }

    let marker = migrate::marker_contract_path(&installed.id)?;
    let mut mutations: Vec<Mutation> = Vec::new();
    for file in &retire {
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
            description: format!("{STEP_REMOVE_FILE} {}", file.path),
            remove: true,
        });
    }
    if let Some(entry) = unit.as_ref() {
        mutations.push(snapshot_mutation(paths, entry, STEP_RESTORE_UNIT)?);
    }
    for entry in &restore {
        mutations.push(snapshot_mutation(paths, entry, STEP_RESTORE_FILE)?);
    }
    let mut destinations = std::collections::HashSet::new();
    for mutation in &mutations {
        if !destinations.insert(mutation.destination.clone()) {
            bail!(
                "the inverse plan names {} twice; the receipt and the snapshot disagree about who \
                 owns it",
                mutation.destination
            );
        }
    }

    // The recorded trust decision is the whole trust input: the inverse has no
    // bundle to verify, so `unsigned` is a disclosure about the install.
    let unsigned_warning = !trust.starts_with("signed:") && trust != TRUST_MANAGER;
    let facts = WarningFacts {
        plan_kind: PlanKind::Remove,
        unsigned_bundle: unsigned_warning,
        remove_migration: Some(RemoveMigrationFacts {
            legacy_id: record.legacy_id.clone(),
            host_qml: snapshot
                .host_qml
                .iter()
                .map(|entry| entry.path.clone())
                .collect(),
            legacy_service: snapshot.service.clone(),
            legacy_files: snapshot
                .managed
                .iter()
                .map(|entry| entry.path.clone())
                .collect(),
            owner_data: snapshot.owner_data.clone(),
            receipt: legacy.id.clone(),
            receipts: receipts.iter().map(|receipt| receipt.id.clone()).collect(),
            marker: marker.clone(),
        }),
        ..WarningFacts::default()
    };

    let mut notes = vec![format!(
        "ordered inverse of the migration of legacy install {} (set {}), catalog sha256 {}",
        record.legacy_id, record.set_id, record.catalog_sha256
    )];
    for path in &shared {
        notes.push(format!(
            "{path} is shared by both installs: it is written back from the snapshot, \
             not deleted first"
        ));
    }
    for receipt in &receipts {
        if receipt.id != legacy.id {
            notes.push(format!(
                "restores the receipt of {0}, which the migration also replaced ({} {1})",
                receipt.id, receipt.provenance
            ));
        }
    }
    let receipt_facts: Vec<ReplacedReceiptFact> = receipts
        .iter()
        .map(ReplacedReceiptFact::of)
        .collect::<Result<_>>()?;
    let mut plan = Plan {
        id: installed.id.clone(),
        version: installed.version.clone(),
        display_name: installed.display_name.clone(),
        manifest_sha256: installed.manifest_sha256.clone(),
        protected: false,
        removable: true,
        requires_reboot: installed.requires_reboot,
        provenance: "remove-migrated".into(),
        mutations,
        directories: Vec::new(),
        services: installed
            .services
            .iter()
            .map(|unit| ServiceSpec {
                unit: unit.clone(),
                enable: true,
                start: None,
                runtime_control: false,
                listen: Vec::new(),
            })
            .collect(),
        operations: Vec::new(),
        notes,
        micom: Vec::new(),
        schema: 1,
        lineage: installed.lineage.clone(),
        scope: installed.scope.clone(),
        provides: Vec::new(),
        requires: Vec::new(),
        conflicts: Vec::new(),
        replaces: Vec::new(),
        replace_specs: Vec::new(),
        // The inverse stops and disables the new units itself, in the order
        // docs/25 records; `retire_services` stays empty so no generic
        // service step can reorder it.
        retire_services: Vec::new(),
        tiles: Vec::new(),
        contributions: Vec::new(),
        limits: gates.limits.clone(),
        system_steps: vec![STEP_HOME_UI_REFRESH.into()],
        warnings: crate::warnings::build(&facts),
        firmware: String::new(),
        bundle_sha256: installed.manifest_sha256.clone(),
        // A removal reports the removed package's own trust decision, so the
        // receipt never upgrades an unsigned install to a manager-owned one.
        trust_decision: trust.to_string(),
        source: installed.source.clone(),
        registry_rev: 0,
        live_state: String::new(),
        plan_sha256: String::new(),
        plan_id: String::new(),
        consent_fp: String::new(),
        migration: None,
        remove_migration: Some(PlanRemoveMigrated {
            package: installed.id.clone(),
            legacy_id: record.legacy_id.clone(),
            set_id: record.set_id.clone(),
            catalog_sha256: record.catalog_sha256.clone(),
            snapshot: record.snapshot.clone(),
            snapshot_sha256: snapshot.document_sha256.clone(),
            service: snapshot.service.clone(),
            service_active,
            service_enabled,
            probe_port: record.service_probe.as_ref().and_then(|probe| probe.port),
            probe_process: record
                .service_probe
                .as_ref()
                .and_then(|probe| probe.process.clone()),
            retire: retire.clone(),
            unit: unit.clone(),
            restore: restore.clone(),
            owner_data: snapshot.owner_data.clone(),
            owner_links: snapshot.owner_links.clone(),
            receipt: legacy.id.clone(),
            receipts: receipt_facts,
            service_states,
            marker,
            unsigned: facts.unsigned_bundle,
        }),
    };
    plan.reseal(paths)?;
    Ok(plan)
}

fn snapshot_mutation(
    paths: &Paths,
    entry: &SnapshotRestore,
    section: &str,
) -> Result<Mutation> {
    let data = fs::read(&entry.copy).map_err(|error| {
        stale_plan(format!(
            "the snapshot copy {} cannot be read ({error}); the restore point is no longer the \
             one the plan verified; re-plan the removal",
            entry.copy
        ))
    })?;
    if data.len() as u64 != entry.size {
        return Err(stale_plan(format!(
            "snapshot copy {} is {} bytes, the plan counted {}",
            entry.copy,
            data.len(),
            entry.size
        )));
    }
    // The expectation is the live byte hash, so a file that changes between
    // the plan and the commit is a stop: the executor compares them again
    // under the lock, and `expected` is part of the canonical plan.
    let host = paths.host(&entry.path)?;
    let expected = match fs::symlink_metadata(&host) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => Expected::Sha256 {
            value: sha256_file(&host)?,
        },
        Ok(_) => bail!(
            "{} is not a regular file; refusing to replace it",
            entry.path
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Expected::Absent,
        Err(error) => return Err(error).context(entry.path.clone()),
    };
    Ok(Mutation {
        destination: entry.path.clone(),
        expected,
        result_sha256: Some(entry.sha256.clone()),
        contents: Some(data),
        mode: entry.mode,
        uid: entry.uid,
        gid: entry.gid,
        // SMACK labels come from the snapshot copy, which was captured with
        // them: the restored unit keeps the label the legacy install had, not
        // the one the package's bytes carried.
        preserve_xattrs: true,
        xattr_source: Some(PathBuf::from(&entry.copy)),
        description: format!("{section} {}", entry.path),
        remove: false,
    })
}

/// Step 1's verification: every unit the plan stops is inactive, the declared
/// legacy port is closed and the declared legacy process is gone.
///
/// A `systemctl stop` that exits 0 is not enough — a distinct new unit can
/// report success and stay active — so each unit is probed again and a live one
/// stops the inverse before any file is removed. The legacy unit is checked
/// too, unless it is one of the plan's own units (a shared name is one unit).
pub fn verify_stopped(plan: &Plan, inverse: &PlanRemoveMigrated) -> Result<()> {
    for spec in &plan.services {
        if adopt::service_active(&spec.unit)? {
            bail!("service {} is still active after stop", spec.unit);
        }
    }
    if !inverse.service.is_empty()
        && !plan.services.iter().any(|spec| spec.unit == inverse.service)
        && adopt::service_active(&inverse.service)?
    {
        bail!(
            "service {} is still active after stop",
            inverse.service
        );
    }
    if let Some(port) = inverse.probe_port {
        if adopt::port_is_open(port) {
            bail!(
                "declared legacy port {port} still accepts connections; the prior daemon is not \
                 quiesced"
            );
        }
    }
    if let Some(process) = &inverse.probe_process {
        if let Some(pid) = adopt::find_process(process)? {
            bail!(
                "declared legacy process {process} is still running (pid {pid}); the prior daemon \
                 is not quiesced"
            );
        }
    }
    Ok(())
}

/// Remove the migration marker after the removal is committed, or finish the
/// same step in recovery for a removal that crashed before it.
///
/// The marker is the migration's own record that the legacy install is managed
/// by this package. Removing it before the commit record would leave a failed
/// attempt with the migrated receipt (rolled back) but no marker; removing it
/// only after the commit keeps the two together in every window, so a failed or
/// crashed attempt always leaves a coherent migrated receipt and the successful
/// one never leaves a stale marker behind.
///
/// A missing marker is already removed: the commit may have died between the
/// receipt and the unlink, and the retry must not fail on a state it produced.
pub fn remove_marker(paths: &Paths, inverse: &PlanRemoveMigrated) -> Result<()> {
    if inverse.marker.is_empty() {
        return Ok(());
    }
    let marker = paths.host(&inverse.marker)?;
    if fs::symlink_metadata(&marker).is_err() {
        return Ok(());
    }
    crate::util::reject_symlink_destination(&marker)?;
    fs::remove_file(&marker)
        .with_context(|| format!("cannot remove the migration marker {}", inverse.marker))?;
    crate::util::fsync_dir(marker.parent().unwrap_or(&marker))?;
    Ok(())
}

/// The dry-run document for one plan.
pub fn view(plan: &Plan) -> Result<RemoveMigratedView<'_>> {
    let inverse = facts(plan)?;
    Ok(RemoveMigratedView {
        status: "planned",
        package: &plan.id,
        migration_id: &inverse.package,
        legacy_id: &inverse.legacy_id,
        set_id: &inverse.set_id,
        snapshot: &inverse.snapshot,
        snapshot_sha256: &inverse.snapshot_sha256,
        plan_id: &plan.plan_id,
        plan_sha256: &plan.plan_sha256,
        consent_fp: &plan.consent_fp,
        registry_rev: plan.registry_rev,
        trust: &plan.trust_decision,
        warnings: &plan.warnings,
        accept_required: crate::warnings::acceptance_values(&plan.warnings),
        accepted_warnings: crate::warnings::accepted_warning_pairs(&plan.warnings),
        service: &inverse.service,
        service_active: inverse.service_active,
        service_enabled: inverse.service_enabled,
        remove: &inverse.retire,
        restore: &inverse.restore,
        unit: inverse.unit.as_ref(),
        service_states: &inverse.service_states,
        owner_data: &inverse.owner_data,
        receipt: &inverse.receipt,
        receipts: &inverse.receipts,
        marker: &inverse.marker,
        system_steps: &plan.system_steps,
    })
}

/// Run the inverse: one guard, a fresh plan under the lock, the consent the
/// owner gave, then the ordered transaction. A changed snapshot, host file,
/// service state or registry re-plans to a different fingerprint and the
/// consent validation reports a stale plan before the first write.
pub fn apply(
    paths: &Paths,
    gates: &Gates,
    request: &RemoveRequest,
    consent: &Consent,
) -> Result<crate::state::Receipt> {
    if !request.approve {
        bail!("refusing to remove {} without --approve", request.package);
    }
    let guard = crate::guard::MutationGuard::acquire(paths, "remove-migrated")?;
    let plan = plan(paths, gates, request)?;
    plan.validate_consent(consent, paths)?;
    crate::transaction::Engine::with_guard(paths, &guard).remove_migrated(&plan, consent)
}
