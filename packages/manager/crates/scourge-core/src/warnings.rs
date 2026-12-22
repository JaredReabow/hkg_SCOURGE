// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Platform-classified plan warnings, plan consent and live-state identity.
//!
//! Warnings are derived from canonical plan content. Severity is platform
//! policy: a package can explain a consequence, but it cannot declare a
//! warning or downgrade one. Each warning gets a stable ID derived from its
//! family and the affected destinations/units, not from the plan instance.
//!
//! # Canonicalization
//!
//! `serde_json` without the `preserve_order` feature stores object keys in a
//! `BTreeMap`, so serializing a `serde_json::Value` object is key-sorted. The
//! canonical plan is assembled by `transaction::Plan::canonical_bytes` as one
//! such object; arrays keep their semantic order (mutations are ordered) and
//! warnings are sorted before they enter the plan. Hashing those bytes with
//! SHA-256 gives `plan_sha256`; `consent_fp` is SHA-256 over the explicitly
//! newline-delimited fields below. This is deliberate and stable; changing it
//! is a consent-format version bump.

use crate::manifest::{
    version_matches_capability, version_matches_package, Conflict, ConflictKind, ConflictSeverity,
    Manifest, ServiceStart, SystemChange, ValidationLevel,
};
use crate::state::{Installed, Paths};
use crate::util::sha256_bytes;
use crate::vehicle;
use anyhow::Result;
use serde::{Deserialize, Serialize};

/// The consent fingerprint format. Adding the stable `(code, id)` pairs to
/// the hashed inputs is a format change, not a silent re-acceptance: an old
/// fingerprint never matches a plan sealed under this version.
pub const CONSENT_FORMAT: &str = "scourge-consent-v2";
pub const LIVE_STATE_FORMAT: &str = "scourge-live-state-v1";

/// Stable warning code for an apply/migrate bundle with no verified
/// signature. Codes name the consequence and are a public contract; the
/// generated `warn-<hex>` ID stays the transport identity.
pub const BUNDLE_UNSIGNED: &str = "bundle.unsigned";
/// Stable warning code for a migration catalog whose digest is recorded but
/// whose contents are not authenticated. Reserved for the migration plan; the
/// consent surface accepts it now so the code cannot drift later.
pub const CATALOG_UNSIGNED: &str = "catalog.unsigned";
/// Stable warning code for removing a package whose recorded trust decision
/// is unsigned.
pub const REMOVE_UNSIGNED_BUNDLE: &str = "remove.unsigned-bundle";
/// Stable code for restoring the patched HomeScreen host QML from the owner's
/// legacy backup. The host file is platform-owned, so the migration restores
/// it rather than letting the package rewrite it (docs/25 §2.6).
pub const MIGRATION_HOST_QML_RESTORE: &str = "migration.host-qml-restore";
/// Stable code for stopping and disabling the legacy unit before any write.
pub const MIGRATION_LEGACY_SERVICE_STOP: &str = "migration.legacy-service-stop";
/// Stable code for retiring the exact catalogued legacy files.
pub const MIGRATION_LEGACY_FILES_RETIRE: &str = "migration.legacy-files-retire";
/// Stable code for installing the package's tile/page QML during a migration.
pub const MIGRATION_PACKAGE_UI: &str = "migration.package-ui";
/// Stable code for snapshotting owner data (listed, never hash-gated).
pub const MIGRATION_OWNER_DATA_SNAPSHOT: &str = "migration.owner-data-snapshot";
/// Stable code for the manifest's hash-pinned vendor copy.
pub const MIGRATION_VENDOR_COPY: &str = "migration.vendor-copy";
/// Stable code for a migration plan being a multi-step sequence.
pub const MIGRATION_MULTI_STEP: &str = "migration.multi-step";
/// Stable code for the ordered inverse of an A2 migration running as one plan:
/// stopping the new writer, removing the package files, restoring the legacy
/// unit and the legacy files are one executed sequence, never a generic
/// removal followed by a fix-up.
pub const REMOVE_MIGRATION_INVERSE: &str = "remove.migration-inverse";
/// Stable code for writing the migration snapshot's patched HomeScreen host
/// QML back over the restored variant. The host file is platform-owned, so the
/// inverse restores it from its own snapshot instead of leaving the managed
/// package's restore in place.
pub const REMOVE_HOST_QML_RESTORE: &str = "remove.host-qml-restore";
/// Stable code for restoring the legacy unit file and its captured
/// active/enabled state after the package files are gone. The unit is enabled
/// and started only once its bytes are back.
pub const REMOVE_LEGACY_SERVICE_RESTORE: &str = "remove.legacy-service-restore";
/// Stable code for restoring the legacy receipt the migration replaced.
pub const REMOVE_RECEIPT_RESTORE: &str = "remove.receipt-restore";
/// Stable code for removing the migration marker.
pub const REMOVE_MARKER_REMOVE: &str = "remove.marker-remove";
/// Soft code: owner data under the package's data directory is listed and
/// preserved, never deleted.
pub const REMOVE_OWNER_DATA_PRESERVE: &str = "remove.owner-data-preserve";

/// Every stable code this build understands. An `--accept-warning` value is
/// resolved as a code exactly when it appears here; everything else must be a
/// warning ID. Codes are added, never renamed; a code absent from the current
/// plan is an unknown code, not an unknown ID.
pub const STABLE_CODES: [&str; 16] = [
    BUNDLE_UNSIGNED,
    CATALOG_UNSIGNED,
    REMOVE_UNSIGNED_BUNDLE,
    MIGRATION_HOST_QML_RESTORE,
    MIGRATION_LEGACY_SERVICE_STOP,
    MIGRATION_LEGACY_FILES_RETIRE,
    MIGRATION_PACKAGE_UI,
    MIGRATION_OWNER_DATA_SNAPSHOT,
    MIGRATION_VENDOR_COPY,
    MIGRATION_MULTI_STEP,
    REMOVE_MIGRATION_INVERSE,
    REMOVE_HOST_QML_RESTORE,
    REMOVE_LEGACY_SERVICE_RESTORE,
    REMOVE_RECEIPT_RESTORE,
    REMOVE_MARKER_REMOVE,
    REMOVE_OWNER_DATA_PRESERVE,
];

/// Which kind of plan is being classified. It only selects the stable code of
/// the unsigned H1: the warning itself, its severity and its ID are unchanged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PlanKind {
    #[default]
    Apply,
    Remove,
    Migrate,
}

impl PlanKind {
    /// The stable code for this plan kind's unsigned-bundle H1. A migration
    /// plan carries both the bundle and the catalog H1s; this is the bundle
    /// one, and the catalog one keeps [`CATALOG_UNSIGNED`].
    pub fn unsigned_code(self) -> &'static str {
        match self {
            PlanKind::Apply | PlanKind::Migrate => BUNDLE_UNSIGNED,
            PlanKind::Remove => REMOVE_UNSIGNED_BUNDLE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WarningSeverity {
    Hard,
    Soft,
}

impl WarningSeverity {
    pub fn is_hard(self) -> bool {
        self == WarningSeverity::Hard
    }
}

/// One structured plan warning. `h1` is set only by the platform for
/// irreversible/destructive operations; accepting it needs an additional
/// typed confirmation, not just the warning ID.
///
/// `code` is the stable name of the consequence (`bundle.unsigned`, …). It is
/// empty for warnings that have no stable code yet; those are accepted by ID.
/// The generated `id` is never replaced by the code: it stays the transport
/// identity that a receipt and a job record carry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanWarning {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub code: String,
    pub family: String,
    pub severity: WarningSeverity,
    pub h1: bool,
    pub title: String,
    pub body: String,
    pub changes: Vec<String>,
    pub rollback: String,
    pub accept_required: bool,
}

/// One accepted warning as recorded: the stable code and the resolved ID. The
/// pair is what the consent fingerprint covers, so a code that silently
/// resolves to a different warning expires consent instead of inheriting it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AcceptedWarning {
    pub code: String,
    pub id: String,
}

/// Per-warning consent supplied to apply. There is no wildcard and no
/// "accept all": every Hard warning is listed separately. A warning with a
/// stable code is accepted by its code; one without a code is accepted by its
/// ID and has no pair. `accepted_warning_ids` is therefore the full accepted
/// ID set — the resolved ID of every pair *and* every code-less ID — and
/// [`validate_accepted`] requires it to agree with the pairs.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Consent {
    #[serde(default)]
    pub plan_id: String,
    #[serde(default)]
    pub consent_fp: String,
    #[serde(default)]
    pub accepted_warnings: Vec<AcceptedWarning>,
    #[serde(default)]
    pub accepted_warning_ids: Vec<String>,
    /// Typed/re-authenticated confirmation for an `h1` warning.
    #[serde(default)]
    pub confirm_h1: bool,
}

/// One system change as seen by the warning classifier. Affected paths are
/// included so two plans that touch different files get different warning IDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemChangeFact {
    pub kind: String,
    pub family: &'static str,
    pub affected: String,
}

/// Where a bundle came from. An unsigned install from a source-managed
/// repository is an H1: signing is deferred, so the only thing backing the
/// package is the owner's recognition of that repository, commit and digest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceTrustFact {
    pub repo: String,
    pub commit: String,
    /// Artifact digest: the release asset's sha256, or the manifest digest for
    /// a checkout.
    pub artifact_sha256: String,
    /// True when no receipt for this repository preceded the install. It only
    /// selects the wording: an upgrade from a known repository is still an
    /// unsigned install and still carries the H1.
    pub first_install: bool,
}

