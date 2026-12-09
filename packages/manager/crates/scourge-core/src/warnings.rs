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

pub const CONSENT_FORMAT: &str = "scourge-consent-v1";
pub const LIVE_STATE_FORMAT: &str = "scourge-live-state-v1";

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
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanWarning {
    pub id: String,
    pub family: String,
    pub severity: WarningSeverity,
    pub h1: bool,
    pub title: String,
    pub body: String,
    pub changes: Vec<String>,
    pub rollback: String,
    pub accept_required: bool,
}

/// Per-warning consent supplied to apply. There is no wildcard and no
/// "accept all": every Hard warning ID is listed separately.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Consent {
    #[serde(default)]
    pub plan_id: String,
    #[serde(default)]
    pub consent_fp: String,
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

#[derive(Debug, Clone, Default)]
pub struct WarningFacts {
    pub scope: String,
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

#[allow(clippy::too_many_arguments)]
fn push_warning(
    out: &mut Vec<PlanWarning>,
    seen: &mut std::collections::HashSet<String>,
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

    for change in &facts.system_changes {
        let affected = vec![change.affected.clone()];
        let changes = vec![format!("{}: {}", change.kind, change.affected)];
        match change.family {
            "vendor-copy" => push_warning(
                &mut out,
                &mut seen,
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

    if facts.is_multi_step() {
        let mut affected = unique_sorted(
            facts
                .system_changes
                .iter()
                .map(|c| c.kind.clone())
                .chain(facts.operations.iter().cloned())
                .collect(),
        );
        if affected.is_empty() {
            affected.push("plan".into());
        }
        push_warning(
            &mut out,
            &mut seen,
            "multi-step",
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
        push_warning(
            &mut out,
            &mut seen,
            "package-ui",
            WarningSeverity::Hard,
            false,
            "Installs package UI code",
            "Tile, page and settings-control code runs with AppHomeScreen privilege. Only approve bundles from a source you trust (repo trust plus hash pinning is the phase-1 mode); the manager still enforces consent and Park on its own API.".into(),
            items.clone(),
            "Rollback removes the tile, page, assets and control descriptors and restores the previous layout generation.",
            items,
        );
    }

    for conflict in unique_sorted(facts.soft_conflicts.clone()) {
        push_warning(
            &mut out,
            &mut seen,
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

    if facts.validation_level != ValidationLevel::CarValidated {
        let level = validation_level_name(facts.validation_level);
        push_warning(
            &mut out,
            &mut seen,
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

    if facts.validation_level != ValidationLevel::CarValidated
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
/// registry_rev || hard warning IDs || target live-state identity)`.
///
/// The concatenation is newline-delimited with an explicit format marker and
/// every variable field is on its own line, so no field can be confused with
/// another. The hard warning IDs are sorted.
///
/// The manifest schema needs no field of its own: `schema` is part of the
/// canonical plan, so it is already hashed through `plan_sha256` and changing
/// it changes `consent_fp`. Trust is an explicit input because a trust change
/// must expire consent even when the plan bytes are identical. Keeping this
/// list unchanged is what preserves existing (signed) fingerprints; adding an
/// input is a `CONSENT_FORMAT` version bump, not a silent re-acceptance.
pub fn consent_fingerprint(
    plan_sha256: &str,
    bundle_sha256: &str,
    trust_decision: &str,
    registry_rev: u64,
    hard_warning_ids: &[String],
    live_state_identity: &str,
) -> String {
    let mut ids = hard_warning_ids.to_vec();
    ids.sort();
    let payload = format!(
        "{CONSENT_FORMAT}\nplan_sha256={plan_sha256}\nbundle_sha256={bundle_sha256}\ntrust={trust_decision}\nregistry_rev={registry_rev}\nhard_warning_ids={}\nlive_state={live_state_identity}\n",
        ids.join(",")
    );
    sha256_bytes(payload.as_bytes())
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

/// Validate the accepted-ID set without touching live state. The state check
/// is repeated under the mutation lock by the engine.
pub fn validate_accepted(
    warnings: &[PlanWarning],
    accepted_warning_ids: &[String],
    confirm_h1: bool,
) -> Result<()> {
    use anyhow::bail;
    let mut seen = std::collections::HashSet::new();
    for id in accepted_warning_ids {
        if id == "*" || id.eq_ignore_ascii_case("all") {
            bail!("wildcard warning acceptance is not supported");
        }
        if !seen.insert(id.as_str()) {
            bail!("warning {id} was accepted more than once");
        }
        let warning = warnings
            .iter()
            .find(|w| &w.id == id)
            .ok_or_else(|| anyhow::anyhow!("unknown warning ID: {id}"))?;
        if warning.severity != WarningSeverity::Hard {
            bail!("warning {id} is soft and has no accept control");
        }
    }
    for warning in warnings.iter().filter(|w| w.severity.is_hard()) {
        if !seen.contains(warning.id.as_str()) {
            bail!(
                "hard warning {} ({}) must be accepted separately with its ID",
                warning.id,
                warning.title
            );
        }
        if warning.h1 && !confirm_h1 {
            bail!(
                "hard warning {} is irreversible/destructive and requires typed confirmation",
                warning.id
            );
        }
    }
    Ok(())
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
        let base = consent_fingerprint("p", "b", "unsigned", 0, &["w1".into()], "live");
        assert_eq!(base, consent_fingerprint("p", "b", "unsigned", 0, &["w1".into()], "live"));
        for changed in [
            consent_fingerprint("p2", "b", "unsigned", 0, &["w1".into()], "live"),
            consent_fingerprint("p", "b2", "unsigned", 0, &["w1".into()], "live"),
            consent_fingerprint("p", "b", "signed:k", 0, &["w1".into()], "live"),
            consent_fingerprint("p", "b", "unsigned", 1, &["w1".into()], "live"),
            consent_fingerprint("p", "b", "unsigned", 0, &["w2".into()], "live"),
            consent_fingerprint("p", "b", "unsigned", 0, &["w1".into()], "live2"),
        ] {
            assert_ne!(base, changed);
        }
    }

    #[test]
    fn consent_fingerprint_format_is_pinned_for_signed_bundles() {
        // Pinned regression for the `scourge-consent-v1` format: a signed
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
            &"c".repeat(64),
        );
        assert_eq!(
            pinned,
            "dc33a2f3622ddec573620776e318e08d585e18aab4dd8487647500a87dcf374c"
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

    #[test]
    fn accepted_ids_are_strict() {
        let hard = PlanWarning {
            id: "warn-hard".into(),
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
        let soft = PlanWarning {
            id: "warn-soft".into(),
            severity: WarningSeverity::Soft,
            accept_required: false,
            ..hard.clone()
        };
        let all = vec![hard, h1, soft];
        assert!(validate_accepted(&all, &[], false).is_err());
        assert!(validate_accepted(&all, &["warn-hard".into()], false).is_err());
        assert!(validate_accepted(&all, &["warn-hard".into(), "warn-h1".into()], false).is_err());
        assert!(validate_accepted(
            &all,
            &["warn-hard".into(), "warn-h1".into()],
            true
        )
        .is_ok());
        assert!(validate_accepted(&all, &["warn-hard".into(), "warn-hard".into()], true).is_err());
        assert!(validate_accepted(&all, &["warn-hard".into(), "warn-soft".into()], true).is_err());
        assert!(validate_accepted(&all, &["*".into()], true).is_err());
        assert!(validate_accepted(&all, &["warn-hard".into(), "warn-nope".into()], true).is_err());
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