/// The migration facts the platform classifies itself. They are derived from
/// the verified catalog and the bundle, never from the catalog's prose, so a
/// catalog can explain a consequence but cannot suppress a warning family.
///
/// The H1 families are the irreversible ones: a host QML restore overwrites
/// the owner's patched file, the legacy unit is stopped and disabled, the
/// catalogued legacy files are deleted, and package UI code runs with
/// AppHomeScreen's privilege. The catalog digest is recorded but never
/// authenticated, so `catalog.unsigned` is H1 for the same reason as
/// `bundle.unsigned`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationFacts {
    pub legacy_id: String,
    /// Host QML paths whose patched bytes are replaced by the restore variant.
    pub host_qml: Vec<String>,
    /// The legacy unit that is stopped/disabled and verified quiesced.
    pub legacy_service: String,
    /// Exact legacy file paths retired by the plan.
    pub legacy_files: Vec<String>,
    /// Owner data listed and snapshotted but never hash-gated.
    pub owner_data: Vec<String>,
    /// Hash-pinned vendor copies the manifest declares.
    pub vendor_copy: Vec<String>,
    /// True when the catalog digest is only recorded, never authenticated.
    pub catalog_unsigned: bool,
}

/// The facts the inverse of an A2 migration classifies itself. They come from
/// the receipt and the migration snapshot, never from a catalog or a manifest:
/// the removal has no bundle to read, so the platform's own record is the only
/// description of what is being undone.
///
/// Every field names something the inverse actually does, so a removal that
/// restores no host QML or no legacy unit cannot claim the family.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoveMigrationFacts {
    /// The catalogued legacy install this package replaced.
    pub legacy_id: String,
    /// Host QML paths whose patched bytes are written back from the snapshot.
    pub host_qml: Vec<String>,
    /// The legacy unit that is restored and re-enabled/started.
    pub legacy_service: String,
    /// Exact legacy file paths written back from the snapshot.
    pub legacy_files: Vec<String>,
    /// Owner data listed and preserved, never deleted.
    pub owner_data: Vec<String>,
    /// The legacy receipt id restored by the commit.
    pub receipt: String,
    /// Every receipt id the commit writes back, the legacy one first: a
    /// migration bundle that also declared `replaces` merged another installed
    /// package's receipt into the same record.
    pub receipts: Vec<String>,
    /// The migration marker removed by the commit.
    pub marker: String,
}

#[derive(Debug, Clone, Default)]
pub struct WarningFacts {
    pub scope: String,
    /// Which plan is being classified. Defaults to an apply plan; a remove or
    /// migration planner sets it so the unsigned H1 carries its own stable
    /// code.
    pub plan_kind: PlanKind,
    pub system_changes: Vec<SystemChangeFact>,
    pub replaces_installed: Vec<String>,
    pub start_require: Vec<String>,
    pub start_try: Vec<String>,
    pub tiles: Vec<String>,
    pub contributions: Vec<String>,
    pub soft_conflicts: Vec<String>,
    pub unsigned_bundle: bool,
    pub root_mode: bool,
    pub operations: Vec<String>,
    pub validation_level: ValidationLevel,
    pub validation_facets: Vec<(String, ValidationLevel)>,
    pub provides: Vec<String>,
    /// Source provenance, when the plan knows it. `None` (the default) means
    /// the caller has no source information and no repo-trust warning is
    /// invented either way.
    pub source: Option<SourceTrustFact>,
    /// The verified migration facts, when the plan is an A2 `migrate`. `None`
    /// (the default) means this is an ordinary apply/remove plan and no
    /// migration family is invented.
    pub migration: Option<MigrationFacts>,
    /// The inverse facts, when the plan is the ordered removal of a migrated
    /// package. `None` (the default) means an ordinary removal, which has no
    /// legacy restore to describe.
    pub remove_migration: Option<RemoveMigrationFacts>,
}

impl WarningFacts {
    /// Collect the facts that do not need a filesystem. `installed` is the
    /// current receipt set, used only to decide whether a `replaces` target is
    /// actually installed (the hard warning family).
    ///
    /// Schema 1 is a subset: it cannot declare relations, `ui`,
    /// `system_changes`, `adopt` or `validation`, so those families stay
    /// empty. Every effect schema 1 *can* express (unsigned bundle, root mode,
    /// system scope from the class, service start/outage, operations) is
    /// classified here and warned on exactly like schema 2.
    pub fn from_manifest(manifest: &Manifest, installed: &[Installed]) -> WarningFacts {
        let installed_ids: Vec<&str> = installed.iter().map(|i| i.id.as_str()).collect();
        let mut facts = WarningFacts {
            scope: manifest.effective_scope().to_string(),
            provides: manifest
                .relations
                .provides
                .iter()
                .map(|cap| cap.name.clone())
                .collect(),
            ..WarningFacts::default()
        };
        for change in &manifest.system_changes {
            let (family, affected) = match change {
                SystemChange::AccountEnsure { name, .. } => ("account-ensure", name.clone()),
                SystemChange::AccountRename { from, to, .. } => {
                    ("account-rename", format!("{from} -> {to}"))
                }
                SystemChange::DataMove { from, to, .. } => {
                    ("data-move", format!("{from} -> {to}"))
                }
                SystemChange::UnitReplace { unit, .. } => ("unit-replace", unit.clone()),
                SystemChange::VendorCopy { destination, .. } => {
                    ("vendor-copy", destination.clone())
                }
                SystemChange::PreserveAndReplace { destination, .. } => {
                    ("preserve-and-replace", destination.clone())
                }
                SystemChange::QmlReplace { destination, .. } => {
                    ("qml-replace", destination.clone())
                }
                SystemChange::FileRetire { path, .. } => ("file-retire", path.clone()),
                SystemChange::HomeUiRefresh => ("home-ui-refresh", String::new()),
                SystemChange::WifiNamespaceMigrate { version } => {
                    ("wifi-namespace-migrate", format!("version {version}"))
                }
            };
            facts.system_changes.push(SystemChangeFact {
                kind: system_change_kind(change).to_string(),
                family,
                affected,
            });
        }
        for replace in &manifest.relations.replaces {
            let id = replace.id();
            if installed_ids.contains(&id) {
                facts.replaces_installed.push(id.to_string());
            }
        }
        for service in &manifest.services {
            match service.start {
                Some(ServiceStart::Require) => facts.start_require.push(service.unit.clone()),
                Some(ServiceStart::Try) => facts.start_try.push(service.unit.clone()),
                None => {}
            }
        }
        for conflict in &manifest.relations.conflicts {
            if conflict.severity != ConflictSeverity::Soft {
                continue;
            }
            for receipt in installed {
                let matched = match conflict.kind {
                    ConflictKind::Capability => receipt.provides.iter().any(|capability| {
                        capability.name == conflict.name
                            && match &conflict.range {
                                Some(range) => version_matches_capability(
                                    range,
                                    capability.version,
                                )
                                .unwrap_or(false),
                                None => capability.version == conflict.version,
                            }
                    }),
                    ConflictKind::Package => {
                        conflict.name == receipt.id
                            && match &conflict.range {
                                Some(range) => version_matches_package(range, &receipt.version)
                                    .unwrap_or(false),
                                None => false,
                            }
                    }
                };
                if matched {
                    facts.soft_conflicts.push(format!(
                        "{} conflicts with installed {}",
                        conflict.name, receipt.id
                    ));
                }
            }
        }
        facts.tiles = manifest.ui.tiles.iter().map(|t| t.tile_id.clone()).collect();
        facts.contributions = manifest
            .ui
            .contributions
            .iter()
            .flat_map(|descriptor| {
                descriptor
                    .controls
                    .iter()
                    .map(|control| format!("{}/{}", descriptor.host, control.id))
                    .chain(
                        descriptor
                            .contributions
                            .iter()
                            .map(|page| format!("{}/{}", descriptor.host, page.id)),
                    )
            })
            .collect();
        facts.operations = manifest.operations.iter().map(|o| o.name.clone()).collect();
        facts.validation_level = manifest.validation.level;
        facts.validation_facets = manifest
            .validation
            .facets
            .iter()
            .map(|f| (f.name.clone(), f.level))
            .collect();
        facts
    }

    pub fn is_multi_step(&self) -> bool {
        !self.system_changes.is_empty() || !self.operations.is_empty()
    }

    /// Add the two facts the platform decides rather than the manifest: the
    /// verified trust decision and the configured package mode.
    ///
    /// `unsigned_bundle` is `!trust.starts_with("signed:")`, so a bundle with
    /// no verified signature yields the unsigned H1 under every non-`signed:`
    /// label (`unsigned`, `repo-trust`, `unsigned:repo-trust`). A trust string
    /// can never downgrade that warning; only a verified signature can.
    pub fn from_context(
        manifest: &Manifest,
        installed: &[Installed],
        trust: &str,
        package_mode: &str,
    ) -> WarningFacts {
        let mut facts = WarningFacts::from_manifest(manifest, installed);
        facts.unsigned_bundle = !trust.starts_with("signed:");
        facts.root_mode = package_mode == "root";
        facts
    }
}

fn system_change_kind(change: &SystemChange) -> &'static str {
    match change {
        SystemChange::AccountEnsure { .. } => "account-ensure",
        SystemChange::AccountRename { .. } => "account-rename",
        SystemChange::DataMove { .. } => "data-move",
        SystemChange::UnitReplace { .. } => "unit-replace",
        SystemChange::VendorCopy { .. } => "vendor-copy",
        SystemChange::PreserveAndReplace { .. } => "preserve-and-replace",
        SystemChange::QmlReplace { .. } => "qml-replace",
        SystemChange::FileRetire { .. } => "file-retire",
        SystemChange::HomeUiRefresh => "home-ui-refresh",
        SystemChange::WifiNamespaceMigrate { .. } => "wifi-namespace-migrate",
    }
}

/// Stable warning ID: `warn-` plus the first 16 hex characters of
/// `SHA-256(family || "\n" || sorted-unique-affected || "\n")`.
pub fn warning_id(family: &str, affected: &[String]) -> String {
    let mut values = affected.to_vec();
    values.sort();
    values.dedup();
    let payload = format!("{family}\n{}\n", values.join("\n"));
    format!("warn-{}", &sha256_bytes(payload.as_bytes())[..16])
}

/// True when `value` is a stable code this build understands. A stable code
/// that is not in the current plan is an unknown code (not an unknown ID), so
/// a client never mistakes the two.
pub fn is_stable_code(value: &str) -> bool {
    STABLE_CODES.contains(&value)
}

#[allow(clippy::too_many_arguments)]
fn push_warning(
    out: &mut Vec<PlanWarning>,
    seen: &mut std::collections::HashSet<String>,
    code: &str,
    family: &str,
    severity: WarningSeverity,
    h1: bool,
    title: &str,
    body: String,
    changes: Vec<String>,
    rollback: &str,
    affected: Vec<String>,
) {
    let id = warning_id(family, &affected);
    if !seen.insert(id.clone()) {
        return;
    }
    out.push(PlanWarning {
        id,
        code: code.to_string(),
        family: family.to_string(),
        severity,
        h1,
        title: title.to_string(),
        body,
        changes,
        rollback: rollback.to_string(),
        accept_required: severity.is_hard(),
    });
}

fn unique_sorted(mut values: Vec<String>) -> Vec<String> {
    values.sort();
    values.dedup();
    values
}

/// Build the platform warning set from facts. The returned vector is sorted by
/// severity (Hard first), family and ID so it is deterministic.
pub fn build(facts: &WarningFacts) -> Vec<PlanWarning> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    if facts
        .provides
        .iter()
        .any(|capability| capability == "airplay.owner-override")
    {
        push_warning(
            &mut out,
            &mut seen,
            "",
            "airplay-owner-override",
            WarningSeverity::Hard,
            true,
            "Unsafe AirPlay owner override",
            "This package permits video mirroring while the vehicle is not parked. It is a deliberate security/road-safety reduction and must not be enabled for ordinary driving.".into(),
            vec!["airplay: video_policy=always".into()],
            "Turning the override off restores the park-only AirPlay policy; no files are implied by this warning.",
            vec![],
        );
    }

    if facts.unsigned_bundle {
        push_warning(
            &mut out,
            &mut seen,
            facts.plan_kind.unsigned_code(),
            "unsigned-bundle",
            WarningSeverity::Hard,
            true,
            "Unsigned bundle",
            "This bundle has no verified signature, so its contents are trusted only through repo trust and the recorded hashes. The manager applies it only under the owner's explicit unsigned consent; the plan and receipt record that trust decision. Signing is deferred (issue #9).".into(),
            vec!["trust: unsigned".into()],
            "No rollback is implied; trust is a property of the approved bundle, not the transaction.",
            vec![],
        );
    }

    if let Some(source) = facts.source.as_ref() {
        // `unsigned_bundle` is the gate, not `first_install`: a package that
        // was installed before and is now upgraded from a repository is just
        // as unauthenticated as a first install, so it carries the same H1.
        if facts.unsigned_bundle {
            let (title, body) = if source.first_install {
                (
                    "First install from a new repository",
                    format!(
                        "This is the first install from `{}` at commit {} (sha256 {}). Package \
                         signing is deferred (issue #9), so nothing authenticates these bytes: \
                         the only reason to trust them is that you recognise this repository and \
                         this commit. Check the commit and digest before continuing.",
                        source.repo, source.commit, source.artifact_sha256
                    ),
                )
            } else {
                (
                    "Unsigned install from a repository",
                    format!(
                        "This install comes from `{}` at commit {} (sha256 {}) and the bundle has \
                         no verified signature. Package signing is deferred (issue #9), so \
                         neither a previously installed version nor a pin authenticates these \
                         bytes: the only reason to trust them is that you recognise this \
                         repository, this commit and this digest. Check all three before \
                         continuing.",
                        source.repo, source.commit, source.artifact_sha256
                    ),
                )
            };
            push_warning(
                &mut out,
                &mut seen,
                "",
                "repo-trust",
                WarningSeverity::Hard,
                true,
                title,
                body,
                vec![
                    format!("repo: {}", source.repo),
                    format!("commit: {}", source.commit),
                    format!("sha256: {}", source.artifact_sha256),
                ],
                "No rollback is implied; trust is a property of the approved bundle, not the \
                 transaction.",
                vec![
                    format!("{}@{}", source.repo, source.commit),
                    source.artifact_sha256.clone(),
                ],
            );
        }
    }

    if facts.root_mode {
        push_warning(
            &mut out,
            &mut seen,
            "",
            "root-mode",
            WarningSeverity::Hard,
            true,
            "Root mode is enabled",
            "Package execution is in root mode. MICOM grant enforcement is lifted; this is a guardrail change, not a sandbox. Keep it off unless you explicitly need it.".into(),
            vec!["package mode: root".into()],
            "Disable root mode in SCOURGE settings after the transaction; the mode persists across reboot.",
            vec![],
        );
    }

    if facts.scope == "system" {
        push_warning(
            &mut out,
            &mut seen,
            "",
            "scope-system",
            WarningSeverity::Hard,
            false,
            "System-scope package",
            "This package is classified as a system modification. It may only change platform-owned state through the enumerated system changes shown in the plan.".into(),
            vec!["scope: system".into()],
            "Rollback restores the files and prior service state recorded by the transaction.",
            vec![],
        );
    }

    // A migration plan classifies the vendor copies under its own stable code,
    // and a stable code must name exactly one warning: `--accept-warning`
    // resolves a code to one warning and refuses an ambiguous one. So the
    // family is aggregated into a single warning that lists every destination,
    // and the per-change loop below skips it. The destinations come from the
    // same verified manifest the per-change facts do.
    if let Some(migration) = facts.migration.as_ref() {
        let destinations = unique_sorted(migration.vendor_copy.clone());
        if !destinations.is_empty() {
            push_warning(
                &mut out,
                &mut seen,
                MIGRATION_VENDOR_COPY,
                "vendor-copy",
                WarningSeverity::Hard,
                false,
                "Copies vendor/OEM files",
                "The plan copies hash-pinned package files into platform paths. Every destination must match the recorded prior state.".into(),
                destinations
                    .iter()
                    .map(|destination| format!("vendor-copy: {destination}"))
                    .collect(),
                "Rollback removes or restores every destination from the transaction backup.",
                destinations,
            );
        }
    }

    for change in &facts.system_changes {
        let affected = vec![change.affected.clone()];
        let changes = vec![format!("{}: {}", change.kind, change.affected)];
        match change.family {
            // A migration already aggregated the family above; classifying it
            // again would produce a second warning with the same stable code.
            "vendor-copy" if facts.migration.is_some() => continue,
            "vendor-copy" => push_warning(
                &mut out,
                &mut seen,
                "",
                "vendor-copy",
                WarningSeverity::Hard,
                false,
                "Copies a vendor/OEM file",
                "The plan copies a hash-pinned package file into a platform path. The destination must match the recorded prior state.".into(),
                changes,
                "Rollback removes or restores the destination from the transaction backup.",
                affected,
            ),
            "preserve-and-replace" => push_warning(
                &mut out,
                &mut seen,
                "",
                "preserve-and-replace",
                WarningSeverity::Hard,
                false,
                "Replaces a vendor/OEM file",
                "The plan preserves the original vendor file in the transaction backup, then replaces it with a hash-gated package file.".into(),
                changes,
                "Rollback restores the original vendor bytes and metadata.",
                affected,
            ),
            "qml-replace" => push_warning(
                &mut out,
                &mut seen,
                "",
                "qml-replace",
                WarningSeverity::Hard,
                false,
                "Replaces vendor QML",
                "The plan replaces an enumerated vendor QML file with a package file. HomeScreen host QML is never eligible for this operation.".into(),
                changes,
                "Rollback restores the prior vendor QML bytes.",
                affected,
            ),
            "file-retire" => push_warning(
                &mut out,
                &mut seen,
                "",
                "file-retire",
                WarningSeverity::Hard,
                true,
                "Deletes a known legacy file",
                "The plan removes a file that is not restored by a normal package removal. Rollback restores the recorded bytes, but data written outside this transaction is not recoverable.".into(),
                changes,
                "Rollback restores the file from the transaction backup.",
                affected,
            ),
            "account-ensure" => push_warning(
                &mut out,
                &mut seen,
                "",
                "account-ensure",
                WarningSeverity::Hard,
                false,
                "Creates or updates an account",
                "The plan creates a package-owned account or changes its identity. Credentials and namespace ownership may be affected.".into(),
                changes,
                "Rollback restores the prior account record or removes the created account.",
                affected,
            ),
            "account-rename" => push_warning(
                &mut out,
                &mut seen,
                "",
                "account-rename",
                WarningSeverity::Hard,
                false,
                "Renames an account namespace",
                "The plan moves an account and its namespace. Existing processes and files owned by the old name may be affected.".into(),
                changes,
                "Rollback renames the account back and restores the prior ownership.",
                affected,
            ),
            "data-move" => push_warning(
                &mut out,
                &mut seen,
                "",
                "data-move",
                WarningSeverity::Hard,
                false,
                "Moves owner data",
                "The plan moves owner data as part of a namespace migration. The operation is journaled and atomic on one filesystem.".into(),
                changes,
                "Rollback moves the data back to the prior path.",
                affected,
            ),
            "unit-replace" => push_warning(
                &mut out,
                &mut seen,
                "",
                "unit-replace",
                WarningSeverity::Hard,
                false,
                "Replaces a service unit",
                "The plan replaces a package-owned unit and restarts its service. In-flight commands are not repeated.".into(),
                changes,
                "Rollback restores the prior unit and service state.",
                affected,
            ),
            "home-ui-refresh" => push_warning(
                &mut out,
                &mut seen,
                "",
                "home-ui-refresh",
                WarningSeverity::Hard,
                false,
                "Refreshes the Home UI",
                "The plan clears QML caches and restarts AppHomeScreen so the new layout is loaded.".into(),
                changes,
                "A failed refresh is reported as activation pending; the layout survives a reboot.",
                affected,
            ),
            "wifi-namespace-migrate" => push_warning(
                &mut out,
                &mut seen,
                "",
                "wifi-namespace-migrate",
                WarningSeverity::Hard,
                false,
                "Runs the WiFi namespace migration",
                "The plan performs the fixed multi-step WiFi migration. This is a system-scope namespace move and cannot be replayed.".into(),
                changes,
                "Rollback restores the intermediate Wifi1b state, not a removed old WiFi install.",
                affected,
            ),
            _ => {}
        }
    }

    for id in unique_sorted(facts.replaces_installed.clone()) {
        push_warning(
            &mut out,
            &mut seen,
            "",
            "replaces-installed",
            WarningSeverity::Hard,
            false,
            "Replaces an installed package",
            format!("This package replaces installed package {id}. The old receipt is retired atomically and rollback restores its files and service state."),
            vec![format!("replaces: {id}")],
            "Rollback restores the replaced package's files, service state and receipt.",
            vec![id],
        );
    }

    for unit in unique_sorted(facts.start_require.clone()) {
        push_warning(
            &mut out,
            &mut seen,
            "",
            "service-outage",
            WarningSeverity::Hard,
            false,
            "Service must become active",
            format!("Service {unit} must become active after the transaction. A start failure rolls back the whole plan and the service is briefly unavailable."),
            vec![format!("start: require {unit}")],
            "Rollback restores the prior enabled/active service state.",
            vec![unit],
        );
    }

    if facts.is_multi_step() || facts.migration.is_some() {
        let mut affected = unique_sorted(
            facts
                .system_changes
                .iter()
                .map(|c| c.kind.clone())
                .chain(facts.operations.iter().cloned())
                .collect(),
        );
        if let Some(migration) = facts.migration.as_ref() {
            // A migration is always multi-step: quiesce, snapshot, install,
            // restore, retire and commit. Naming the legacy id keeps the ID
            // stable for the same legacy install.
            affected.push(format!("legacy: {}", migration.legacy_id));
        }
        if affected.is_empty() {
            affected.push("plan".into());
        }
        let (code, family) = if facts.migration.is_some() {
            (MIGRATION_MULTI_STEP, "migration-multi-step")
        } else {
            ("", "multi-step")
        };
        push_warning(
            &mut out,
            &mut seen,
            code,
            family,
            WarningSeverity::Hard,
            false,
            "Multi-step plan",
            "This plan performs enumerated platform operations in sequence. A failure rolls the transaction back; a partial rollback is reported loudly and never as success.".into(),
            affected.clone(),
            "Rollback restores every recorded file, mode, owner and prior service state.",
            affected,
        );
    }

    if !facts.tiles.is_empty() || !facts.contributions.is_empty() {
        let mut items = unique_sorted(facts.tiles.clone());
        items.extend(unique_sorted(
            facts
                .contributions
                .iter()
                .map(|c| format!("control: {c}"))
                .collect(),
        ));
        items.sort();
        items.dedup();
        let (code, family) = if facts.migration.is_some() {
            (MIGRATION_PACKAGE_UI, "migration-package-ui")
        } else {
            ("", "package-ui")
        };
        push_warning(
            &mut out,
            &mut seen,
            code,
            family,
            WarningSeverity::Hard,
            facts.migration.is_some(),
            "Installs package UI code",
            "Tile, page and settings-control code runs with AppHomeScreen privilege. Only approve bundles from a source you trust (repo trust plus hash pinning is the phase-1 mode); the manager still enforces consent and Park on its own API.".into(),
            items.clone(),
            "Rollback removes the tile, page, assets and control descriptors and restores the previous layout generation.",
            items,
        );
    }

    if let Some(migration) = facts.migration.as_ref() {
        if migration.catalog_unsigned {
            push_warning(
                &mut out,
                &mut seen,
                CATALOG_UNSIGNED,
                "catalog-unsigned",
                WarningSeverity::Hard,
                true,
                "Unsigned migration catalog",
                "The catalog digest is recorded in the plan and only proves these bytes are the ones you approved; nothing authenticates them. A catalog decides what is retired, so approve only a catalog you produced or verified yourself.".into(),
                vec![format!("catalog: {}", migration.legacy_id)],
                "Rollback re-runs from the same catalog; the digest is part of the recorded consent.",
                vec![migration.legacy_id.clone()],
            );
        }
        if !migration.host_qml.is_empty() {
            push_warning(
                &mut out,
                &mut seen,
                MIGRATION_HOST_QML_RESTORE,
                "migration-host-qml-restore",
                WarningSeverity::Hard,
                true,
                "Restores patched HomeScreen host QML",
                "The legacy installer patched a HomeScreen host file in place. The migration writes the adapter-compatible restore variant over it, which discards the legacy patch and any hand edit. The restored bytes are hash-gated by the catalog and the manager never searches for them.".into(),
                migration
                    .host_qml
                    .iter()
                    .map(|path| format!("restore host QML: {path}"))
                    .collect(),
                "Rollback writes the exact patched bytes back from the transaction backup.",
                migration.host_qml.clone(),
            );
        }
        if !migration.legacy_service.is_empty() {
            push_warning(
                &mut out,
                &mut seen,
                MIGRATION_LEGACY_SERVICE_STOP,
                "migration-legacy-service-stop",
                WarningSeverity::Hard,
                true,
                "Stops and disables the legacy service",
                format!(
                    "The legacy unit {} is stopped and disabled before the first write, and the daemon must leave its declared port closed and its declared process gone. The legacy service is unavailable from that point until the new unit starts. If the migration fails, the captured active/enabled state is restored.",
                    migration.legacy_service
                ),
                vec![format!("legacy service: {}", migration.legacy_service)],
                "Rollback restores the captured active/enabled state of the legacy unit.",
                vec![migration.legacy_service.clone()],
            );
        }
        if !migration.legacy_files.is_empty() {
            push_warning(
                &mut out,
                &mut seen,
                MIGRATION_LEGACY_FILES_RETIRE,
                "migration-legacy-files-retire",
                WarningSeverity::Hard,
                true,
                "Retires the exact legacy files",
                "The catalogued legacy files are deleted after their bytes are verified. Only the files this catalog set declares are removed; an unlisted file stops the migration instead of being deleted.".into(),
                migration
                    .legacy_files
                    .iter()
                    .map(|path| format!("retire: {path}"))
                    .collect(),
                "Rollback restores every retired file from the transaction backup.",
                migration.legacy_files.clone(),
            );
        }
        if !migration.owner_data.is_empty() {
            push_warning(
                &mut out,
                &mut seen,
                MIGRATION_OWNER_DATA_SNAPSHOT,
                "migration-owner-data-snapshot",
                WarningSeverity::Hard,
                false,
                "Snapshots owner data",
                "Owner data is copied into the migration snapshot so a failed migration can be inspected. It is listed but never hash-gated, and it is not retired: the new package keeps using it.".into(),
                migration
                    .owner_data
                    .iter()
                    .map(|path| format!("snapshot: {path}"))
                    .collect(),
                "Rollback removes the snapshot; the owner data itself is unchanged.",
                migration.owner_data.clone(),
            );
        }
    }

    if let Some(inverse) = facts.remove_migration.as_ref() {
        // One ordered plan, not a generic removal plus a fix-up: the owner
        // accepts the sequence, so the family names the package, the legacy
        // install and every file it touches.
        let mut affected: Vec<String> = vec![
            format!("remove: {}", inverse.legacy_id),
            format!("restore: {}", inverse.legacy_id),
        ];
        affected.extend(inverse.host_qml.clone());
        affected.extend(inverse.legacy_files.clone());
        if !inverse.legacy_service.is_empty() {
            affected.push(inverse.legacy_service.clone());
        }
        push_warning(
            &mut out,
            &mut seen,
            REMOVE_MIGRATION_INVERSE,
            "remove-migration-inverse",
            WarningSeverity::Hard,
            true,
            "Undoes an A2 migration in one ordered plan",
            format!(
                "This package was installed by `migrate` of legacy install {}. Removing it stops and disables the new unit first, removes the package files, restores the previous unit and the legacy files from the migration snapshot, and only then restores the legacy receipt. Nothing is started until the legacy unit's bytes are back. The ordered inverse is the only supported removal path: generic removal would start a unit whose daemon is gone.",
                inverse.legacy_id
            ),
            affected.clone(),
            "A failure before the commit restores every file from this transaction's backups and leaves the migrated receipt, the migration snapshot and the marker in place, so the removal can be retried.",
            affected,
        );
        if !inverse.host_qml.is_empty() {
            let affected = unique_sorted(inverse.host_qml.clone());
            push_warning(
                &mut out,
                &mut seen,
                REMOVE_HOST_QML_RESTORE,
                "remove-host-qml-restore",
                WarningSeverity::Hard,
                true,
                "Writes the patched HomeScreen host QML back",
                "The HomeScreen host file is platform-owned. The migration restored the unpatched variant from the catalog; removing the migrated package writes the exact patched bytes back from the migration snapshot, with their mode, owner and SMACK label.".into(),
                affected
                    .iter()
                    .map(|path| format!("restore patched host QML: {path}"))
                    .collect(),
                "Rollback restores the restored variant from this transaction's backup.",
                affected,
            );
        }
        if !inverse.legacy_service.is_empty() {
            push_warning(
                &mut out,
                &mut seen,
                REMOVE_LEGACY_SERVICE_RESTORE,
                "remove-legacy-service-restore",
                WarningSeverity::Hard,
                true,
                "Restores and re-starts the legacy service",
                format!(
                    "The legacy unit {} is restored from the snapshot after `daemon-reload`, and only then enabled and started again when the migration captured it enabled and active. Its captured state is restored in both directions.",
                    inverse.legacy_service
                ),
                vec![format!("legacy service: {}", inverse.legacy_service)],
                "Rollback stops and disables the restored unit again, then puts the migrated state back.",
                vec![inverse.legacy_service.clone()],
            );
        }
        if !inverse.receipt.is_empty() {
            let restored = if inverse.receipts.is_empty() {
                vec![inverse.receipt.clone()]
            } else {
                unique_sorted(inverse.receipts.clone())
            };
            let also = restored
                .iter()
                .filter(|id| **id != inverse.receipt)
                .cloned()
                .collect::<Vec<String>>();
            let extra = if also.is_empty() {
                String::new()
            } else {
                format!(
                    " The migration also replaced {}, so that receipt (and its captured service state) is written back in the same commit instead of being dropped.",
                    also.join(", ")
                )
            };
            push_warning(
                &mut out,
                &mut seen,
                REMOVE_RECEIPT_RESTORE,
                "remove-receipt-restore",
                WarningSeverity::Hard,
                false,
                "Restores the legacy receipt",
                format!(
                    "The receipt {} that the migration replaced is written back as the live receipt for that package, and the migrated receipt is dropped in the same commit. The migration snapshot it names is kept, so the restored receipt can still be removed.{}",
                    inverse.receipt, extra
                ),
                restored
                    .iter()
                    .map(|id| format!("restore receipt: {id}"))
                    .collect(),
                "Rollback restores the pre-removal receipt set from the transaction's state snapshot.",
                restored,
            );
        }
        if !inverse.marker.is_empty() {
            push_warning(
                &mut out,
                &mut seen,
                REMOVE_MARKER_REMOVE,
                "remove-marker-remove",
                WarningSeverity::Hard,
                false,
                "Removes the migration marker",
                format!(
                    "The marker {} records that this package was migrated once. It is removed with the receipt, so a later migration of the same legacy install is possible.",
                    inverse.marker
                ),
                vec![format!("remove marker: {}", inverse.marker)],
                "Rollback leaves the marker in place: the migrated receipt is back.",
                vec![inverse.marker.clone()],
            );
        }
        if !inverse.owner_data.is_empty() {
            let affected = unique_sorted(inverse.owner_data.clone());
            push_warning(
                &mut out,
                &mut seen,
                REMOVE_OWNER_DATA_PRESERVE,
                "remove-owner-data-preserve",
                WarningSeverity::Soft,
                false,
                "Keeps owner data",
                "Owner data is not part of the removal: the files the package installed are removed and the owner's data directory is left exactly as it is. Archive it by hand if it is no longer wanted.".into(),
                affected
                    .iter()
                    .map(|path| format!("preserve: {path}"))
                    .collect(),
                "No rollback implication; the owner data is never touched.",
                affected,
            );
        }
    }

    for conflict in unique_sorted(facts.soft_conflicts.clone()) {
        push_warning(
            &mut out,
            &mut seen,
            "",
            "conflict-soft",
            WarningSeverity::Soft,
            false,
            "Soft relation conflict",
            format!("A declared soft conflict applies: {conflict}. The planner does not block a soft conflict, but the owner should review it."),
            vec![conflict.clone()],
            "No rollback implication; remove the conflicting package or change the relation before relying on both features.",
            vec![conflict],
        );
    }

    for unit in unique_sorted(facts.start_try.clone()) {
        push_warning(
            &mut out,
            &mut seen,
            "",
            "start-try",
            WarningSeverity::Soft,
            false,
            "Service may remain inactive",
            format!("Service {unit} is started after install, but a failure is recorded as a soft warning and does not roll the transaction back."),
            vec![format!("start: try {unit}")],
            "The files and tile remain installed; the service can be started or repaired later.",
            vec![unit],
        );
    }

    // The evidence families describe the package being installed. A removal has
    // no manifest to read, so it never invents a claim about the package's
    // validation level.
    let evidence_applies = facts.remove_migration.is_none();
    if evidence_applies && facts.validation_level != ValidationLevel::CarValidated {
        let level = validation_level_name(facts.validation_level);
        push_warning(
            &mut out,
            &mut seen,
            "",
            "validation-not-car",
            WarningSeverity::Soft,
            false,
            "Not car-validated",
            format!("The package's declared validation level is `{level}`. Treat this install as WIP until car evidence exists."),
            vec![format!("validation: {level}")],
            "No rollback implication; this is an evidence disclosure.",
            vec![level.into()],
        );
    }

    if evidence_applies
        && facts.validation_level != ValidationLevel::CarValidated
        && !facts
            .validation_facets
            .iter()
            .any(|(_, level)| *level == ValidationLevel::CarValidated)
    {
        let facets = unique_sorted(
            facts
                .validation_facets
                .iter()
                .map(|(name, _)| name.clone())
                .collect(),
        );
        push_warning(
            &mut out,
            &mut seen,
            "",
            "missing-car-evidence",
            WarningSeverity::Soft,
            false,
            "No car evidence recorded",
            "None of the package's validation facets are car-validated. Offline or VM evidence does not close the car gate.".into(),
            facets.iter().map(|f| format!("facet: {f}")).collect(),
            "No rollback implication; this is an evidence disclosure.",
            facets,
        );
    }

    out.sort_by(|a, b| {
        let rank = |w: &PlanWarning| match w.severity {
            WarningSeverity::Hard => 0,
            WarningSeverity::Soft => 1,
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.family.cmp(&b.family))
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

/// The `repo-trust` H1 for an unsigned install from a source-managed
/// repository. This is the warning [`build`] emits; it is exposed so the
/// source client can show the owner the exact H1 before any install exists.
pub fn repo_trust_h1(fact: &SourceTrustFact) -> Option<PlanWarning> {
    let facts = WarningFacts {
        source: Some(fact.clone()),
        // The source client has no trust decision of its own: a pin that needs
        // this warning is by definition unsigned.
        unsigned_bundle: true,
        ..WarningFacts::default()
    };
    build(&facts)
        .into_iter()
        .find(|warning| warning.family == "repo-trust")
}

fn validation_level_name(level: ValidationLevel) -> &'static str {
    match level {
        ValidationLevel::Unvalidated => "unvalidated",
        ValidationLevel::OfflineValidated => "offline-only",
        ValidationLevel::VmValidated => "vm-validated",
        ValidationLevel::CarValidated => "car-validated",
        ValidationLevel::Wip => "wip",
    }
}

pub fn hard_warning_ids(warnings: &[PlanWarning]) -> Vec<String> {
    let mut ids: Vec<String> = warnings
        .iter()
        .filter(|w| w.severity.is_hard())
        .map(|w| w.id.clone())
        .collect();
    ids.sort();
    ids
}

/// `consent_fp = SHA-256(canonical plan || bundle sha256 || trust decision ||
/// registry_rev || hard warning IDs || accepted (code,id) pairs || target
/// live-state identity)`.
///
/// The concatenation is newline-delimited with an explicit format marker and
/// every variable field is on its own line, so no field can be confused with
/// another. Both the hard warning IDs and the accepted pairs are sorted. The
/// pairs are the plan's coded warnings (see [`PlanKind`]); a pair is what an
/// owner accepts, so a code that resolves to a different ID under a new plan
/// can never reuse the old fingerprint.
///
/// The manifest schema needs no field of its own: `schema` is part of the
/// canonical plan, so it is already hashed through `plan_sha256` and changing
/// it changes `consent_fp`. Trust is an explicit input because a trust change
/// must expire consent even when the plan bytes are identical. Adding an
/// input is a `CONSENT_FORMAT` version bump, not a silent re-acceptance.
pub fn consent_fingerprint(
    plan_sha256: &str,
    bundle_sha256: &str,
    trust_decision: &str,
    registry_rev: u64,
    hard_warning_ids: &[String],
    accepted_warnings: &[AcceptedWarning],
    live_state_identity: &str,
) -> String {
    let mut ids = hard_warning_ids.to_vec();
    ids.sort();
    let mut pairs = accepted_warnings.to_vec();
    pairs.sort();
    pairs.dedup();
    let pairs: Vec<String> = pairs
        .iter()
        .map(|pair| format!("{}:{}", pair.code, pair.id))
        .collect();
    let payload = format!(
        "{CONSENT_FORMAT}\nplan_sha256={plan_sha256}\nbundle_sha256={bundle_sha256}\ntrust={trust_decision}\nregistry_rev={registry_rev}\nhard_warning_ids={}\naccepted_warnings={}\nlive_state={live_state_identity}\n",
        ids.join(","),
        pairs.join(",")
    );
    sha256_bytes(payload.as_bytes())
}

/// The stable `(code, id)` pairs a plan carries: every warning with a code,
/// sorted and deduplicated. These are the pairs `consent_fp` covers and the
/// values a client offers for `--accept-warning`.
pub fn accepted_warning_pairs(warnings: &[PlanWarning]) -> Vec<AcceptedWarning> {
    let mut pairs: Vec<AcceptedWarning> = warnings
        .iter()
        .filter(|warning| !warning.code.is_empty())
        .map(|warning| AcceptedWarning {
            code: warning.code.clone(),
            id: warning.id.clone(),
        })
        .collect();
    pairs.sort();
    pairs.dedup();
    pairs
}

/// Resolve `--accept-warning` values against one plan. A value in
/// [`STABLE_CODES`] is a code and must match exactly one H1 warning; any other
/// value is a warning ID and must match a hard warning that has no stable code
/// (a coded H1 is accepted by its code, never by its ID alone).
///
/// Duplicate codes, duplicate IDs and wildcards all fail. The returned pairs
/// are what the receipt and the job record carry; a code-less acceptance has
/// no pair, so [`consent_for`] is what also records its ID in
/// `accepted_warning_ids`.
pub fn resolve_acceptance(warnings: &[PlanWarning], values: &[String]) -> Result<Vec<AcceptedWarning>> {
    use anyhow::bail;
    use std::collections::HashSet;
    let mut pairs = Vec::new();
    let mut codes: HashSet<&str> = HashSet::new();
    let mut ids: HashSet<&str> = HashSet::new();
    for value in values {
        if value == "*" || value.eq_ignore_ascii_case("all") {
            bail!("wildcard warning acceptance is not supported");
        }
        if is_stable_code(value) {
            if !codes.insert(value.as_str()) {
                bail!("warning code {value} was accepted more than once");
            }
            let matches: Vec<&PlanWarning> = warnings
                .iter()
                .filter(|warning| warning.code == *value)
                .collect();
            let warning = match matches.as_slice() {
                [warning] => *warning,
                [] => bail!("unknown warning code: {value}"),
                _ => bail!(
                    "warning code {value} names {} warnings in this plan; it must name exactly one",
                    matches.len()
                ),
            };
            // A stable code names one Hard warning. It may or may not be an
            // H1: a coded Hard warning still has to be listed separately, and
            // `validate_accepted` still demands the boolean confirmation for
            // every H1. Accepting by code is never weaker than by ID.
            if warning.severity != WarningSeverity::Hard {
                bail!("warning code {value} does not name a hard warning");
            }
            if !ids.insert(warning.id.as_str()) {
                bail!("warning {} was accepted more than once", warning.id);
            }
            pairs.push(AcceptedWarning {
                code: value.clone(),
                id: warning.id.clone(),
            });
            continue;
        }
        let warning = warnings
            .iter()
            .find(|warning| warning.id == *value)
            .ok_or_else(|| anyhow::anyhow!("unknown warning ID: {value}"))?;
        if warning.severity != WarningSeverity::Hard {
            bail!("warning {value} is soft and has no accept control");
        }
        if !warning.code.is_empty() {
            bail!(
                "warning {value} has the stable code {}; accept the code, not the ID",
                warning.code
            );
        }
        if !ids.insert(warning.id.as_str()) {
            bail!("warning {} was accepted more than once", warning.id);
        }
    }
    Ok(pairs)
}

/// Every value a caller needs to accept all hard warnings of one plan: the
/// stable code when the warning has one, else its ID. Used by tests and by
/// non-interactive callers; it is deliberately not a CLI default.
pub fn acceptance_values(warnings: &[PlanWarning]) -> Vec<String> {
    warnings
        .iter()
        .filter(|warning| warning.severity.is_hard())
        .map(|warning| {
            if warning.code.is_empty() {
                warning.id.clone()
            } else {
                warning.code.clone()
            }
        })
        .collect()
}

/// Target live-state identity: firmware, park class and the installed receipt
/// set. It is deliberately not the raw vehicle age (that changes every poll)
/// or mutable file bytes (plan priors already cover managed files).
pub fn live_state_identity(paths: &Paths, firmware: &str) -> Result<String> {
    let vehicle = vehicle::read(paths);
    let park = if vehicle.parked {
        "parked"
    } else if vehicle.known {
        "unparked"
    } else {
        "unknown"
    };
    let mut installed = Installed::all(paths)?;
    installed.sort_by(|a, b| a.id.cmp(&b.id));
    let mut lines = vec![
        LIVE_STATE_FORMAT.to_string(),
        format!("firmware={firmware}"),
        format!("vehicle={park}"),
    ];
    for receipt in &installed {
        lines.push(format!(
            "package={}@{}:{}:{}",
            receipt.id, receipt.version, receipt.manifest_sha256, receipt.lineage
        ));
    }
    Ok(sha256_bytes(lines.join("\n").as_bytes()))
}

/// Validate a consent document against one plan without touching live state.
/// The state check is repeated under the mutation lock by the engine.
///
/// The control is the paired record, not a UI check: every coded H1 must have
/// its `(code, id)` pair, every uncoded hard warning its ID, and
/// `accepted_warning_ids` must be exactly the resolved ID set. A code accepted
/// for a different plan can never satisfy a rebuilt plan.
pub fn validate_accepted(warnings: &[PlanWarning], consent: &Consent) -> Result<()> {
    use anyhow::bail;
    use std::collections::HashSet;
    let hard: Vec<&PlanWarning> = warnings
        .iter()
        .filter(|warning| warning.severity == WarningSeverity::Hard)
        .collect();
    let mut codes: HashSet<&str> = HashSet::new();
    let mut pair_ids: HashSet<&str> = HashSet::new();
    for pair in &consent.accepted_warnings {
        if pair.code.is_empty() || pair.id.is_empty() {
            bail!("accepted warnings need both a code and a resolved ID");
        }
        if !codes.insert(pair.code.as_str()) {
            bail!("warning code {} was accepted more than once", pair.code);
        }
        if !pair_ids.insert(pair.id.as_str()) {
            bail!("warning {} was accepted more than once", pair.id);
        }
        let warning = hard
            .iter()
            .find(|warning| warning.id == pair.id)
            .ok_or_else(|| {
                anyhow::anyhow!("unknown hard warning ID: {} ({})", pair.id, pair.code)
            })?;
        if warning.code != pair.code {
            bail!(
                "warning {} is {} in this plan, not {}",
                pair.id,
                if warning.code.is_empty() {
                    "uncoded"
                } else {
                    warning.code.as_str()
                },
                pair.code
            );
        }
    }
    let mut accepted_ids: HashSet<&str> = pair_ids.clone();
    let mut seen_ids: HashSet<&str> = HashSet::new();
    for id in &consent.accepted_warning_ids {
        if id == "*" || id.eq_ignore_ascii_case("all") {
            bail!("wildcard warning acceptance is not supported");
        }
        if !seen_ids.insert(id.as_str()) {
            bail!("warning {id} was accepted more than once");
        }
        let warning = hard
            .iter()
            .find(|warning| &warning.id == id)
            .ok_or_else(|| anyhow::anyhow!("unknown warning ID: {id}"))?;
        if !warning.code.is_empty() && !pair_ids.contains(warning.id.as_str()) {
            bail!(
                "warning {id} has the stable code {}; accept the code, not the ID",
                warning.code
            );
        }
        if warning.code.is_empty() {
            accepted_ids.insert(warning.id.as_str());
        }
    }
    for pair in &consent.accepted_warnings {
        if !seen_ids.contains(pair.id.as_str()) {
            bail!(
                "accepted warning {} is missing from accepted_warning_ids",
                pair.id
            );
        }
    }
    for warning in &hard {
        if !accepted_ids.contains(warning.id.as_str()) {
            bail!(
                "hard warning {} ({}) must be accepted separately with its code or ID",
                warning.id,
                warning.title
            );
        }
        if warning.h1 && !consent.confirm_h1 {
            bail!(
                "hard warning {} is irreversible/destructive and requires typed confirmation",
                warning.id
            );
        }
    }
    Ok(())
}

/// Resolve CLI/HTTP acceptance values into a consent: the pairs plus the full
/// accepted ID set. Both are filled from the same resolution so they can never
/// disagree, and a code-less warning contributes its ID to the list even
/// though it has no pair.
pub fn consent_for(warnings: &[PlanWarning], values: &[String], confirm_h1: bool) -> Result<Consent> {
    let accepted_warnings = resolve_acceptance(warnings, values)?;
    let mut accepted_warning_ids: Vec<String> = accepted_warnings
        .iter()
        .map(|pair| pair.id.clone())
        .collect();
    for value in values {
        if is_stable_code(value) {
            continue;
        }
        let warning = warnings
            .iter()
            .find(|warning| warning.id == *value)
            .ok_or_else(|| anyhow::anyhow!("unknown warning ID: {value}"))?;
        if warning.code.is_empty() {
            accepted_warning_ids.push(warning.id.clone());
        }
    }
    accepted_warning_ids.sort();
    accepted_warning_ids.dedup();
    Ok(Consent {
        plan_id: String::new(),
        consent_fp: String::new(),
        accepted_warnings,
        accepted_warning_ids,
        confirm_h1,
    })
}

/// A relation declaration is internally valid but cannot be realised by this
/// manager build. This is the explicit fail-closed path for migration work.
pub fn unsupported_relation(conflict: &Conflict) -> String {
    format!(
        "capability conflict {}@{} (severity {:?}) is declared but capability policy is not implemented in this manager build",
        conflict.name, conflict.version, conflict.severity
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Manifest;
    use serde_json::json;

    fn manifest(value: serde_json::Value) -> Manifest {
        Manifest::from_json(&serde_json::to_vec(&value).unwrap()).unwrap()
    }

    fn system_manifest() -> Manifest {
        let hash = "a".repeat(64);
        manifest(json!({
            "schema": 2,
            "id": "demo",
            "version": "1.0.0",
            "class": "mod",
            "scope": "system",
            "lineage": "scourge.demo",
            "firmware": ["FW"],
            "arch": ["x86_64"],
            "payload": [
                {"path": "qml", "sha256": hash, "size": 1},
                {"path": "unit", "sha256": hash, "size": 1}
            ],
            "files": [
                {"payload": "qml", "destination": "/rw_data/demo/Page.qml",
                 "sha256": hash, "size": 1, "prior": {"kind": "absent"}},
                {"payload": "unit", "destination": "/etc/systemd/system/demo.service",
                 "sha256": hash, "size": 1, "prior": {"kind": "absent"}}
            ],
            "services": [
                {"unit": "demo.service", "enable": true, "start": "require"}
            ],
            "system_changes": [
                {"kind": "vendor-copy", "source": "/usr/bin/dbus-send",
                 "destination": "/rw_data/demo/vendor/Page.qml", "sha256": hash},
                {"kind": "file-retire", "path": "/rw_data/demo/old.qml", "reason": "test"}
            ],
            "validation": {"level": "vm-validated", "facets": [{"name": "ui", "level": "vm-validated"}]}
        }))
    }

    #[test]
    fn airplay_owner_override_is_h1() {
        let facts = WarningFacts {
            provides: vec!["airplay.owner-override".into()],
            ..WarningFacts::default()
        };
        let warnings = build(&facts);
        let warning = warnings
            .iter()
            .find(|warning| warning.family == "airplay-owner-override")
            .expect("owner override warning");
        assert!(warning.h1);
        assert!(warning.accept_required);
    }

    #[test]
    fn warning_ids_are_stable_and_content_derived() {
        let a = warning_id("vendor-copy", &["/a".into(), "/b".into()]);
        let b = warning_id("vendor-copy", &["/b".into(), "/a".into(), "/a".into()]);
        assert_eq!(a, b);
        assert_ne!(a, warning_id("vendor-copy", &["/a".into()]));
        assert!(a.starts_with("warn-"));
        assert_eq!(a.len(), "warn-".len() + 16);
    }

    #[test]
    fn families_are_platform_classified() {
        let warnings = build(&WarningFacts::from_manifest(&system_manifest(), &[]));
        let family = |name: &str| warnings.iter().find(|w| w.family == name).unwrap();
        assert_eq!(family("scope-system").severity, WarningSeverity::Hard);
        assert_eq!(family("vendor-copy").severity, WarningSeverity::Hard);
        assert_eq!(family("file-retire").severity, WarningSeverity::Hard);
        assert!(family("file-retire").h1);
        assert_eq!(family("service-outage").severity, WarningSeverity::Hard);
        assert_eq!(family("multi-step").severity, WarningSeverity::Hard);
        assert_eq!(family("validation-not-car").severity, WarningSeverity::Soft);
        assert_eq!(family("missing-car-evidence").severity, WarningSeverity::Soft);
        assert!(warnings.iter().all(|w| w.accept_required == w.severity.is_hard()));
    }

    #[test]
    fn package_ui_and_start_try_are_warned() {
        let hash = "b".repeat(64);
        let m = manifest(json!({
            "schema": 2,
            "id": "demo",
            "version": "1.0.0",
            "class": "app",
            "scope": "package",
            "lineage": "scourge.demo",
            "firmware": ["FW"],
            "arch": ["x86_64"],
            "payload": [
                {"path": "qml", "sha256": hash, "size": 1},
                {"path": "unit", "sha256": hash, "size": 1}
            ],
            "files": [
                {"payload": "qml", "destination": "/rw_data/demo/tile.qml",
                 "sha256": hash, "size": 1, "prior": {"kind": "absent"}},
                {"payload": "unit", "destination": "/etc/systemd/system/demo.service",
                 "sha256": hash, "size": 1, "prior": {"kind": "absent"}}
            ],
            "ui": {"tiles": [{
                "tile_id": "demo", "display_name": "Demo",
                "tile_qml": "/rw_data/demo/tile.qml",
                "page_qml": "/rw_data/demo/tile.qml",
                "icon": "/rw_data/demo/tile.qml"
            }]},
            "services": [{"unit": "demo.service", "enable": true, "start": "try"}]
        }));
        let warnings = build(&WarningFacts::from_manifest(&m, &[]));
        assert!(warnings.iter().any(|w| w.family == "package-ui" && w.severity.is_hard()));
        assert!(warnings.iter().any(|w| w.family == "start-try" && !w.accept_required));
    }

    #[test]
    fn consent_fingerprint_is_deterministic_and_covers_every_input() {
        let no_pairs: [AcceptedWarning; 0] = [];
        let pair = AcceptedWarning {
            code: BUNDLE_UNSIGNED.into(),
            id: "warn-unsigned".into(),
        };
        let base = consent_fingerprint(
            "p",
            "b",
            "unsigned",
            0,
            &["w1".into()],
            &no_pairs,
            "live",
        );
        assert_eq!(
            base,
            consent_fingerprint("p", "b", "unsigned", 0, &["w1".into()], &no_pairs, "live")
        );
        for changed in [
            consent_fingerprint("p2", "b", "unsigned", 0, &["w1".into()], &no_pairs, "live"),
            consent_fingerprint("p", "b2", "unsigned", 0, &["w1".into()], &no_pairs, "live"),
            consent_fingerprint("p", "b", "signed:k", 0, &["w1".into()], &no_pairs, "live"),
            consent_fingerprint("p", "b", "unsigned", 1, &["w1".into()], &no_pairs, "live"),
            consent_fingerprint("p", "b", "unsigned", 0, &["w2".into()], &no_pairs, "live"),
            consent_fingerprint(
                "p",
                "b",
                "unsigned",
                0,
                &["w1".into()],
                &[pair.clone()],
                "live",
            ),
            consent_fingerprint(
                "p",
                "b",
                "unsigned",
                0,
                &["w1".into()],
                &[AcceptedWarning {
                    code: BUNDLE_UNSIGNED.into(),
                    id: "warn-other".into(),
                }],
                "live",
            ),
            consent_fingerprint("p", "b", "unsigned", 0, &["w1".into()], &no_pairs, "live2"),
        ] {
            assert_ne!(base, changed);
        }
        // The pair order is normalized: the same set hashes the same way.
        let a = AcceptedWarning {
            code: BUNDLE_UNSIGNED.into(),
            id: "warn-a".into(),
        };
        let b = AcceptedWarning {
            code: REMOVE_UNSIGNED_BUNDLE.into(),
            id: "warn-b".into(),
        };
        assert_eq!(
            consent_fingerprint(
                "p",
                "b",
                "unsigned",
                0,
                &["w1".into()],
                &[b.clone(), a.clone()],
                "live"
            ),
            consent_fingerprint(
                "p",
                "b",
                "unsigned",
                0,
                &["w1".into()],
                &[a, b],
                "live"
            )
        );
    }

    #[test]
    fn consent_fingerprint_format_is_pinned_for_signed_bundles() {
        // Pinned regression for the `scourge-consent-v2` format: a signed
        // schema-2 plan consents with this exact digest for these inputs. A
        // change here is a consent-format version bump and must expire consent
        // loudly (`consent-expired`), never silently re-accept old approvals.
        let pinned = consent_fingerprint(
            &"a".repeat(64),
            &"b".repeat(64),
            "signed:owner-key",
            7,
            &[
                "warn-0000000000000000".into(),
                "warn-1111111111111111".into(),
            ],
            &[],
            &"c".repeat(64),
        );
        assert_eq!(
            pinned,
            "b2fb9cae4a6eaecf81e07f9ada5cdbe7c13e5555af90256e101683201b3b0082"
        );
        // Field order and delimiters are part of the pin: swapping two values
        // must not reproduce it.
        assert_ne!(
            pinned,
            consent_fingerprint(
                &"b".repeat(64),
                &"a".repeat(64),
                "signed:owner-key",
                7,
                &[
                    "warn-0000000000000000".into(),
                    "warn-1111111111111111".into()
                ],
                &[],
                &"c".repeat(64),
            )
        );
    }

    fn legacy_wifi_style_manifest() -> Manifest {
        let hash = "c".repeat(64);
        manifest(json!({
            "schema": 1,
            "id": "legacy",
            "version": "1.0.0",
            "class": "mod",
            "firmware": ["FW"],
            "arch": ["x86_64"],
            "payload": [{"path": "unit", "sha256": hash, "size": 1}],
            "files": [{
                "payload": "unit",
                "destination": "/etc/systemd/system/legacy.service",
                "sha256": hash,
                "size": 1,
                "prior": {"kind": "absent"}
            }],
            "services": [{"unit": "legacy.service", "enabled": true, "active": true}],
            "operations": [{"name": "update-gates", "version": 1}]
        }))
    }

    #[test]
    fn no_unsigned_trust_label_can_suppress_the_h1() {
        let manifest = legacy_wifi_style_manifest();
        for trust in ["unsigned", "repo-trust", "unsigned:repo-trust", "", "builtin"] {
            let facts = WarningFacts::from_context(&manifest, &[], trust, "permissioned");
            let warnings = build(&facts);
            let warning = warnings
                .iter()
                .find(|w| w.family == "unsigned-bundle")
                .unwrap_or_else(|| panic!("no unsigned warning for trust {trust:?}"));
            assert!(warning.h1, "trust {trust:?} lost the H1");
            assert!(warning.accept_required);
        }
        let signed = WarningFacts::from_context(&manifest, &[], "signed:owner-key", "permissioned");
        assert!(!build(&signed)
            .iter()
            .any(|w| w.family == "unsigned-bundle"));
    }

    #[test]
    fn schema_one_effects_are_classified_not_exempt() {
        let manifest = legacy_wifi_style_manifest();
        let warnings = build(&WarningFacts::from_context(
            &manifest,
            &[],
            "repo-trust",
            "root",
        ));
        let family = |name: &str| {
            warnings
                .iter()
                .find(|w| w.family == name)
                .unwrap_or_else(|| panic!("schema 1 lost the {name} family"))
        };
        assert!(family("unsigned-bundle").h1);
        assert!(family("root-mode").h1);
        // `class: mod` infers system scope under schema 1.
        assert_eq!(family("scope-system").severity, WarningSeverity::Hard);
        assert_eq!(family("service-outage").severity, WarningSeverity::Hard);
        assert_eq!(family("multi-step").severity, WarningSeverity::Hard);
        // Schema 1 cannot declare validation, so the evidence disclosure stays.
        assert_eq!(family("validation-not-car").severity, WarningSeverity::Soft);
        // Schema-2-only facts stay empty rather than invented.
        for absent in ["package-ui", "replaces-installed", "vendor-copy"] {
            assert!(
                !warnings.iter().any(|w| w.family == absent),
                "schema 1 invented {absent}"
            );
        }
    }

    fn synthetic_warnings() -> Vec<PlanWarning> {
        let hard = PlanWarning {
            id: "warn-hard".into(),
            code: String::new(),
            family: "x".into(),
            severity: WarningSeverity::Hard,
            h1: false,
            title: "t".into(),
            body: "b".into(),
            changes: vec![],
            rollback: "r".into(),
            accept_required: true,
        };
        let h1 = PlanWarning {
            id: "warn-h1".into(),
            h1: true,
            ..hard.clone()
        };
        let coded = PlanWarning {
            id: "warn-coded".into(),
            code: BUNDLE_UNSIGNED.into(),
            ..h1.clone()
        };
        let soft = PlanWarning {
            id: "warn-soft".into(),
            severity: WarningSeverity::Soft,
            accept_required: false,
            ..hard.clone()
        };
        vec![hard, h1, coded, soft]
    }

    #[test]
    fn accepted_ids_are_strict() {
        let all = synthetic_warnings();
        let consent = |ids: &[&str], pairs: &[(&str, &str)], confirm| Consent {
            plan_id: String::new(),
            consent_fp: String::new(),
            accepted_warnings: pairs
                .iter()
                .map(|(code, id)| AcceptedWarning {
                    code: (*code).into(),
                    id: (*id).into(),
                })
                .collect(),
            accepted_warning_ids: ids.iter().map(|id| (*id).into()).collect(),
            confirm_h1: confirm,
        };
        let pair = [("bundle.unsigned", "warn-coded")];
        assert!(validate_accepted(&all, &consent(&[], &[], false)).is_err());
        assert!(validate_accepted(&all, &consent(&["warn-hard"], &[], false)).is_err());
        assert!(validate_accepted(
            &all,
            &consent(&["warn-hard", "warn-h1"], &[], false)
        )
        .is_err());
        assert!(validate_accepted(
            &all,
            &consent(&["warn-hard", "warn-h1", "warn-coded"], &pair, true)
        )
        .is_ok());
        assert!(validate_accepted(
            &all,
            &consent(&["warn-hard", "warn-hard"], &pair, true)
        )
        .is_err());
        assert!(validate_accepted(
            &all,
            &consent(&["warn-hard", "warn-soft"], &pair, true)
        )
        .is_err());
        assert!(validate_accepted(&all, &consent(&["*"], &pair, true)).is_err());
        assert!(validate_accepted(
            &all,
            &consent(&["warn-hard", "warn-nope"], &pair, true)
        )
        .is_err());
        // A pair that is not mirrored in the compatibility ID list is refused.
        assert!(validate_accepted(&all, &consent(&["warn-hard", "warn-h1"], &pair, true)).is_err());
    }

    #[test]
    fn a_stable_code_resolves_to_exactly_one_h1_and_records_both() {
        let all = synthetic_warnings();
        let pairs = resolve_acceptance(
            &all,
            &[
                BUNDLE_UNSIGNED.into(),
                "warn-hard".into(),
                "warn-h1".into(),
            ],
        )
        .unwrap();
        assert_eq!(
            pairs,
            vec![AcceptedWarning {
                code: BUNDLE_UNSIGNED.into(),
                id: "warn-coded".into(),
            }]
        );
        let consent = consent_for(
            &all,
            &[
                BUNDLE_UNSIGNED.into(),
                "warn-hard".into(),
                "warn-h1".into(),
            ],
            true,
        )
        .unwrap();
        assert_eq!(consent.accepted_warnings, pairs);
        assert!(consent
            .accepted_warning_ids
            .contains(&"warn-coded".into()));
        assert!(consent.accepted_warning_ids.contains(&"warn-hard".into()));
        assert!(validate_accepted(&all, &consent).is_ok());
        // The compatibility list is exactly the resolved ID set.
        assert_eq!(
            consent.accepted_warning_ids,
            vec![
                "warn-coded".to_string(),
                "warn-h1".to_string(),
                "warn-hard".to_string()
            ]
        );
    }

    #[test]
    fn unknown_duplicate_and_id_only_coded_acceptance_fail() {
        let all = synthetic_warnings();
        // A stable code with no warning in this plan is an unknown code, not
        // an unknown ID - even though it is a code this build knows.
        let err = resolve_acceptance(&all, &[CATALOG_UNSIGNED.into()]).unwrap_err();
        assert!(
            format!("{err:#}").contains("unknown warning code: catalog.unsigned"),
            "{err:#}"
        );
        let err = resolve_acceptance(
            &all,
            &[BUNDLE_UNSIGNED.into(), BUNDLE_UNSIGNED.into()],
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("more than once"), "{err:#}");
        // Accepting a coded H1 by its ID is not enough, and accepting the code
        // and then the ID fails as a duplicate ID.
        let err = resolve_acceptance(&all, &["warn-coded".into()]).unwrap_err();
        assert!(format!("{err:#}").contains("accept the code"), "{err:#}");
        let err = resolve_acceptance(
            &all,
            &[BUNDLE_UNSIGNED.into(), "warn-coded".into()],
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("accept the code"), "{err:#}");
        // The code then a different coded warning's ID is fine only when that
        // ID is uncoded; the duplicate rule is about the same resolved ID.
        let soft = resolve_acceptance(&all, &["warn-soft".into()]).unwrap_err();
        assert!(format!("{soft:#}").contains("soft"), "{soft:#}");
        assert!(resolve_acceptance(&all, &["warn-nope".into()])
            .unwrap_err()
            .to_string()
            .contains("unknown warning ID"));
        assert!(
            resolve_acceptance(&all, &["*".into()])
                .unwrap_err()
                .to_string()
                .contains("wildcard")
        );
    }

    #[test]
    fn plan_kind_selects_the_stable_unsigned_code() {
        assert_eq!(PlanKind::Apply.unsigned_code(), BUNDLE_UNSIGNED);
        assert_eq!(PlanKind::Migrate.unsigned_code(), BUNDLE_UNSIGNED);
        assert_eq!(PlanKind::Remove.unsigned_code(), REMOVE_UNSIGNED_BUNDLE);
        for (kind, code) in [
            (PlanKind::Apply, BUNDLE_UNSIGNED),
            (PlanKind::Migrate, BUNDLE_UNSIGNED),
            (PlanKind::Remove, REMOVE_UNSIGNED_BUNDLE),
        ] {
            let warnings = build(&WarningFacts {
                plan_kind: kind,
                unsigned_bundle: true,
                ..WarningFacts::default()
            });
            let warning = warnings
                .iter()
                .find(|warning| warning.family == "unsigned-bundle")
                .unwrap();
            assert_eq!(warning.code, code);
            assert!(warning.h1);
            // The generated ID is unchanged by the code.
            assert_eq!(warning.id, warning_id("unsigned-bundle", &[]));
        }
        // Every known code is a code this build accepts; the undocumented
        // spellings are not silently treated as codes.
        for code in STABLE_CODES {
            assert!(is_stable_code(code));
        }
        assert!(!is_stable_code("bundle.unsign"));
        assert!(!is_stable_code("warn-0000000000000000"));
    }

    #[test]
    fn an_unsigned_install_from_a_repo_is_an_h1_naming_repo_commit_and_digest() {
        let fact = SourceTrustFact {
            repo: "ssh://git@example.invalid/scourge/wifi".into(),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            artifact_sha256: "a".repeat(64),
            first_install: true,
        };
        let warning = repo_trust_h1(&fact).expect("a first install is an H1");
        assert_eq!(warning.family, "repo-trust");
        assert!(warning.h1);
        assert_eq!(warning.severity, WarningSeverity::Hard);
        assert!(warning.accept_required);
        assert_eq!(warning.title, "First install from a new repository");
        for needle in [&fact.repo, &fact.commit, &fact.artifact_sha256] {
            assert!(warning.body.contains(needle), "{}: {}", needle, warning.body);
            assert!(
                warning.changes.iter().any(|change| change.contains(needle)),
                "{needle} is not named in {:?}",
                warning.changes
            );
        }
        // No signature is verified or required: the H1 is the consent surface.
        assert!(!warning.body.contains("signature verified"));

        // An upgrade from a repository that was already pinned is still an
        // unsigned install: it keeps the H1 (and the same ID, because the ID
        // names the repo, commit and digest), but not the "first install"
        // wording.
        let known = SourceTrustFact {
            first_install: false,
            ..fact.clone()
        };
        let upgrade = repo_trust_h1(&known).expect("an upgrade from a repo is still an H1");
        assert_eq!(upgrade.family, "repo-trust");
        assert!(upgrade.h1 && upgrade.accept_required);
        assert_eq!(upgrade.id, warning.id);
        assert_eq!(upgrade.title, "Unsigned install from a repository");
        assert!(upgrade.body.contains(&fact.commit), "{}", upgrade.body);

        // A signed bundle needs no repo-trust consent.
        let signed = build(&WarningFacts {
            source: Some(fact.clone()),
            ..WarningFacts::default()
        });
        assert!(signed.iter().all(|w| w.family != "repo-trust"));

        // One H1 cannot cover another commit or another repository.
        let mut other = fact.clone();
        other.commit = "fedcba9876543210fedcba9876543210fedcba98".into();
        assert_ne!(repo_trust_h1(&other).unwrap().id, warning.id);
        let mut elsewhere = fact;
        elsewhere.repo = "ssh://git@example.invalid/scourge/other".into();
        assert_ne!(repo_trust_h1(&elsewhere).unwrap().id, warning.id);
    }
}
