// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Transaction planning, journaling, apply, recovery and removal.

use crate::builtin;
use crate::gates::{Gates, Limits};
use crate::manifest::{
    Bundle, Capability, Conflict, ConflictKind, ConflictSeverity, FileSpec, Manifest, MicomRequest,
    PriorState, ReplaceSpec, ServiceSpec, ServiceStart, SystemChange,
    SCHEMA_2, version_matches_capability, version_matches_package,
};
use crate::source::SourceProvenance;
use crate::state::{
    backup_path, default_packages, new_transaction_id, Config, FileRecord, Installed, InstalledTile,
    OperationRecord, Paths, Receipt,
};
use crate::util::{
    self, atomic_write, copy_file_with_metadata, free_space, read_bytes,
    reject_symlink_destination, remount_root_rw, sha256_bytes, sha256_file,
};
use crate::warnings::{
    self, hard_warning_ids, live_state_identity, validate_accepted, AcceptedWarning, Consent,
    PlanWarning,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Expected {
    Absent,
    Sha256 { value: String },
}

/// A plan whose consent or live-state basis changed. Callers map this to
/// HTTP 409 `stale_plan`; the engine still fails closed if a caller ignores it.
#[derive(Debug)]
pub struct StalePlan(pub String);

impl std::fmt::Display for StalePlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "stale plan: {}", self.0)
    }
}

impl std::error::Error for StalePlan {}

pub fn stale_plan(message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(StalePlan(message.into()))
}

pub fn is_stale_plan(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| cause.is::<StalePlan>())
}

impl Expected {
    pub fn describe(&self) -> String {
        match self {
            Expected::Absent => "absent".into(),
            Expected::Sha256 { value } => format!("sha256:{}", &value[..12.min(value.len())]),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Mutation {
    pub destination: String,
    pub expected: Expected,
    pub result_sha256: Option<String>,
    #[serde(skip)]
    pub contents: Option<Vec<u8>>,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub preserve_xattrs: bool,
    /// Copy the SMACK labels from this file instead of from the live bytes the
    /// write replaces. A restored snapshot entry carries the labels the legacy
    /// install had, while the live file may carry the package's; the inverse
    /// always restores from the copy it verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xattr_source: Option<PathBuf>,
    pub description: String,
    #[serde(skip)]
    pub remove: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DirectorySpec {
    pub path: String,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanTile {
    pub tile_id: String,
    pub order: u32,
    pub display_name: String,
    #[serde(default)]
    pub tile_qml: String,
    #[serde(default)]
    pub page_qml: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub allow_driving: bool,
    #[serde(default = "crate::manifest::default_qml_generation")]
    pub qml_generation: u32,
}

/// A concrete, previewable plan. Apply consent is keyed by
/// `accepted_warning_ids`; there is deliberately no `accept_warnings` alias.
/// All fields are part of the canonical plan or the consent fingerprint; see
/// `crate::warnings` for the canonicalization contract.
#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub id: String,
    pub version: String,
    pub display_name: String,
    pub manifest_sha256: String,
    pub protected: bool,
    pub removable: bool,
    pub requires_reboot: bool,
    pub provenance: String,
    pub mutations: Vec<Mutation>,
    pub directories: Vec<DirectorySpec>,
    pub services: Vec<ServiceSpec>,
    pub operations: Vec<String>,
    pub notes: Vec<String>,
    pub micom: Vec<MicomRequest>,
    pub schema: u32,
    pub lineage: String,
    pub scope: String,
    pub provides: Vec<Capability>,
    pub requires: Vec<Capability>,
    pub conflicts: Vec<Conflict>,
    pub replaces: Vec<String>,
    pub replace_specs: Vec<ReplaceSpec>,
    pub retire_services: Vec<String>,
    pub tiles: Vec<PlanTile>,
    /// `ui.contributions@1` descriptors this package owns. The apply writes
    /// them into the installed receipt; the registry publisher derives the
    /// host registry from receipts, never from the bundle.
    pub contributions: Vec<crate::manifest::ContributionDescriptor>,
    pub limits: Limits,
    pub system_steps: Vec<String>,
    pub warnings: Vec<PlanWarning>,
    pub firmware: String,
    pub bundle_sha256: String,
    pub trust_decision: String,
    /// The source pin these bytes came from, supplied by the manager from
    /// `sources.lock`. `None` for a local/USB bundle: a bundle cannot carry
    /// provenance of its own, because manifest parsing rejects unknown fields.
    pub source: Option<SourceProvenance>,
    pub registry_rev: u64,
    pub live_state: String,
    pub plan_sha256: String,
    pub plan_id: String,
    pub consent_fp: String,
    /// Set only by A2 `migrate`. It carries the legacy id, the selected set, the
    /// approved catalog digest, the host restore variant and the exact files
    /// the plan retires. It is part of the canonical plan, so it is inside
    /// `plan_sha256` and `consent_fp`: a changed catalog or set is a different
    /// fingerprint, never an inherited acceptance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub migration: Option<crate::migrate::PlanMigration>,
    /// Set only by the ordered inverse of A2 `migrate` (`remove_migrated`). It
    /// carries the migration id, the snapshot digest, the exact files the
    /// inverse removes and restores, the captured service state and the legacy
    /// receipt it restores. It is part of the canonical plan, so it is inside
    /// `plan_sha256` and `consent_fp`: a rewritten snapshot or a changed host
    /// file is a different fingerprint, never an inherited acceptance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remove_migration: Option<crate::remove_migrated::PlanRemoveMigrated>,
}

#[derive(Debug, Serialize)]
pub struct PlanView<'a> {
    pub id: &'a str,
    pub version: &'a str,
    pub display_name: &'a str,
    pub protected: bool,
    pub removable: bool,
    pub requires_reboot: bool,
    pub provenance: &'a str,
    pub operations: &'a [String],
    pub notes: &'a [String],
    pub micom: &'a [MicomRequest],
    pub schema: u32,
    pub lineage: &'a str,
    pub scope: &'a str,
    pub replaces: &'a [String],
    pub system_steps: &'a [String],
    pub warnings: &'a [PlanWarning],
    pub firmware: &'a str,
    pub trust: &'a str,
    pub source: Option<&'a SourceProvenance>,
    pub registry_rev: u64,
    pub live_state: &'a str,
    pub plan_id: &'a str,
    pub plan_sha256: &'a str,
    pub consent_fp: &'a str,
    pub contributions: &'a [crate::manifest::ContributionDescriptor],
    pub tiles: &'a [PlanTile],
    pub files: Vec<PlanFileView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub migration: Option<&'a crate::migrate::PlanMigration>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remove_migration: Option<&'a crate::remove_migrated::PlanRemoveMigrated>,
}

#[derive(Debug, Serialize)]
pub struct PlanFileView<'a> {
    pub destination: &'a str,
    pub action: &'static str,
    pub expected: String,
    pub result: Option<&'a str>,
    pub description: &'a str,
}

impl Plan {
    pub fn view(&self) -> PlanView<'_> {
        PlanView {
            id: &self.id,
            version: &self.version,
            display_name: &self.display_name,
            protected: self.protected,
            removable: self.removable,
            requires_reboot: self.requires_reboot,
            provenance: &self.provenance,
            operations: &self.operations,
            notes: &self.notes,
            micom: &self.micom,
            schema: self.schema,
            lineage: &self.lineage,
            scope: &self.scope,
            replaces: &self.replaces,
            system_steps: &self.system_steps,
            warnings: &self.warnings,
            firmware: &self.firmware,
            trust: &self.trust_decision,
            source: self.source.as_ref(),
            registry_rev: self.registry_rev,
            live_state: &self.live_state,
            plan_id: &self.plan_id,
            plan_sha256: &self.plan_sha256,
            consent_fp: &self.consent_fp,
            contributions: &self.contributions,
            tiles: &self.tiles,
            migration: self.migration.as_ref(),
            remove_migration: self.remove_migration.as_ref(),
            files: self
                .mutations
                .iter()
                .map(|m| PlanFileView {
                    destination: &m.destination,
                    action: if m.remove { "remove" } else { "write" },
                    expected: m.expected.describe(),
                    result: m.result_sha256.as_deref(),
                    description: &m.description,
                })
                .collect(),
        }
    }

    /// Deterministic canonical content. `serde_json` objects are key-sorted,
    /// mutation order is semantic and warning order is already deterministic.
    /// Consent fields (`plan_id`, `consent_fp`, live state) are deliberately
    /// excluded so they can be derived from this value.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>> {
        let services: Vec<serde_json::Value> = self
            .services
            .iter()
            .map(|s| {
                let mut value = serde_json::json!({
                    "unit": s.unit,
                    "enable": s.enable,
                    "start": s.start,
                    "runtime_control": s.runtime_control,
                });
                // A declared listener only enters consent when there is one, so
                // existing manifests keep their canonical bytes (docs/28).
                if !s.listen.is_empty() {
                    if let Some(object) = value.as_object_mut() {
                        object.insert(
                            "listen".to_string(),
                            serde_json::to_value(&s.listen).unwrap_or(serde_json::Value::Null),
                        );
                    }
                }
                value
            })
            .collect();
        let mutations: Vec<serde_json::Value> = self
            .mutations
            .iter()
            .map(|m| {
                let mut value = serde_json::json!({
                    "destination": m.destination,
                    "expected": m.expected,
                    "result_sha256": m.result_sha256,
                    "mode": m.mode,
                    "uid": m.uid,
                    "gid": m.gid,
                    "preserve_xattrs": m.preserve_xattrs,
                    "description": m.description,
                    "remove": m.remove,
                });
                // A named label source only enters consent when there is one,
                // so no package plan's canonical bytes change.
                if let Some(source) = &m.xattr_source {
                    if let Some(object) = value.as_object_mut() {
                        object.insert(
                            "xattr_source".to_string(),
                            serde_json::Value::String(source.to_string_lossy().to_string()),
                        );
                    }
                }
                value
            })
            .collect();
        let tiles: Vec<serde_json::Value> = self
            .tiles
            .iter()
            .map(|t| {
                serde_json::json!({
                    "tile_id": t.tile_id,
                    "order": t.order,
                    "display_name": t.display_name,
                    "tile_qml": t.tile_qml,
                    "page_qml": t.page_qml,
                    "icon": t.icon,
                    "allow_driving": t.allow_driving,
                })
            })
            .collect();
        let mut value = serde_json::json!({
            "canon": "scourge-plan-v1",
            "id": self.id,
            "version": self.version,
            "display_name": self.display_name,
            "schema": self.schema,
            "lineage": self.lineage,
            "scope": self.scope,
            "manifest_sha256": self.manifest_sha256,
            "protected": self.protected,
            "removable": self.removable,
            "requires_reboot": self.requires_reboot,
            "provenance": self.provenance,
            "operations": self.operations,
            "notes": self.notes,
            "micom": self.micom,
            "mutations": mutations,
            "services": services,
            "provides": self.provides,
            "conflicts": self.conflicts,
            "replaces": self.replaces,
            "replace_specs": self.replace_specs,
            "retire_services": self.retire_services,
            "tiles": tiles,
            "contributions": self.contributions,
            "limits": self.limits,
            "system_steps": self.system_steps,
            "warnings": self.warnings,
            "firmware": self.firmware,
        });
        // A package's dependencies only enter consent when it declares any,
        // so existing plans with empty `requires` keep their canonical bytes.
        if !self.requires.is_empty() {
            if let Some(object) = value.as_object_mut() {
                object.insert("requires".to_string(), serde_json::to_value(&self.requires)?);
            }
        }
        // The migration facts are part of consent: the approved catalog
        // digest, the selected set, the restored host variant and the retired
        // files all enter the canonical plan, so `consent_fp` covers them and
        // a changed catalog is a stale plan rather than an inherited consent.
        if let Some(migration) = &self.migration {
            if let Some(object) = value.as_object_mut() {
                object.insert("migration".to_string(), serde_json::to_value(migration)?);
            }
        }
        // The inverse facts are part of consent for the same reason: the
        // snapshot digest, the restored files and the captured service state
        // all enter the canonical plan.
        if let Some(inverse) = &self.remove_migration {
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "remove_migration".to_string(),
                    serde_json::to_value(inverse)?,
                );
            }
        }
        // Provenance is part of consent, so it is part of the canonical bytes
        // and therefore of `plan_sha256` and `consent_fp`. It is omitted only
        // when there is none, which is what keeps existing local-bundle plan
        // hashes and signed consent fingerprints unchanged.
        if let Some(source) = &self.source {
            if let Some(object) = value.as_object_mut() {
                object.insert("source".to_string(), serde_json::to_value(source)?);
            }
        }
        Ok(serde_json::to_vec(&value)?)
    }

    pub fn hard_warning_ids(&self) -> Vec<String> {
        hard_warning_ids(&self.warnings)
    }

    /// The stable `(code, id)` pairs every coded warning in this plan carries.
    /// They are part of `consent_fp` and are what a client offers for
    /// `--accept-warning`.
    pub fn accepted_warning_pairs(&self) -> Vec<AcceptedWarning> {
        crate::warnings::accepted_warning_pairs(&self.warnings)
    }

    /// Recompute the content hash and consent fingerprint from the plan as it
    /// exists in memory. Used by apply under the mutation lock.
    pub fn reseal(&mut self, paths: &Paths) -> Result<()> {
        let canonical = self.canonical_bytes()?;
        self.plan_sha256 = sha256_bytes(&canonical);
        self.plan_id = format!("plan-{}", &self.plan_sha256[..16]);
        self.registry_rev = paths.registry_rev()?;
        self.live_state = live_state_identity(paths, &self.firmware)?;
        let ids = self.hard_warning_ids();
        let pairs = self.accepted_warning_pairs();
        self.consent_fp = warnings::consent_fingerprint(
            &self.plan_sha256,
            &self.bundle_sha256,
            &self.trust_decision,
            self.registry_rev,
            &ids,
            &pairs,
            &self.live_state,
        );
        Ok(())
    }

    /// Consent and stale-state validation. State-dependent checks are also
    /// repeated by [`Engine::apply_consented`] while the mutation lock is held.
    pub fn validate_consent(&self, consent: &Consent, paths: &Paths) -> Result<()> {
        if !consent.plan_id.is_empty() && consent.plan_id != self.plan_id {
            return Err(stale_plan(format!(
                "plan_id changed (approved {}, current {})",
                consent.plan_id, self.plan_id
            )));
        }
        if consent.consent_fp != self.consent_fp {
            return Err(stale_plan(format!(
                "consent fingerprint changed (approved {}, current {})",
                consent.consent_fp, self.consent_fp
            )));
        }
        validate_accepted(&self.warnings, consent)?;
        let current_rev = paths.registry_rev()?;
        if current_rev != self.registry_rev {
            return Err(stale_plan(format!(
                "registry revision changed (approved {}, current {current_rev})",
                self.registry_rev
            )));
        }
        let current_live = live_state_identity(paths, &self.firmware)?;
        if current_live != self.live_state {
            return Err(stale_plan("target live state changed since the plan was approved"));
        }
        let canonical = self.canonical_bytes()?;
        if sha256_bytes(&canonical) != self.plan_sha256 {
            return Err(stale_plan("plan content changed since the plan was approved"));
        }
        Ok(())
    }

    pub fn summary(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "{} {} ({})\n",
            self.display_name, self.version, self.id
        ));
        out.push_str(&format!(
            "class: {}  protected: {}  removable: {}  reboot: {}\n",
            self.provenance, self.protected, self.removable, self.requires_reboot
        ));
        if let Some(source) = &self.source {
            out.push_str(&format!(
                "source: {}  channel: {}  commit: {}  sha256: {}  pin: {}\n",
                source.repo,
                source.channel,
                source.commit,
                source.artifact_sha256(),
                &source.pin_id[..12.min(source.pin_id.len())]
            ));
        }
        if !self.operations.is_empty() {
            out.push_str(&format!("operations: {}\n", self.operations.join(", ")));
        }
        for m in &self.mutations {
            out.push_str(&format!(
                "  {} {} [{}] -> {}\n",
                if m.remove { "remove" } else { "write " },
                m.destination,
                m.expected.describe(),
                m.result_sha256
                    .as_deref()
                    .map(|s| &s[..12.min(s.len())])
                    .unwrap_or("(gone)")
            ));
        }
        for n in &self.notes {
            out.push_str(&format!("  note: {n}\n"));
        }
        for warning in &self.warnings {
            let severity = match warning.severity {
                crate::warnings::WarningSeverity::Hard => "hard",
                crate::warnings::WarningSeverity::Soft => "soft",
            };
            out.push_str(&format!(
                "  warning [{severity}{}]: {}{} {}\n",
                if warning.h1 { ",h1" } else { "" },
                if warning.code.is_empty() {
                    String::new()
                } else {
                    format!("{}  ", warning.code)
                },
                warning.id,
                warning.title
            ));
        }
        if self.requires_reboot {
            out.push_str("  note: reboot required for the new binaries to take effect\n");
        }
        out.push_str(&format!("plan_id: {}\n", self.plan_id));
        out.push_str(&format!("consent_fp: {}\n", self.consent_fp));
        out
    }
}

/// The manifest's `manager_min` gate. It is separated from the planner so the
/// refusal can be tested against a simulated platform version without
/// pretending the compiled platform changed.
fn check_manager_min(platform: &str, manifest: &Manifest) -> Result<()> {
    if !manifest.manager_min.is_empty()
        && !version_at_least(platform, &manifest.manager_min)
    {
        bail!(
            "package {} needs manager >= {}, this is {}",
            manifest.id,
            manifest.manager_min,
            platform
        );
    }
    Ok(())
}

fn version_at_least(current: &str, minimum: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        v.split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect()
    }
    let a = parts(current);
    let b = parts(minimum);
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x > y {
            return true;
        }
        if x < y {
            return false;
        }
    }
    true
}

fn expected_for(
    spec: &FileSpec,
    host: &Path,
    receipts: &[&Installed],
    result_sha: &str,
) -> Result<Option<Expected>> {
    let current_sha = if host.exists() {
        Some(sha256_file(host)?)
    } else {
        None
    };
    if current_sha.as_deref() == Some(result_sha) {
        return Ok(None); // idempotent no-op
    }
    match &spec.prior {
        PriorState::Absent => {
            if current_sha.is_some() {
                bail!(
                    "{} already exists; manifest expected it to be absent",
                    spec.destination
                );
            }
            Ok(Some(Expected::Absent))
        }
        PriorState::Sha256 { value } => {
            match current_sha {
                Some(sha) if &sha == value => Ok(Some(Expected::Sha256 {
                    value: value.clone(),
                })),
                Some(sha) => bail!(
                    "{} has unexpected bytes ({}); want prior {}",
                    spec.destination,
                    sha,
                    value
                ),
                None => bail!(
                    "{} is missing; want prior {}",
                    spec.destination,
                    value
                ),
            }
        }
        PriorState::AnyOf { values } => {
            let wanted = values.join(", ");
            match current_sha {
                Some(sha) if values.iter().any(|value| value == &sha) => {
                    Ok(Some(Expected::Sha256 { value: sha }))
                }
                Some(sha) => bail!(
                    "{} has unexpected bytes ({}); want one of [{}]",
                    spec.destination,
                    sha,
                    wanted
                ),
                None => bail!(
                    "{} is missing; want one of [{}]",
                    spec.destination,
                    wanted
                ),
            }
        }
        PriorState::Installed => {
            let mut record = None;
            let mut owners = Vec::new();
            for receipt in receipts {
                if let Some(file) = receipt.file(&spec.destination) {
                    owners.push(receipt.id.clone());
                    record = Some(file);
                }
            }
            let Some(record) = record else {
                // A package may declare `prior: installed` so one manifest
                // serves both a fresh install and an upgrade from a receipt.
                // With no receipt, an absent destination is the only safe
                // fresh-install prior; an existing unowned file still blocks.
                if current_sha.is_none() {
                    return Ok(Some(Expected::Absent));
                }
                bail!(
                    "{} exists, but no receipt records it as previously installed",
                    spec.destination
                );
            };
            match current_sha {
                Some(sha) if sha == record.sha256 => Ok(Some(Expected::Sha256 {
                    value: sha,
                })),
                Some(sha) => bail!(
                    "{} has drifted ({}); receipt {} expects {}",
                    spec.destination,
                    sha,
                    owners.join(", "),
                    record.sha256
                ),
                None => bail!(
                    "{} is missing; receipt {} expects it",
                    spec.destination,
                    owners.join(", ")
                ),
            }
        }
    }
}

fn under_prefix(path: &str, prefix: &str) -> bool {
    path == prefix.trim_end_matches('/') || path.starts_with(prefix)
}

fn is_package_owned_destination(id: &str, destination: &str, units: &[String]) -> bool {
    let prefixes = [
        format!("/app/share/scourge/packages/{id}/"),
        format!("/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/{id}/"),
        format!("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/{id}/"),
        format!("/rw_data/{id}/"),
        format!("/rw_data/scourge/packages/{id}/"),
    ];
    if prefixes
        .iter()
        .any(|prefix| under_prefix(destination, prefix))
    {
        return true;
    }
    units
        .iter()
        .any(|unit| destination == format!("/etc/systemd/system/{unit}"))
}

fn is_package_data_path(id: &str, path: &str) -> bool {
    under_prefix(path, &format!("/rw_data/{id}/"))
        || under_prefix(path, &format!("/rw_data/scourge/packages/{id}/"))
}

/// The effect boundary re-checks manager territory. A plan normally comes from
/// a validated manifest, but a receipt written by an older manager, an
/// adopted legacy catalog or a retained transaction can still name a path the
/// reservations now cover. Apply, removal and the rollback they journal all
/// stop here instead of writing the daemon's own files.
fn reject_reserved_manager_plan(plan: &Plan) -> Result<()> {
    for mutation in &plan.mutations {
        if util::is_reserved_manager_path(&mutation.destination) {
            bail!(
                "{} is manager territory; refusing to write it",
                mutation.destination
            );
        }
    }
    for dir in &plan.directories {
        if util::is_reserved_manager_path(&dir.path) {
            bail!("{} is manager territory; refusing to create it", dir.path);
        }
    }
    for service in &plan.services {
        if util::is_reserved_unit(&service.unit) {
            bail!(
                "{} is a reserved manager unit; refusing to manage it",
                service.unit
            );
        }
    }
    for unit in &plan.retire_services {
        if util::is_reserved_unit(unit) {
            bail!("{unit} is a reserved manager unit; refusing to retire it");
        }
    }
    Ok(())
}

/// HomeScreen host files are owned by the adapter. No managed system change
/// may name them, including a path under the adapter root that is not inside a
/// package-specific `scourge-packages/<id>/` directory.
fn is_homescreen_host_path(path: &str) -> bool {
    const ROOT: &str = "/app/share/AppHomeScreen/qml_eco3.0/";
    path.starts_with(ROOT) && !path.contains("/scourge-packages/")
}

/// Validate the `ui.contributions@1` descriptors a manifest wants the manager
/// to publish. The receipt is the only registry source, so a descriptor must
/// belong to its own package, target a supported host ABI and name an apply
/// service that is installed (or provided by this same package).
fn validate_contributions(m: &Manifest, installed: &[Installed]) -> Result<()> {
    if m.ui.contributions.is_empty() {
        return Ok(());
    }
    if m.schema != SCHEMA_2 {
        bail!("schema 1 manifest may not declare ui.contributions");
    }
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for receipt in installed {
        if receipt.id == m.id || m.relations.replaces.iter().any(|r| r.id() == receipt.id) {
            continue;
        }
        for descriptor in &receipt.ui_contributions {
            for control in &descriptor.controls {
                seen.insert((descriptor.host.clone(), control.id.clone()));
            }
            for page in &descriptor.contributions {
                seen.insert((descriptor.host.clone(), page.id.clone()));
            }
        }
    }
    for descriptor in &m.ui.contributions {
        if descriptor.package != m.id {
            bail!(
                "package {} declares a ui contribution for package {}",
                m.id,
                descriptor.package
            );
        }
        let expected_abi = match descriptor.host.as_str() {
            "tweaks" => "ui.host.tweaks@1",
            "network" => "ui.host.network@1",
            other => bail!("package {} targets unsupported ui host {other}", m.id),
        };
        if descriptor.host_abi != expected_abi {
            bail!(
                "package {} descriptor ABI {} does not match {expected_abi}",
                m.id,
                descriptor.host_abi
            );
        }
        if descriptor.kind != if descriptor.host == "tweaks" { "control" } else { "page" } {
            bail!(
                "package {} has a {} descriptor of type {}",
                m.id,
                descriptor.host,
                descriptor.kind
            );
        }
        if descriptor.host == "tweaks" {
            if descriptor.controls.is_empty() || !descriptor.contributions.is_empty() {
                bail!("package {} tweaks descriptor has no controls or carries pages", m.id);
            }
        } else if descriptor.contributions.is_empty() || !descriptor.controls.is_empty() {
            bail!("package {} network descriptor has no pages or carries controls", m.id);
        }
        let entries = descriptor
            .controls
            .iter()
            .map(|control| (control.id.as_str(), control.order))
            .chain(
                descriptor
                    .contributions
                    .iter()
                    .map(|page| (page.id.as_str(), page.order)),
            );
        let mut local: HashSet<&str> = HashSet::new();
        for (id, _) in entries {
            if !local.insert(id) {
                bail!("package {} has a duplicate ui contribution id {id}", m.id);
            }
            if !seen.insert((descriptor.host.clone(), id.to_string())) {
                bail!("ui contribution id {id} is already owned by an installed package");
            }
        }
        for control in &descriptor.controls {
            if control.apply.kind != "http" {
                bail!(
                    "control {} uses unsupported apply kind {}",
                    control.id,
                    control.apply.kind
                );
            }
            let service = control.apply.service.as_str();
            let provider = if service == m.id {
                !m.services.is_empty()
            } else {
                installed
                    .iter()
                    .any(|r| r.id == service && !r.services.is_empty())
            };
            if !provider {
                bail!(
                    "control {} names apply service {service}, which is not an installed service package",
                    control.id
                );
            }
            if let Some(options_file) = &control.options_file {
                let expected = control.options_sha256.as_deref().ok_or_else(|| {
                    anyhow::anyhow!("control {} requires options_sha256", control.id)
                })?;
                let matched = m.files.iter().find(|file| {
                    file.destination.ends_with(&format!("/{options_file}"))
                        && file.sha256 == expected
                });
                if matched.is_none() {
                    bail!(
                        "control {} options file {options_file} is not a hash-pinned package file",
                        control.id
                    );
                }
            }
        }
    }
    Ok(())
}

fn check_schema2_scope_and_ownership(m: &crate::manifest::Manifest) -> Result<()> {
    if m.schema != SCHEMA_2 {
        return Ok(());
    }
    let units: Vec<String> = m.services.iter().map(|s| s.unit.clone()).collect();
    for file in &m.files {
        if !is_package_owned_destination(&m.id, &file.destination, &units) {
            bail!(
                "scope {} package {} may not write {}; destinations must be under /app/share/scourge/packages/{}/, the adapter scourge-packages/{}/ paths, /rw_data/{}/, or the package's own unit path",
                m.effective_scope(),
                m.id,
                file.destination,
                m.id,
                m.id,
                m.id
            );
        }
    }
    for data in &m.data {
        if !is_package_data_path(&m.id, &data.path) {
            bail!(
                "scope {} package {} has data path {} outside /rw_data/{}/",
                m.effective_scope(),
                m.id,
                data.path,
                m.id
            );
        }
    }
    if m.effective_scope() != "system" {
        // Scope constrains destinations, not operation kinds: a package-scope
        // package may use enumerated operations that stay inside its own
        // namespace (Battery's vendor-copy to /rw_data/battery) and the
        // manager-owned home-ui-refresh. Account moves, unit replacement,
        // vendor/system QML replacement and file retirement need system scope.
        for change in &m.system_changes {
            match change {
                SystemChange::VendorCopy { destination, .. } => {
                    if !is_package_owned_destination(&m.id, destination, &units) {
                        bail!(
                            "package-scope vendor-copy destination {destination} is not package-owned"
                        );
                    }
                }
                SystemChange::HomeUiRefresh => {}
                other => bail!(
                    "system change `{}` requires scope: system, not scope: package",
                    crate::manifest::system_change_name(other)
                ),
            }
        }
    }
    let prefix = format!("scourge-packages/{}/", m.id);
    for tile in &m.ui.tiles {
        for (kind, path) in [
            ("tile_qml", &tile.tile_qml),
            ("page_qml", &tile.page_qml),
            ("icon", &tile.icon),
        ] {
            if path.starts_with('/') {
                if !is_package_owned_destination(&m.id, path, &units) {
                    bail!(
                        "tile {} {kind} {} is outside the package-owned namespaces",
                        tile.tile_id,
                        path
                    );
                }
            } else if !path.starts_with(&prefix) {
                bail!(
                    "tile {} {kind} must be under adapter path {}",
                    tile.tile_id,
                    prefix
                );
            }
        }
    }
    let mut seen_units = HashSet::new();
    for service in &m.services {
        if !seen_units.insert(service.unit.clone()) {
            bail!("duplicate service unit in manifest: {}", service.unit);
        }
        let unit_path = format!("/etc/systemd/system/{}", service.unit);
        if !m.files.iter().any(|f| f.destination == unit_path) {
            bail!(
                "service {} is not installed at the package's own unit path {}",
                service.unit,
                unit_path
            );
        }
    }
    Ok(())
}

fn owned_payload(bundle: &Bundle, source: &str) -> Result<Vec<u8>> {
    let spec = bundle
        .manifest
        .files
        .iter()
        .find(|f| f.destination == source)
        .ok_or_else(|| anyhow::anyhow!("{source} is not a package-owned file"))?;
    let data = bundle.payload(&spec.payload)?;
    if data.len() as u64 != spec.size || sha256_bytes(&data) != spec.sha256 {
        bail!("package payload for {source} changed while planning");
    }
    Ok(data)
}

/// A vendor-copy source is read-only vendor state, never a package payload or
/// owner data. The bytes are read from the target filesystem and hash-gated by
/// the manifest's `sha256`; vendor bytes are never committed to the bundle.
fn vendor_source_bytes(paths: &Paths, source: &str) -> Result<Vec<u8>> {
    let host = paths.host(source)?;
    let meta = fs::symlink_metadata(&host)
        .with_context(|| format!("vendor-copy source {source} is missing"))?;
    if !meta.file_type().is_file() {
        bail!("vendor-copy source {source} is not a regular file");
    }
    read_bytes(&host)
}

/// Append every ancestor of `host` that does not exist yet, deepest first, as
/// an absolute destination path. `atomic_write` and `create_dir_all` would
/// create them silently; recording them is what lets a rollback remove exactly
/// the tree this transaction created.
fn record_missing_parents(paths: &Paths, host: &Path, out: &mut Vec<String>) {
    let mut cursor = host.parent();
    while let Some(dir) = cursor {
        if fs::symlink_metadata(dir).is_ok() {
            break;
        }
        let relative = dir.strip_prefix(&paths.fs_root).unwrap_or(dir);
        out.push(format!("/{}", relative.to_string_lossy()));
        cursor = dir.parent();
    }
}

fn chown_path(path: &Path, uid: u32, gid: u32) -> Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c = CString::new(path.as_os_str().as_bytes())
        .with_context(|| format!("path contains NUL: {}", path.display()))?;
    // Production runs as root. Host tests and builder tools may not, and
    // `atomic_write` already skips ownership there for the same reason.
    if unsafe { libc::geteuid() } != 0 {
        return Ok(());
    }
    let rc = unsafe { libc::chown(c.as_ptr(), uid, gid) };
    if rc != 0 {
        bail!("cannot chown {} to {}:{}", path.display(), uid, gid);
    }
    Ok(())
}

fn file_meta(host: &Path) -> Result<(u32, u32, u32)> {
    let meta = fs::metadata(host)?;
    Ok((meta.mode() & 0o7777, meta.uid(), meta.gid()))
}

fn copy_dir(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let from = entry.path();
        let to = destination.join(entry.file_name());
        let meta = fs::symlink_metadata(&from)?;
        if meta.is_dir() {
            copy_dir(&from, &to)?;
        } else if meta.file_type().is_symlink() {
            bail!("refusing to snapshot symlink {}", from.display());
        } else {
            copy_file_with_metadata(&from, &to)?;
        }
    }
    Ok(())
}

fn snapshot_state(paths: &Paths, snapshot: &Path) -> Result<()> {
    fs::create_dir_all(snapshot)?;
    let installed = snapshot.join("installed");
    fs::create_dir_all(&installed)?;
    if paths.installed().is_dir() {
        for entry in fs::read_dir(paths.installed())? {
            let entry = entry?;
            if entry.path().extension().and_then(|v| v.to_str()) == Some("json") {
                copy_file_with_metadata(&entry.path(), &installed.join(entry.file_name()))?;
            }
        }
    }
    let micom = paths.root.join("micom.json");
    if micom.exists() {
        copy_file_with_metadata(&micom, &snapshot.join("micom.json"))?;
    }
    let tokens = paths.root.join("micom/tokens");
    if tokens.is_dir() {
        copy_dir(&tokens, &snapshot.join("micom/tokens"))?;
    }
    util::fsync_tree(snapshot)
}

fn restore_state(paths: &Paths, snapshot: &Path) -> Result<()> {
    if !snapshot.is_dir() {
        return Ok(());
    }
    let installed = paths.installed();
    fs::create_dir_all(&installed)?;
    for entry in fs::read_dir(&installed)? {
        let entry = entry?;
        if entry.path().extension().and_then(|v| v.to_str()) == Some("json") {
            let _ = fs::remove_file(entry.path());
        }
    }
    let saved = snapshot.join("installed");
    if saved.is_dir() {
        for entry in fs::read_dir(saved)? {
            let entry = entry?;
            copy_file_with_metadata(&entry.path(), &installed.join(entry.file_name()))?;
        }
    }
    let micom = paths.root.join("micom.json");
    let _ = fs::remove_file(&micom);
    if snapshot.join("micom.json").exists() {
        copy_file_with_metadata(&snapshot.join("micom.json"), &micom)?;
    }
    let tokens = paths.root.join("micom/tokens");
    let _ = fs::remove_dir_all(&tokens);
    if snapshot.join("micom/tokens").is_dir() {
        copy_dir(&snapshot.join("micom/tokens"), &tokens)?;
    }
    Ok(())
}

pub fn pending_transaction(paths: &Paths) -> Result<Option<String>> {
    if !paths.transactions().is_dir() {
        return Ok(None);
    }
    for entry in fs::read_dir(paths.transactions())? {
        let entry = entry?;
        if entry.path().is_dir() && entry.path().join("pending").exists() {
            return Ok(Some(entry.path().to_string_lossy().to_string()));
        }
    }
    Ok(None)
}

/// Delete the entries of one package's backup directory that nothing names any
/// more. `keep` holds the paths a live receipt still references (a file backup,
/// an adoption snapshot, a migration snapshot); `keep_name` is this package's
/// current transaction, whose directory is in flight. An entry that contains a
/// kept path is kept whole, so a snapshot nested inside a transaction directory
/// survives with it.
fn prune_backup_tree(root: &Path, keep: &[PathBuf], keep_name: &str) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_name() == keep_name || keep.iter().any(|kept| kept.starts_with(&path)) {
            continue;
        }
        if path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        } else {
            let _ = fs::remove_file(&path);
        }
    }
}

fn prune_package_backups(paths: &Paths, id: &str, txn: &str, files: &[FileRecord]) -> Result<()> {
    let Ok(root) = paths.backup_dir(id) else {
        return Ok(());
    };
    let mut keep: Vec<PathBuf> = files
        .iter()
        .filter_map(|record| record.backup.as_deref())
        .map(PathBuf::from)
        .collect();
    // The receipt this package just committed also owns its retained
    // receipts' snapshots: an adopted legacy install and a migration snapshot
    // are restore points, never transaction scratch. The removed package's own
    // records are `files`; everything a retained receipt names is kept.
    //
    // A receipt that cannot be read is not a receipt with no references: an
    // empty keep set would delete a snapshot a live receipt still names, so the
    // prune is skipped and the caller records why instead of guessing.
    match Installed::load(paths, id) {
        Ok(Some(installed)) => {
            keep.extend(installed.backup_references().into_iter().map(PathBuf::from))
        }
        Ok(None) => {}
        Err(error) => bail!("transaction backups were not pruned: {error:#}"),
    }
    prune_backup_tree(&root, &keep, txn);
    Ok(())
}

/// Drop what a removed package leaves in `backups/<id>`, but keep every
/// snapshot a restored receipt still names. The removed transaction's own
/// directory and any other scratch go; a migration snapshot and a retained
/// adoption snapshot stay, because `remove` restored the receipts that point
/// at them and a later removal has to restore bytes from them.
fn prune_removed_backups(paths: &Paths, id: &str, restored: &[Installed]) {
    let Ok(root) = paths.backup_dir(id) else {
        return;
    };
    let mut keep: Vec<PathBuf> = Vec::new();
    for receipt in restored {
        keep.extend(receipt.backup_references().into_iter().map(PathBuf::from));
    }
    // Nothing of the removed package's own is in flight: it is gone.
    prune_backup_tree(&root, &keep, "");
}

fn republish_registry(paths: &Paths) -> Result<()> {
    let revision = paths.registry_rev()?.max(1);
    crate::registry::publish(paths, revision)?;
    // Layout needs a captured OEM occupancy; a missing capture is an
    // activation-pending condition, not a recovery failure.
    let _ = crate::layout::publish(paths, revision);
    Ok(())
}

fn publish_registry(paths: &Paths) -> Result<()> {
    let revision = paths.bump_registry_rev()?;
    crate::registry::publish(paths, revision)?;
    // Layout needs a captured OEM occupancy; a missing capture is an
    // activation-pending condition, not a rollback failure.
    let _ = crate::layout::publish(paths, revision);
    Ok(())
}

/// Does this receipt declare a `(host, id)` contribution?
fn declares_contribution(receipt: &Installed, host: &str, id: &str) -> bool {
    receipt.ui_contributions.iter().any(|descriptor| {
        descriptor.host == host
            && (descriptor.controls.iter().any(|control| control.id == id)
                || descriptor
                    .contributions
                    .iter()
                    .any(|page| page.id == id))
    })
}

/// Remove `(host, id)` from a receipt and return it as a single-descriptor
/// value. The rest of the descriptor stays with the source package, so a
/// transfer moves exactly one registered id.
fn take_contribution(
    receipt: &mut Installed,
    host: &str,
    id: &str,
) -> Result<crate::manifest::ContributionDescriptor> {
    let mut moved: Option<crate::manifest::ContributionDescriptor> = None;
    let mut kept = Vec::new();
    for mut descriptor in std::mem::take(&mut receipt.ui_contributions) {
        if descriptor.host != host {
            kept.push(descriptor);
            continue;
        }
        let controls: Vec<_> = descriptor
            .controls
            .iter()
            .filter(|control| control.id == id)
            .cloned()
            .collect();
        let pages: Vec<_> = descriptor
            .contributions
            .iter()
            .filter(|page| page.id == id)
            .cloned()
            .collect();
        if controls.is_empty() && pages.is_empty() {
            kept.push(descriptor);
            continue;
        }
        let mut single = descriptor.clone();
        single.controls = controls;
        single.contributions = pages;
        descriptor.controls.retain(|control| control.id != id);
        descriptor.contributions.retain(|page| page.id != id);
        if moved.replace(single).is_some() {
            bail!(
                "package {} declares {host} contribution {id} more than once",
                receipt.id
            );
        }
        if !(descriptor.controls.is_empty() && descriptor.contributions.is_empty()) {
            kept.push(descriptor);
        }
    }
    receipt.ui_contributions = kept;
    moved.ok_or_else(|| {
        anyhow::anyhow!(
            "package {} does not declare {host} contribution {id}",
            receipt.id
        )
    })
}

/// Validate a moved descriptor against the target receipt and re-target it.
///
/// A moved network page must live under the target's adapter namespace and its
/// bytes must be files the target actually installed, so the source path and
/// hashes never survive the move. A moved control must name an apply service
/// the target declares: the manager keeps no separate grant registry, so the
/// receipt is the grant. Both refusals happen before any write.
fn rebind_contribution(
    mut moved: crate::manifest::ContributionDescriptor,
    host: &str,
    source: &str,
    target: &Installed,
) -> Result<crate::manifest::ContributionDescriptor> {
    let source_prefix = format!("scourge-packages/{source}/");
    let target_prefix = format!("scourge-packages/{}/", target.id);
    for page in &mut moved.contributions {
        let expected = format!("{source_prefix}Page.qml");
        if page.path != expected {
            bail!(
                "{host} page {} path must be {expected}, not {}",
                page.id,
                page.path
            );
        }
        let path = format!("{target_prefix}Page.qml");
        let sha256 = adapter_file_hash(target, &path)?;
        page.path = path;
        page.sha256 = sha256;
        for import in &mut page.imports {
            let suffix = import.path.strip_prefix(&source_prefix).ok_or_else(|| {
                anyhow::anyhow!(
                    "{host} page {} import {} is outside {source_prefix}",
                    page.id,
                    import.path
                )
            })?;
            let path = format!("{target_prefix}{suffix}");
            import.sha256 = adapter_file_hash(target, &path)?;
            import.path = path;
        }
    }
    for control in &moved.controls {
        if !target_declares_service(target, &control.apply.service) {
            bail!(
                "{host} control {} names apply service {}, which {} does not declare",
                control.id,
                control.apply.service,
                target.id
            );
        }
    }
    Ok(moved)
}

/// The sha256 the target receipt recorded for one adapter-relative path.
fn adapter_file_hash(receipt: &Installed, path: &str) -> Result<String> {
    for prefix in [
        "/app/share/AppHomeScreen/qml_eco3.0/component/",
        "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/",
    ] {
        let destination = format!("{prefix}{path}");
        if let Some(file) = receipt.file(&destination) {
            return Ok(file.sha256.clone());
        }
    }
    bail!(
        "{} does not ship {path}; a transfer cannot invent the page bytes",
        receipt.id
    )
}

/// The target's grant: the service it installs as a unit or provides as a
/// capability.
fn target_declares_service(receipt: &Installed, service: &str) -> bool {
    let unit = format!("{service}.service");
    receipt
        .services
        .iter()
        .any(|declared| declared == service || declared == &unit)
        || receipt
            .provides
            .iter()
            .any(|capability| capability.name == service)
}

const WIFI_OLD_ROOT: &str = "/rw_data/wifi1b";
const WIFI_NEW_ROOT: &str = "/rw_data/wifi";
const WIFI_MARKER: &str = "/rw_data/wifi/.scourge-wifi-package";
const WIFI_SHARED_QML: &[&str] = &[
    "HomeScreen/QHMI_HomeScreenMain_Advanced.qml",
    "HomeScreen/QHMI_HomeScreenMain_Wide.qml",
    "HomeScreen/Screen_HomeScreen_AllMenus.qml",
    "HomeScreen/Screen_HomeScreen_Submenu_Setup.qml",
    "component/QCustomizedMenuListAllowEmpty.qml",
];
const WIFI_ACCOUNT_FILES: &[&str] = &[
    "/etc/passwd",
    "/etc/passwd.legacy",
    "/etc/passwd.secure",
    "/etc/shadow",
    "/etc/shadow.Global",
];

fn ledger_item_path(transaction_root: &Path, item: &str) -> Result<PathBuf> {
    if item.is_empty()
        || item == "."
        || item == ".."
        || item.contains('/')
        || item.contains('\\')
        || item.contains('%')
        || item.contains('\0')
    {
        bail!("Wifi1b ledger item is not one normal relative component: {item:?}");
    }
    let path = transaction_root.join(item);
    let meta = fs::symlink_metadata(&path)
        .with_context(|| format!("Wifi1b ledger item is missing: {item}"))?;
    if !meta.file_type().is_file() {
        bail!("Wifi1b ledger item is not a regular file: {item}");
    }
    let root = transaction_root
        .canonicalize()
        .with_context(|| format!("cannot resolve {}", transaction_root.display()))?;
    let resolved = path
        .canonicalize()
        .with_context(|| format!("cannot resolve ledger item {item}"))?;
    if resolved.parent() != Some(root.as_path()) {
        bail!("Wifi1b ledger item escapes the transaction directory: {item}");
    }
    Ok(resolved)
}

fn collect_directories(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    out.push(root.to_path_buf());
    for entry in fs::read_dir(root).with_context(|| format!("cannot list {}", root.display()))? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_directories(&path, out)?;
        }
    }
    Ok(())
}

fn wifi_check_unknown_extras(paths: &Paths, managed: &HashSet<&str>) -> Result<()> {
    let qml_root = paths.host("/app/share/AppHomeScreen/qml_eco3.0")?;
    let mut stack = vec![qml_root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue; };
        for entry in entries.flatten() {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.file_type().is_symlink() {
                bail!("Wifi1b QML tree contains a symlink: {}", path.display());
            }
            if meta.is_dir() {
                if path == qml_root.join("wifi1b") {
                    // Generated assets are checked separately.
                    continue;
                }
                stack.push(path);
                continue;
            }
            if !meta.is_file() {
                bail!("Wifi1b QML tree contains a special file: {}", path.display());
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("Wifi1b") || name.starts_with("wifi1b") {
                let destination = format!(
                    "/{}",
                    path.strip_prefix(&paths.fs_root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                );
                if !managed.contains(destination.as_str()) {
                    bail!("unknown Wifi1b managed QML: {destination}");
                }
            }
        }
    }
    let assets = paths.host("/app/share/AppHomeScreen/wifi1b")?;
    if assets.exists() {
        let allowed = ["wifi1b_icon_n.png", "wifi1b_icon_d.png"];
        for entry in fs::read_dir(&assets)? {
            let entry = entry?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.file_type().is_symlink() || !meta.is_file() {
                bail!("Wifi1b asset is not a regular file: {}", path.display());
            }
            if !allowed.contains(&entry.file_name().to_string_lossy().as_ref()) {
                bail!("unknown Wifi1b asset: {}", path.display());
            }
        }
    }
    let units = paths.host("/etc/systemd/system")?;
    if let Ok(entries) = fs::read_dir(&units) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("wifi1b-") && name.ends_with(".service") {
                let destination = format!("/etc/systemd/system/{name}");
                if !managed.contains(destination.as_str()) {
                    bail!("unknown Wifi1b unit: {destination}");
                }
            }
        }
    }
    Ok(())
}

fn cleanup_wifi_generated_assets(paths: &Paths) {
    let root = paths.host("/app/share/AppHomeScreen").ok();
    let Some(root) = root else { return; };
    let assets = root.join("wifi1b");
    for name in ["wifi1b_icon_n.png", "wifi1b_icon_d.png"] {
        let path = assets.join(name);
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if meta.is_file() && !meta.file_type().is_symlink() {
                let _ = fs::remove_file(&path);
            }
        }
    }
    let _ = fs::remove_dir(&assets);
}

fn collect_regular_tree(
    root: &Path,
    confinement_root: &Path,
    out: &mut Vec<PathBuf>,
    skipped: &mut Vec<String>,
) -> Result<()> {
    for entry in fs::read_dir(root).with_context(|| format!("cannot list {}", root.display()))? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            let target = fs::read_link(&path)
                .with_context(|| format!("cannot read symlink {}", path.display()))?;
            let resolved = if target.is_absolute() {
                target
            } else {
                path.parent().unwrap_or(root).join(target)
            };
            let root_canon = confinement_root.canonicalize()?;
            let target_canon = resolved.canonicalize().with_context(|| {
                format!("Wifi1b owner symlink target is missing: {}", path.display())
            })?;
            if !target_canon.starts_with(&root_canon) {
                bail!(
                    "Wifi1b owner symlink {} points outside {WIFI_OLD_ROOT}: {}",
                    path.display(),
                    target_canon.display()
                );
            }
            skipped.push(path.to_string_lossy().to_string());
            continue;
        }
        if meta.is_dir() {
            collect_regular_tree(&path, confinement_root, out, skipped)?;
        } else if meta.is_file() {
            out.push(path);
        } else {
            bail!("refusing special file in WiFi data: {}", path.display());
        }
    }
    Ok(())
}

fn remove_empty_tree(root: &Path) {
    let Ok(root_meta) = fs::symlink_metadata(root) else { return; };
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return;
    }
    let Ok(root_canon) = root.canonicalize() else { return; };
    let Ok(entries) = fs::read_dir(root) else { return; };
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if meta.file_type().is_symlink() {
                if let Ok(target) = fs::read_link(&path) {
                    let resolved = if target.is_absolute() {
                        target
                    } else {
                        path.parent().unwrap_or(root).join(target)
                    };
                    if resolved
                        .canonicalize()
                        .map(|canon| canon.starts_with(&root_canon))
                        .unwrap_or(false)
                    {
                        let _ = fs::remove_file(&path);
                    }
                }
            } else if meta.is_dir() {
                remove_empty_tree(&path);
            }
        }
    }
    let _ = fs::remove_dir(root);
}

fn wifi_composite_mutations(
    _bundle: &Bundle,
    paths: &Paths,
    m: &Manifest,
    notes: &mut Vec<String>,
    steps: &mut Vec<String>,
    directories: &mut Vec<DirectorySpec>,
) -> Result<Vec<Mutation>> {
    let marker = paths.host(WIFI_MARKER)?;
    let installed = Installed::load(paths, &m.id)?;
    if marker.exists() {
        if installed.is_some() {
            notes.push("wifi-namespace-migrate: already applied; marker and receipt agree".into());
            steps.push("wifi-namespace-migrate:already-applied".into());
            return Ok(Vec::new());
        }
        bail!(
            "wifi marker {} exists without a wifi receipt; inspect and recover before replanning",
            WIFI_MARKER
        );
    }
    let old_root = paths.host(WIFI_OLD_ROOT)?;
    let old_meta = fs::symlink_metadata(&old_root)
        .with_context(|| format!("Wifi1b data directory {WIFI_OLD_ROOT} is missing"))?;
    if old_meta.file_type().is_symlink() || !old_meta.is_dir() {
        bail!("Wifi1b data root {WIFI_OLD_ROOT} is a symlink or not a real directory");
    }
    if paths.host(WIFI_NEW_ROOT)?.exists() {
        bail!(
            "{WIFI_NEW_ROOT} already exists; old WiFi present or a partial migration is unresolved; STOP and preserve state (docs/38 §3.1)"
        );
    }
    if paths.host("/etc/systemd/system/wifi-daemon.service")?.exists() {
        bail!(
            "old WiFi unit /etc/systemd/system/wifi-daemon.service is present; STOP and preserve state (packages/migrate is quarantined; docs/38 §3.1); no supported migration path"
        );
    }
    for rel in ["HomeScreen/WifiPage.qml", "component/WifiTile.qml"] {
        if paths.host(&format!("/app/share/AppHomeScreen/qml_eco3.0/{rel}"))?.exists() {
            bail!(
                "old WiFi QML {rel} is present; STOP and preserve state (packages/migrate is quarantined; docs/38 §3.1); no supported migration path"
            );
        }
    }
    for rel in WIFI_SHARED_QML {
        let host = paths.host(&format!("/app/share/AppHomeScreen/qml_eco3.0/{rel}"))?;
        if host.exists() {
            let text = fs::read_to_string(&host).unwrap_or_default();
            if text.contains("WIFI_PAYLOAD_260128") {
                bail!(
                    "old WiFi shared QML marker in {rel}; STOP and preserve state (packages/migrate is quarantined; docs/38 §3.1); no supported migration path"
                );
            }
        }
    }

    let legacy_id = m
        .adopt
        .first()
        .map(|adopt| adopt.legacy_id.as_str())
        .unwrap_or("wifi1b");
    let receipts = Installed::all(paths)?;
    let adopted = receipts.iter().find(|receipt| {
        receipt.legacy_id == legacy_id && receipt.provenance == "legacy-adopted"
    });
    let Some(adopted) = adopted else {
        bail!(
            "no legacy-adopted receipt for {legacy_id}; run `scourge-pkg adopt {legacy_id} --approve` first"
        );
    };
    let backup = adopted.adoption_backup.as_deref().ok_or_else(|| {
        anyhow::anyhow!("legacy-adopted receipt for {legacy_id} has no adoption snapshot")
    })?;
    if !Path::new(backup).is_dir() {
        bail!("adoption snapshot for {legacy_id} is missing: {backup}");
    }
    let managed: HashSet<&str> = adopted
        .files
        .iter()
        .map(|file| file.destination.as_str())
        .collect();
    let new_destinations: HashSet<&str> =
        m.files.iter().map(|file| file.destination.as_str()).collect();
    wifi_check_unknown_extras(paths, &managed)?;

    let mut mutations = Vec::new();

    // Restore the pre-Wifi1b shared QML from the legacy transaction ledger.
    let ledger = old_root.join("backup/latest/transaction/files");
    if !ledger.is_file() {
        bail!(
            "Wifi1b shared-QML ledger is missing: {}; STOP and preserve state (packages/migrate is quarantined, docs/38 §3.1); restore the Wifi1b backup only as owner-directed recovery",
            ledger.display()
        );
    }
    let ledger_text = fs::read_to_string(&ledger)?;
    let mut ledger_map: HashMap<&str, (&str, &str)> = HashMap::new();
    for line in ledger_text.lines() {
        let parts: Vec<&str> = line.split('|').collect();
        if parts.len() >= 3 {
            ledger_map.insert(parts[2], (parts[0], parts[1]));
        }
    }
    for rel in WIFI_SHARED_QML {
        let destination = format!("/app/share/AppHomeScreen/qml_eco3.0/{rel}");
        let Some((item, existed)) = ledger_map.get(destination.as_str()).copied() else {
            bail!("Wifi1b ledger has no entry for shared QML {destination}");
        };
        let host = paths.host(&destination)?;
        if existed == "0" {
            if host.exists() {
                let current = sha256_file(&host)?;
                mutations.push(Mutation {
                    destination,
                    expected: Expected::Sha256 { value: current },
                    result_sha256: None,
                    contents: None,
                    mode: 0,
                    uid: 0,
                    gid: 0,
                    preserve_xattrs: false,
                    xattr_source: None,
                    description: "retire Wifi1b shared QML".into(),
                    remove: true,
                });
            }
            continue;
        }
        let item_path = ledger_item_path(&old_root.join("backup/latest/transaction"), item)?;
        let blob = fs::read(&item_path)?;
        if blob.windows(b"WIFI1B_PAYLOAD_260128".len()).any(|w| w == b"WIFI1B_PAYLOAD_260128")
            || blob.windows(b"Wifi1b".len()).any(|w| w == b"Wifi1b")
            || blob.windows(b"WIFI_PAYLOAD_260128".len()).any(|w| w == b"WIFI_PAYLOAD_260128")
        {
            bail!("Wifi1b ledger blob {item} is not a clean shared-QML base");
        }
        if !host.exists() {
            bail!("shared QML {destination} is missing; refusing the namespace migration");
        }
        let current = sha256_file(&host)?;
        let result = sha256_bytes(&blob);
        if current == result {
            continue;
        }
        let (mode, uid, gid) = file_meta(&host)?;
        mutations.push(Mutation {
            destination,
            expected: Expected::Sha256 { value: current },
            result_sha256: Some(result),
            contents: Some(blob),
            mode,
            uid,
            gid,
            preserve_xattrs: true,
            xattr_source: None,
            description: "restore pre-Wifi1b shared QML".into(),
            remove: false,
        });
    }

    // Rename the UID 0 account without touching unrelated accounts.
    for path in WIFI_ACCOUNT_FILES {
        let host = paths.host(path)?;
        if !host.exists() {
            if *path == "/etc/passwd" || *path == "/etc/shadow" {
                bail!("required account file {path} is missing");
            }
            continue;
        }
        let content = fs::read_to_string(&host)
            .with_context(|| format!("cannot read account file {path}"))?;
        let old_lines: Vec<&str> = content
            .lines()
            .filter(|line| line.starts_with("wifi1b:"))
            .collect();
        if old_lines.len() > 1 {
            bail!("account file {path} has multiple wifi1b entries; refusing to guess");
        }
        if old_lines.is_empty() {
            bail!("account file {path} is missing the wifi1b entry");
        }
        if path.ends_with("passwd") || path.ends_with("passwd.legacy") || path.ends_with("passwd.secure") {
            let fields: Vec<&str> = old_lines[0].split(':').collect();
            if !old_lines[0].starts_with("wifi1b:x:0:0:")
                || fields.len() < 7
                || fields[2] != "0"
                || fields[3] != "0"
            {
                bail!("account file {path} does not have the exact wifi1b UID/GID 0 passwd line");
            }
        }
        if content.lines().any(|line| line.starts_with("wifi:")) {
            bail!("account file {path} already has a wifi entry; refusing the rename");
        }
        let mut updated = String::new();
        for line in content.lines() {
            if line.starts_with("wifi1b:") {
                updated.push_str(
                    &line
                        .replacen("wifi1b:", "wifi:", 1)
                        .replace("/rw_data/wifi1b", "/rw_data/wifi")
                        .replace(":WiFi2:", ":WiFi:"),
                );
            } else {
                updated.push_str(line);
            }
            updated.push('\n');
        }
        if updated == content {
            continue;
        }
        let current = sha256_file(&host)?;
        let (mode, uid, gid) = file_meta(&host)?;
        mutations.push(Mutation {
            destination: (*path).into(),
            expected: Expected::Sha256 { value: current },
            result_sha256: Some(sha256_bytes(updated.as_bytes())),
            contents: Some(updated.into_bytes()),
            mode,
            uid,
            gid,
            preserve_xattrs: true,
            xattr_source: None,
            description: format!("rename wifi1b account in {path}"),
            remove: false,
        });
    }

    // Preserve owner-directory mode/uid/gid on the new tree. Directory
    // xattrs (SMACK labels) are not copied; see the package README.
    let mut source_dirs = Vec::new();
    collect_directories(&old_root, &mut source_dirs)?;
    for source_dir in source_dirs {
        let rel = source_dir
            .strip_prefix(&old_root)
            .with_context(|| format!("{} is outside the Wifi1b data root", source_dir.display()))?
            .to_string_lossy()
            .to_string();
        let destination = if rel.is_empty() {
            WIFI_NEW_ROOT.to_string()
        } else {
            format!("{WIFI_NEW_ROOT}/{rel}")
        };
        let meta = fs::symlink_metadata(&source_dir)?;
        directories.push(DirectorySpec {
            path: destination,
            mode: meta.mode() & 0o7777,
            uid: meta.uid(),
            gid: meta.gid(),
        });
    }

    // Move owner data. Managed Wifi1b files are retired by the replaces
    // receipt handling; package-owned destinations are installed afterwards.
    let mut source_files = Vec::new();
    let mut skipped = Vec::new();
    collect_regular_tree(&old_root, &old_root, &mut source_files, &mut skipped)?;
    for source in source_files {
        let rel = source
            .strip_prefix(&old_root)
            .with_context(|| format!("{} is outside the Wifi1b data root", source.display()))?
            .to_string_lossy()
            .to_string();
        let source_destination = format!("{WIFI_OLD_ROOT}/{rel}");
        if managed.contains(source_destination.as_str()) {
            continue;
        }
        let destination = format!("{WIFI_NEW_ROOT}/{rel}");
        if new_destinations.contains(destination.as_str()) {
            bail!(
                "Wifi1b owner data {source_destination} collides with package destination {destination}; resolve it before migration"
            );
        }
        let host = paths.host(&destination)?;
        if host.exists() {
            bail!("WiFi destination {destination} already exists; resolve the collision first");
        }
        let data = read_bytes(&source)?;
        let (mode, uid, gid) = file_meta(&source)?;
        let sha = sha256_bytes(&data);
        mutations.push(Mutation {
            destination,
            expected: Expected::Absent,
            result_sha256: Some(sha.clone()),
            contents: Some(data),
            mode,
            uid,
            gid,
            preserve_xattrs: true,
            xattr_source: None,
            description: format!("wifi data move {rel}"),
            remove: false,
        });
        mutations.push(Mutation {
            destination: source_destination,
            expected: Expected::Sha256 { value: sha },
            result_sha256: None,
            contents: None,
            mode: 0,
            uid: 0,
            gid: 0,
            preserve_xattrs: false,
            xattr_source: None,
            description: format!("wifi data move source {rel}"),
            remove: true,
        });
    }
    for path in skipped {
        notes.push(format!("wifi data move skipped symlink: {path}"));
    }

    let marker_body = format!(
        "schema=1\npackage={}\nlineage={}\nversion={}\nmigrated_from={}\n",
        m.id, m.lineage, m.version, legacy_id
    );
    mutations.push(Mutation {
        destination: WIFI_MARKER.into(),
        expected: Expected::Absent,
        result_sha256: Some(sha256_bytes(marker_body.as_bytes())),
        contents: Some(marker_body.into_bytes()),
        mode: 0o644,
        uid: 0,
        gid: 0,
        preserve_xattrs: false,
        xattr_source: None,
        description: "wifi namespace marker".into(),
        remove: false,
    });
    notes.push(
        "wifi-namespace-migrate: empty Wifi1b source directories may remain after the file move"
            .into(),
    );
    steps.push("wifi-namespace-migrate".into());
    Ok(mutations)
}

/// Enumerated system changes this Phase 1B-1 build can execute. They are all
/// hash-gated file operations; account/namespace moves, unit replacement, the
/// WiFi composite and adoption stay explicit fail-closed paths until their
/// dedicated phase lands.
fn system_change_mutations(
    bundle: &Bundle,
    paths: &Paths,
    change: &SystemChange,
    notes: &mut Vec<String>,
    steps: &mut Vec<String>,
    directories: &mut Vec<DirectorySpec>,
) -> Result<Vec<Mutation>> {
    if matches!(change, SystemChange::WifiNamespaceMigrate { .. }) {
        return wifi_composite_mutations(bundle, paths, &bundle.manifest, notes, steps, directories);
    }
    let kind = match change {
        SystemChange::VendorCopy { .. } => "vendor-copy",
        SystemChange::PreserveAndReplace { .. } => "preserve-and-replace",
        SystemChange::QmlReplace { .. } => "qml-replace",
        SystemChange::FileRetire { .. } => "file-retire",
        SystemChange::HomeUiRefresh => "home-ui-refresh",
        other => {
            let name = match other {
                SystemChange::AccountEnsure { .. } => "account-ensure",
                SystemChange::AccountRename { .. } => "account-rename",
                SystemChange::DataMove { .. } => "data-move",
                SystemChange::UnitReplace { .. } => "unit-replace",
                SystemChange::WifiNamespaceMigrate { .. } => "wifi-namespace-migrate",
                _ => "unknown",
            };
            bail!(
                "system change `{name}` is not implemented in this manager build (Phase 1B-1); refusing to plan rather than skipping it"
            );
        }
    };
    match change {
        SystemChange::HomeUiRefresh => {
            notes.push(
                "home-ui-refresh: clears the Qt QML caches and restarts AppHomeScreen through the \
                 running AppLauncher; an unavailable launcher or a failed restart is a Soft warning"
                    .into(),
            );
            steps.push(kind.to_string());
            Ok(Vec::new())
        }
        SystemChange::VendorCopy {
            source,
            destination,
            sha256,
            mode,
        } => {
            if is_homescreen_host_path(destination) {
                bail!("vendor-copy may not target HomeScreen host QML: {destination}");
            }
            let units: Vec<String> = bundle
                .manifest
                .services
                .iter()
                .map(|s| s.unit.clone())
                .collect();
            if !is_package_owned_destination(&bundle.manifest.id, destination, &units) {
                bail!(
                    "vendor-copy destination {destination} is outside the package-owned namespaces"
                );
            }
            let data = vendor_source_bytes(paths, source)?;
            if &sha256_bytes(&data) != sha256 {
                bail!("vendor-copy source hash for {source} does not match the declared sha256");
            }
            let host = paths.host(destination)?;
            let result_sha = sha256_bytes(&data);
            if host.exists() {
                if sha256_file(&host)? == result_sha {
                    notes.push(format!("{destination} already has the vendor-copy bytes"));
                    steps.push(format!("{kind}:{destination}:already-present"));
                    return Ok(Vec::new());
                }
                bail!(
                    "vendor-copy destination {destination} exists with different bytes; refusing to overwrite"
                );
            }
            steps.push(format!("{kind}:{destination}"));
            Ok(vec![Mutation {
                destination: destination.clone(),
                expected: Expected::Absent,
                result_sha256: Some(result_sha),
                contents: Some(data),
                mode: *mode,
                uid: 0,
                gid: 0,
                preserve_xattrs: false,
                xattr_source: None,
                description: "enumerated vendor-copy".into(),
                remove: false,
            }])
        }
        SystemChange::PreserveAndReplace {
            source,
            destination,
            sha256,
            preserve_xattrs,
        } => {
            if is_homescreen_host_path(destination) {
                bail!("preserve-and-replace may not target HomeScreen host QML: {destination}");
            }
            let data = owned_payload(bundle, source)?;
            let host = paths.host(destination)?;
            if !host.exists() {
                // No vendor original to preserve. This is the fresh-install
                // path; the existing-file path below remains hash-gated.
                notes.push(format!(
                    "preserve-and-replace: {destination} is absent; creating it"
                ));
                steps.push(format!("{kind}:{destination}:created"));
                return Ok(vec![Mutation {
                    destination: destination.clone(),
                    expected: Expected::Absent,
                    result_sha256: Some(sha256_bytes(&data)),
                    contents: Some(data),
                    mode: 0o644,
                    uid: 0,
                    gid: 0,
                    preserve_xattrs: false,
                    xattr_source: None,
                    description: "enumerated preserve-and-replace (create)".into(),
                    remove: false,
                }]);
            }
            let current = sha256_file(&host)?;
            let replacement = sha256_bytes(&data);
            if current != *sha256 && current != replacement {
                bail!(
                    "preserve-and-replace destination {destination} has unexpected bytes ({current}); want prior {sha256} or replacement {replacement}"
                );
            }
            let (mode, uid, gid) = file_meta(&host)?;
            steps.push(format!("{kind}:{destination}"));
            Ok(vec![Mutation {
                destination: destination.clone(),
                expected: Expected::Sha256 { value: current },
                result_sha256: Some(sha256_bytes(&data)),
                contents: Some(data),
                mode,
                uid,
                gid,
                preserve_xattrs: *preserve_xattrs,
                xattr_source: None,
                description: "enumerated preserve-and-replace".into(),
                remove: false,
            }])
        }
        SystemChange::QmlReplace {
            source,
            destination,
            sha256,
        } => {
            if is_homescreen_host_path(destination) {
                bail!("qml-replace may not target HomeScreen host QML: {destination}");
            }
            let pinned = sha256.as_deref().ok_or_else(|| {
                anyhow::anyhow!(
                    "qml-replace destination {destination} requires a pinned prior sha256"
                )
            })?;
            let data = owned_payload(bundle, source)?;
            let host = paths.host(destination)?;
            if !host.exists() {
                bail!("qml-replace destination {destination} is missing");
            }
            let current = sha256_file(&host)?;
            if &current != pinned {
                bail!(
                    "qml-replace destination {destination} has unknown/modified bytes ({current}); want pinned {pinned}"
                );
            }
            let (mode, uid, gid) = file_meta(&host)?;
            steps.push(format!("{kind}:{destination}"));
            Ok(vec![Mutation {
                destination: destination.clone(),
                expected: Expected::Sha256 { value: current },
                result_sha256: Some(sha256_bytes(&data)),
                contents: Some(data),
                mode,
                uid,
                gid,
                preserve_xattrs: true,
                xattr_source: None,
                description: "enumerated qml-replace".into(),
                remove: false,
            }])
        }
        SystemChange::FileRetire { path, sha256, .. } => {
            if is_homescreen_host_path(path) {
                bail!("file-retire may not target HomeScreen host QML: {path}");
            }
            let pinned = sha256.as_deref().ok_or_else(|| {
                anyhow::anyhow!("file-retire {path} requires a pinned prior sha256")
            })?;
            let host = paths.host(path)?;
            if !host.exists() {
                notes.push(format!("{path} is already absent"));
                steps.push(format!("{kind}:{path}:already-absent"));
                return Ok(Vec::new());
            }
            let current = sha256_file(&host)?;
            if &current != pinned {
                bail!(
                    "file-retire {path} has unknown/modified bytes ({current}); want pinned {pinned}"
                );
            }
            steps.push(format!("{kind}:{path}"));
            Ok(vec![Mutation {
                destination: path.clone(),
                expected: Expected::Sha256 { value: current },
                result_sha256: None,
                contents: None,
                mode: 0,
                uid: 0,
                gid: 0,
                preserve_xattrs: false,
                xattr_source: None,
                description: "enumerated file-retire".into(),
                remove: true,
            }])
        }
        _ => unreachable!("kind filter above"),
    }
}

fn same_id_upgrade_files(
    m: &crate::manifest::Manifest,
    old: &Installed,
    retired: &HashSet<String>,
) -> Result<()> {
    if m.schema != SCHEMA_2 {
        return Ok(());
    }
    let destinations: HashSet<&str> = m.files.iter().map(|f| f.destination.as_str()).collect();
    let system_destinations: HashSet<&str> = m
        .system_changes
        .iter()
        .filter_map(|change| match change {
            SystemChange::VendorCopy { destination, .. }
            | SystemChange::PreserveAndReplace { destination, .. }
            | SystemChange::QmlReplace { destination, .. } => Some(destination.as_str()),
            SystemChange::FileRetire { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    for file in &old.files {
        if file.operation == "retire" || file.operation == "restore-replaced" {
            continue;
        }
        if destinations.contains(file.destination.as_str())
            || system_destinations.contains(file.destination.as_str())
            || retired.contains(&file.destination)
        {
            continue;
        }
        bail!(
            "unknown extra managed file {} is in the installed receipt for {} but not in the new manifest",
            file.destination,
            old.id
        );
    }
    Ok(())
}

struct PlanBuildInput<'a> {
    manifest: &'a crate::manifest::Manifest,
    same_receipt: Option<&'a Installed>,
    replace_receipts: &'a [&'a Installed],
    all_installed: &'a [Installed],
    planned_destinations: &'a HashSet<String>,
    retired_paths: &'a HashSet<String>,
}

fn check_schema2_conflicts(input: &PlanBuildInput<'_>, tiles: &[PlanTile]) -> Result<()> {
    let m = input.manifest;
    if m.schema != SCHEMA_2 {
        return Ok(());
    }
    let replaced: HashSet<&str> = input
        .replace_receipts
        .iter()
        .map(|r| r.id.as_str())
        .collect();
    for receipt in input.all_installed {
        if receipt.id == m.id || replaced.contains(receipt.id.as_str()) {
            continue;
        }
        for file in &receipt.files {
            if input.planned_destinations.contains(&file.destination) {
                bail!(
                    "destination {} is already owned by installed package {}",
                    file.destination,
                    receipt.id
                );
            }
        }
        for tile in &receipt.ui_tiles {
            if tiles.iter().any(|t| t.tile_id == tile.tile_id) {
                bail!(
                    "tile id {} is already registered by installed package {}",
                    tile.tile_id,
                    receipt.id
                );
            }
        }
        if receipt.replaces.iter().any(|replace| replace.id() == m.id) {
            bail!(
                "installed package {} already replaces package id {}",
                receipt.id,
                m.id
            );
        }
    }

    let mut providers: HashSet<(String, u32)> = m
        .relations
        .provides
        .iter()
        .map(|c| (c.name.clone(), c.version))
        .collect();
    for receipt in input.all_installed {
        if receipt.id == m.id || replaced.contains(receipt.id.as_str()) {
            continue;
        }
        for capability in &receipt.provides {
            providers.insert((capability.name.clone(), capability.version));
        }
    }
    for required in &m.relations.requires {
        if !providers_satisfy(required, &providers) {
            bail!(
                "missing required capability {}{}",
                required.name,
                match &required.range {
                    Some(range) => format!(" (range {range})"),
                    None => format!("@{}", required.version),
                }
            );
        }
    }
    // An upgrade or replacement must not strand an installed consumer: every
    // staying receipt's requirements must still be met by the final provider
    // set (the new manifest plus the other installed packages).
    for receipt in input.all_installed {
        if receipt.id == m.id || replaced.contains(receipt.id.as_str()) {
            continue;
        }
        for required in &receipt.requires {
            if !providers_satisfy(required, &providers) {
                bail!(
                    "installed package {} requires capability {}{} that package {} no longer provides",
                    receipt.id,
                    required.name,
                    match &required.range {
                        Some(range) => format!(" (range {range})"),
                        None => format!("@{}", required.version),
                    },
                    m.id
                );
            }
        }
    }

    for receipt in input.all_installed {
        if receipt.id == m.id || replaced.contains(receipt.id.as_str()) {
            continue;
        }
        for capability in &receipt.provides {
            for conflict in &m.relations.conflicts {
                if conflict.severity != ConflictSeverity::Hard {
                    continue;
                }
                let matched = match conflict.kind {
                    ConflictKind::Capability => {
                        conflict.name == capability.name
                            && match &conflict.range {
                                Some(range) => version_matches_capability(
                                    range,
                                    capability.version,
                                )
                                .unwrap_or(false),
                                None => conflict.version == capability.version,
                            }
                    }
                    ConflictKind::Package => false,
                };
                if matched {
                    bail!(
                        "exclusive conflict: installed package {} holds {}@{}",
                        receipt.id,
                        capability.name,
                        capability.version
                    );
                }
            }
        }
        for conflict in &receipt.conflicts {
            if conflict.severity != ConflictSeverity::Hard {
                continue;
            }
            let matched = match conflict.kind {
                ConflictKind::Capability => m.relations.provides.iter().any(|capability| {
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
                    conflict.name == m.id
                        && match &conflict.range {
                            Some(range) => {
                                version_matches_package(range, &m.version).unwrap_or(false)
                            }
                            None => false,
                        }
                }
            };
            if matched {
                bail!(
                    "exclusive conflict: installed package {} conflicts with this package",
                    receipt.id
                );
            }
        }
        for conflict in &m.relations.conflicts {
            if conflict.kind == ConflictKind::Package
                && conflict.severity == ConflictSeverity::Hard
                && conflict.name == receipt.id
                && match &conflict.range {
                    Some(range) => version_matches_package(range, &receipt.version).unwrap_or(false),
                    None => false,
                }
            {
                bail!(
                    "exclusive conflict: installed package {} matches the declared package conflict",
                    receipt.id
                );
            }
        }
    }

    for replace in &m.relations.replaces {
        let target = replace.id();
        let Some(target_receipt) = input.replace_receipts.iter().find(|r| r.id == target) else {
            if default_packages().iter().any(|p| p.id == target) {
                bail!("package {} may not replace built-in package {target}", m.id);
            }
            if input.same_receipt.is_some() {
                // A reapply after a completed replacement: the old receipt was
                // deliberately removed by the successful first apply.
                continue;
            }
            bail!(
                "package {} declares replaces {} but that package is not installed",
                m.id,
                target
            );
        };
        if let Some(range) = replace.range() {
            if !version_matches_package(range, &target_receipt.version).unwrap_or(false) {
                bail!(
                    "package {} replaces {} with range {}, but installed version {} does not match",
                    m.id,
                    target,
                    range,
                    target_receipt.version
                );
            }
        }
        let claimants = input
            .all_installed
            .iter()
            .filter(|r| {
                r.id != m.id
                    && r.id != target
                    && r.replaces.iter().any(|other| other.id() == target)
            })
            .count();
        if claimants > 0 {
            bail!("package {target} is already claimed by another installed replacement");
        }
    }

    if let Some(old) = input.same_receipt {
        if !m.lineage.is_empty() && !old.lineage.is_empty() && m.lineage != old.lineage {
            bail!(
                "lineage mismatch for {}: manifest says {}, installed receipt says {}",
                m.id,
                m.lineage,
                old.lineage
            );
        }
        same_id_upgrade_files(m, old, input.retired_paths)?;
    }
    Ok(())
}

fn seal_plan(plan: &mut Plan, paths: &Paths) -> Result<()> {
    plan.registry_rev = paths.registry_rev()?;
    plan.live_state = live_state_identity(paths, &plan.firmware)?;
    let canonical = plan.canonical_bytes()?;
    plan.plan_sha256 = sha256_bytes(&canonical);
    plan.plan_id = format!("plan-{}", &plan.plan_sha256[..16]);
    let hard = plan.hard_warning_ids();
    let pairs = warnings::accepted_warning_pairs(&plan.warnings);
    plan.consent_fp = warnings::consent_fingerprint(
        &plan.plan_sha256,
        &plan.bundle_sha256,
        &plan.trust_decision,
        plan.registry_rev,
        &hard,
        &pairs,
        &plan.live_state,
    );
    Ok(())
}

/// Plan the protected `sigfree` platform package from the built-in gate table.
/// This is the default image package and the no-bundle path used by the USB
/// wrapper; it never accepts a payload from the stick.
pub fn sigfree_plan(gates: &Gates, paths: &Paths) -> Result<Plan> {
    let mut mutations = Vec::new();
    let mut notes = Vec::new();
    for (name, version) in [("update-gates", 1u32), ("smack-permissive", 1u32)] {
        let outcome = builtin::mutations(name, version, gates, &paths.fs_root)?;
        notes.extend(outcome.notes);
        mutations.extend(outcome.mutations);
    }
    let mut plan = Plan {
        id: "sigfree".into(),
        version: "1.0.0".into(),
        display_name: "Signatureless Updates + DeSMACK".into(),
        manifest_sha256: String::new(),
        protected: true,
        removable: false,
        requires_reboot: true,
        provenance: "builtin".into(),
        mutations,
        directories: Vec::new(),
        services: Vec::new(),
        operations: vec!["update-gates@1".into(), "smack-permissive@1".into()],
        notes,
        micom: Vec::new(),
        schema: 1,
        lineage: String::new(),
        scope: "system".into(),
        provides: Vec::new(),
        requires: Vec::new(),
        conflicts: Vec::new(),
        replaces: Vec::new(),
        replace_specs: Vec::new(),
        retire_services: Vec::new(),
        tiles: Vec::new(),
        contributions: Vec::new(),
        limits: gates.limits.clone(),
        system_steps: vec!["update-gates@1".into(), "smack-permissive@1".into()],
        warnings: Vec::new(),
        firmware: gates.firmware.clone(),
        bundle_sha256: String::new(),
        // A built-in change is authored by the manager itself: there is no
        // bundle whose signature could be reported, so the recorded trust is
        // the manager-owned label.
        trust_decision: "manager".into(),
        source: None,
        registry_rev: 0,
        live_state: String::new(),
        plan_sha256: String::new(),
        plan_id: String::new(),
        consent_fp: String::new(),
        migration: None,
        remove_migration: None,
    };
    seal_plan(&mut plan, paths)?;
    Ok(plan)
}

pub fn build_plan(
    bundle: &Bundle,
    gates: &Gates,
    paths: &Paths,
    installed: Option<&Installed>,
) -> Result<Plan> {
    build_plan_with(bundle, gates, paths, installed, "unsigned", None)
}

/// Planner shared by schema 1 and schema 2. `trust` is the verified signature
/// decision (`unsigned` or `signed:<key-id>`); it is part of `consent_fp` and
/// the sole input to the unsigned H1, so `repo-trust`/`unsigned` both warn.
///
/// `source` is the pin the manager read out of `sources.lock` for this exact
/// bundle (`source::provenance_for_bundle`). It is validated, recorded in the
/// plan and — with an unsigned trust decision — turned into the `repo-trust`
/// H1. Nothing in the bundle can supply it.
pub fn build_plan_with(
    bundle: &Bundle,
    gates: &Gates,
    paths: &Paths,
    installed: Option<&Installed>,
    trust: &str,
    source: Option<&SourceProvenance>,
) -> Result<Plan> {
    build_plan_ignoring(bundle, gates, paths, installed, trust, source, &[])
}

/// `build_plan_with` while treating the named receipt ids as not installed.
///
/// A2 `migrate` needs this for the legacy adoption: `adopt` stores its receipt
/// under the package id, so the id is the package's, but the receipt's file
/// inventory is the legacy install's. Planning a migration as an upgrade of
/// that receipt would compare the manifest against files it never installed and
/// would reject the differing package lineage. The receipt is still read by the
/// caller and retained in `replaced_receipts`; it is simply not this bundle's
/// installed state.
pub fn build_plan_ignoring(
    bundle: &Bundle,
    gates: &Gates,
    paths: &Paths,
    installed: Option<&Installed>,
    trust: &str,
    source: Option<&SourceProvenance>,
    ignore_receipts: &[&str],
) -> Result<Plan> {
    let m = &bundle.manifest;
    if let Some(provenance) = source {
        provenance.validate()?;
    }
    if !m.is_compatible(&gates.firmware) {
        bail!(
            "package {} does not list firmware {} (it lists: {})",
            m.id,
            gates.firmware,
            m.firmware.join(", ")
        );
    }
    if !m.arch.iter().any(|a| a == "x86_64") {
        bail!("package {} has no x86_64 build", m.id);
    }
    check_manager_min(crate::PLATFORM_VERSION, m)?;
    for payload in &m.payload {
        if payload.size > gates.limits.max_payload_file_bytes {
            bail!(
                "package {} payload {} is {} bytes, above the gate limit {}",
                m.id,
                payload.path,
                payload.size,
                gates.limits.max_payload_file_bytes
            );
        }
    }
    check_schema2_scope_and_ownership(m)?;
    // Loopback-only daemon policy (docs/28). A LAN declaration is a request
    // that must equal the pinned AirPlay/CarPlay media grant exactly; anything
    // else fails the plan with the offending unit and address.
    crate::netpolicy::authorize(m)?;

    let mut known = Installed::all(paths)?;
    known.retain(|receipt| !ignore_receipts.contains(&receipt.id.as_str()));
    if let Some(receipt) = installed {
        if !known.iter().any(|r| r.id == receipt.id) {
            known.push(receipt.clone());
        }
    }
    validate_contributions(m, &known)?;
    let same_receipt = known.iter().find(|r| r.id == m.id);
    for adopt in &m.adopt {
        let adopted = known.iter().find(|receipt| {
            receipt.legacy_id == adopt.legacy_id && receipt.provenance == "legacy-adopted"
        });
        if adopted.is_none() && same_receipt.is_none() {
            bail!(
                "package {} declares adoption of {} but no legacy-adopted receipt exists; run `scourge-pkg adopt {} --approve` first",
                m.id,
                adopt.legacy_id,
                adopt.legacy_id
            );
        }
        if let Some(receipt) = adopted {
            let backup = receipt.adoption_backup.as_deref().ok_or_else(|| {
                anyhow::anyhow!(
                    "legacy-adopted receipt for {} has no adoption snapshot",
                    adopt.legacy_id
                )
            })?;
            if !Path::new(backup).is_dir() {
                bail!(
                    "adoption snapshot for {} is missing: {}",
                    adopt.legacy_id,
                    backup
                );
            }
        }
    }
    let replace_receipts: Vec<&Installed> = known
        .iter()
        .filter(|r| m.relations.replaces.iter().any(|replace| replace.id() == r.id))
        .collect();
    let mut prior_receipts: Vec<&Installed> = Vec::new();
    if let Some(receipt) = same_receipt {
        prior_receipts.push(receipt);
    }
    for receipt in &replace_receipts {
        if !prior_receipts.iter().any(|r| r.id == receipt.id) {
            prior_receipts.push(receipt);
        }
    }

    let mut mutations = Vec::new();
    let mut directories = Vec::new();
    let mut notes = Vec::new();
    let mut system_steps = Vec::new();
    for request in &m.permissions.micom {
        notes.push(format!(
            "MICOM request: {} -> {} (owner/broker grant required)",
            request.binary,
            request.operations.join(", ")
        ));
    }

    let new_destinations: HashSet<String> = m.files.iter().map(|f| f.destination.clone()).collect();
    let system_destinations: HashSet<String> = m
        .system_changes
        .iter()
        .filter_map(|change| match change {
            SystemChange::VendorCopy { destination, .. }
            | SystemChange::PreserveAndReplace { destination, .. }
            | SystemChange::QmlReplace { destination, .. } => Some(destination.clone()),
            SystemChange::FileRetire { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect();
    let retired_paths: HashSet<String> = m
        .system_changes
        .iter()
        .filter_map(|change| match change {
            SystemChange::FileRetire { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect();

    // Retire files and services belonging to a package this plan replaces.
    let mut retire_services: Vec<String> = Vec::new();
    for receipt in &replace_receipts {
        for file in &receipt.files {
            if new_destinations.contains(&file.destination)
                || system_destinations.contains(&file.destination)
            {
                continue;
            }
            let host = paths.host(&file.destination)?;
            if !host.exists() {
                bail!(
                    "{} from replaced package {} is missing; refusing the replacement",
                    file.destination,
                    receipt.id
                );
            }
            let current = sha256_file(&host)?;
            if current != file.sha256 {
                bail!(
                    "{} from replaced package {} has drifted (want {}, got {}); refusing the replacement",
                    file.destination,
                    receipt.id,
                    file.sha256,
                    current
                );
            }
            // A legacy-adopted receipt records the legacy bytes as its
            // snapshot, not a pre-adoption original. Replacing it must remove
            // the old managed file; the transaction backup is the rollback
            // source. Installed receipts still restore their prior layer.
            let restore_prior = receipt.provenance != "legacy-adopted";
            if restore_prior {
                if let Some(backup) = &file.backup {
                    let backup = PathBuf::from(backup);
                    if !backup.exists() {
                        bail!(
                            "backup for {} from replaced package {} is missing; refusing the replacement",
                            file.destination,
                            receipt.id
                        );
                    }
                    let data = read_bytes(&backup)?;
                    let (mode, uid, gid) = file_meta(&backup)?;
                    mutations.push(Mutation {
                        destination: file.destination.clone(),
                        expected: Expected::Sha256 { value: current },
                        result_sha256: Some(sha256_bytes(&data)),
                        contents: Some(data),
                        mode,
                        uid,
                        gid,
                        preserve_xattrs: true,
                        xattr_source: None,
                        description: format!("restore replaced package {}", receipt.id),
                        remove: false,
                    });
                    continue;
                }
            }
            mutations.push(Mutation {
                destination: file.destination.clone(),
                expected: Expected::Sha256 { value: current },
                result_sha256: None,
                contents: None,
                mode: 0,
                uid: 0,
                gid: 0,
                preserve_xattrs: false,
                xattr_source: None,
                description: format!("retire replaced package {}", receipt.id),
                remove: true,
            });
        }
        for unit in &receipt.services {
            if !m.services.iter().any(|s| &s.unit == unit)
                && !retire_services.contains(unit)
            {
                retire_services.push(unit.clone());
            }
        }
        if let Some(unit) = &receipt.legacy_service {
            if !m.services.iter().any(|s| &s.unit == unit)
                && !retire_services.contains(unit)
            {
                retire_services.push(unit.clone());
            }
        }
    }

    // The WiFi composite moves owner data before the package files land in
    // /rw_data/wifi; other system changes run after their package-owned
    // sources are installed.
    for change in m
        .system_changes
        .iter()
        .filter(|change| matches!(change, SystemChange::WifiNamespaceMigrate { .. }))
    {
        mutations.extend(system_change_mutations(
            bundle,
            paths,
            change,
            &mut notes,
            &mut system_steps,
            &mut directories,
        )?);
    }

    for spec in &m.files {
        let data = bundle.payload(&spec.payload)?;
        if data.len() as u64 != spec.size {
            bail!("payload size changed while planning: {}", spec.payload);
        }
        let sha = sha256_bytes(&data);
        if sha != spec.sha256 {
            bail!("payload hash changed while planning: {}", spec.payload);
        }
        let host = paths.host(&spec.destination)?;
        let expected = match expected_for(spec, &host, &prior_receipts, &sha)? {
            Some(e) => e,
            None => {
                notes.push(format!(
                    "{} already has the target bytes",
                    spec.destination
                ));
                continue;
            }
        };
        mutations.push(Mutation {
            destination: spec.destination.clone(),
            expected,
            result_sha256: Some(sha),
            contents: Some(data),
            mode: spec.mode,
            uid: spec.uid,
            gid: spec.gid,
            preserve_xattrs: spec.preserve_xattrs,
            xattr_source: None,
            description: format!("payload {}", spec.payload),
            remove: false,
        });
    }

    for change in m
        .system_changes
        .iter()
        .filter(|change| !matches!(change, SystemChange::WifiNamespaceMigrate { .. }))
    {
        mutations.extend(system_change_mutations(
            bundle,
            paths,
            change,
            &mut notes,
            &mut system_steps,
            &mut directories,
        )?);
    }

    let mut operations = Vec::new();
    for op in &m.operations {
        if !builtin::supported(&op.name, op.version) {
            bail!(
                "package {} requests unsupported built-in {}@{}",
                m.id,
                op.name,
                op.version
            );
        }
        if matches!(op.name.as_str(), "update-gates" | "smack-permissive")
            && (m.id != "sigfree" || !m.protected)
        {
            bail!(
                "{} is platform-owned; only the protected sigfree package may request {}",
                op.name,
                op.name
            );
        }
        let outcome = builtin::mutations(&op.name, op.version, gates, &paths.fs_root)?;
        notes.extend(outcome.notes);
        mutations.extend(outcome.mutations);
        operations.push(format!("{}@{}", op.name, op.version));
    }

    let mut destinations = HashSet::new();
    for mutation in &mutations {
        if !destinations.insert(mutation.destination.clone()) {
            bail!(
                "duplicate destination within the plan: {}",
                mutation.destination
            );
        }
    }

    let tiles: Vec<PlanTile> = m
        .ui
        .tiles
        .iter()
        .map(|t| PlanTile {
            tile_id: t.tile_id.clone(),
            order: t.order,
            display_name: t.display_name.clone(),
            tile_qml: t.tile_qml.clone(),
            page_qml: t.page_qml.clone(),
            icon: t.icon.clone(),
            allow_driving: t.allow_driving,
            qml_generation: t.qml_generation,
        })
        .collect();
    let replacing: HashSet<&str> = m
        .relations
        .replaces
        .iter()
        .map(|replace| replace.id())
        .collect();
    let layout_receipts: Vec<Installed> = known
        .iter()
        .filter(|receipt| receipt.id != m.id && !replacing.contains(receipt.id.as_str()))
        .cloned()
        .collect();
    let new_tiles: Vec<(u32, String, String)> = tiles
        .iter()
        .map(|tile| (tile.order, m.id.clone(), tile.tile_id.clone()))
        .collect();
    crate::layout::preflight(paths, &layout_receipts, &new_tiles)?;
    let planned: HashSet<String> = mutations.iter().map(|m| m.destination.clone()).collect();
    let input = PlanBuildInput {
        manifest: m,
        same_receipt,
        replace_receipts: &replace_receipts,
        all_installed: &known,
        planned_destinations: &planned,
        retired_paths: &retired_paths,
    };
    check_schema2_conflicts(&input, &tiles)?;

    // Both schemas go through the same classifier: schema 1 is a subset, not a
    // warning exemption. `from_context` derives the unsigned H1 from the trust
    // decision itself (`!trust.starts_with("signed:")`), so no trust label can
    // suppress it, and root mode comes from the live config, not the manifest.
    let mode = Config::load(paths)?.package_mode;
    let mut facts = warnings::WarningFacts::from_context(m, &known, trust, &mode);
    if let Some(provenance) = source {
        // A repository is "known" once a receipt records an install from it.
        // The flag only picks the wording: an unsigned install from a known
        // repository is still the `repo-trust` H1.
        let first_install = !known.iter().any(|receipt| {
            receipt
                .source
                .as_ref()
                .map(|installed| installed.repo == provenance.repo)
                .unwrap_or(false)
        });
        facts.source = Some(provenance.trust_fact(first_install));
    }
    let warnings = warnings::build(&facts);

    let mut plan = Plan {
        id: m.id.clone(),
        version: m.version.clone(),
        display_name: if m.display_name.is_empty() {
            m.id.clone()
        } else {
            m.display_name.clone()
        },
        manifest_sha256: bundle.manifest_sha256.clone(),
        protected: m.protected,
        removable: m.removable && !m.protected,
        requires_reboot: m.requires_reboot,
        provenance: "manager".into(),
        mutations,
        directories,
        services: m.services.clone(),
        operations,
        notes,
        micom: m.permissions.micom.clone(),
        schema: m.schema,
        lineage: m.lineage.clone(),
        scope: m.effective_scope().to_string(),
        provides: m.relations.provides.clone(),
        requires: m.relations.requires.clone(),
        conflicts: m.relations.conflicts.clone(),
        replaces: m.relations.replaces.iter().map(|r| r.id().to_string()).collect(),
        replace_specs: m.relations.replaces.clone(),
        retire_services,
        tiles,
        contributions: m.ui.contributions.clone(),
        limits: gates.limits.clone(),
        system_steps,
        warnings,
        firmware: gates.firmware.clone(),
        bundle_sha256: bundle.manifest_sha256.clone(),
        trust_decision: trust.to_string(),
        source: source.cloned(),
        registry_rev: 0,
        live_state: String::new(),
        plan_sha256: String::new(),
        plan_id: String::new(),
        consent_fp: String::new(),
        migration: None,
        remove_migration: None,
    };
    seal_plan(&mut plan, paths)?;
    Ok(plan)
}

#[derive(Debug, Serialize, Deserialize)]
struct JournalStep {
    seq: u64,
    destination: String,
    backup: Option<String>,
    #[serde(default)]
    prior_sha: Option<String>,
    installed_sha: Option<String>,
    created: bool,
    status: String,
}

/// One systemd enable link removed by a removal transaction. The full set is
/// journaled before the first unlink, so a later refusal, rollback or crash
/// recovery can restore the exact pre-state.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct WantsLink {
    /// Device-absolute path, e.g. `/etc/systemd/system/x.wants/u.service`.
    path: String,
    /// The exact symlink target, relative or absolute.
    target: String,
}

const WANTS_JOURNAL: &str = "wants.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServicePriorState {
    pub unit: String,
    pub enabled: Option<bool>,
    pub active: Option<bool>,
}

/// One `is-active` answer. `Deadline` is "no answer before the bound", never
/// an assumption about the unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation {
    State(String),
    Deadline,
}

/// A queued `--no-block` action's outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    Done,
    Failed,
    TimedOut,
}

/// The `systemctl` client could not be spawned, or a *mutating* verb exited
/// non-zero. `/remove` maps this to `systemd_unavailable`; `/apply` keeps its
/// existing body because this only changes the error's type, not its text.
#[derive(Debug)]
pub struct SystemdFailure {
    pub detail: String,
}

impl std::fmt::Display for SystemdFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for SystemdFailure {}

fn systemd_failure(detail: impl Into<String>) -> anyhow::Error {
    SystemdFailure {
        detail: detail.into(),
    }
    .into()
}

/// The typed systemd failure a removal call can map to 503.
pub fn systemd_failure_of(error: &anyhow::Error) -> Option<&SystemdFailure> {
    error.chain().find_map(|cause| cause.downcast_ref::<SystemdFailure>())
}

/// `/remove` answers 503 for a spawn/mutating systemd failure; `/apply`
/// keeps its existing generic error body.
fn map_removal_systemd(error: anyhow::Error) -> anyhow::Error {
    if systemd_failure_of(&error).is_some() {
        return crate::service::Refusal::SystemdUnavailable(format!("{error:#}")).into();
    }
    error
}

/// Default budget for each removal-unit confirmation and boolean systemctl
/// probe. `SCOURGE_REMOVE_CONFIRM_MS` is the test/VM seam.
pub const REMOVE_CONFIRM: Duration = Duration::from_secs(10);

struct Bounded {
    success: bool,
    stdout: String,
    timed_out: bool,
}

/// The first word of `systemctl`'s answer, with the tool's own vocabulary
/// left intact; an empty answer is `unknown`, not `inactive`.
fn unit_word(stdout: &str) -> String {
    let word = stdout
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if word.is_empty() {
        "unknown".to_string()
    } else {
        word
    }
}

pub struct Engine<'a> {
    pub paths: &'a Paths,
    pub no_systemd: bool,
    /// `systemctl` binary; tests point this at a fake. Production uses PATH.
    pub systemctl: PathBuf,
    /// Confirmation budget for removal and bounded boolean probes (default 10 s).
    pub remove_confirm: Duration,
    /// The one mutation guard this engine works under. Present when a caller
    /// higher up already holds it (the CLI, the HTTP surface or a job); absent
    /// when this engine takes it itself for the whole operation.
    guard: Option<&'a crate::guard::MutationGuard<'a>>,
}

/// Dependency guard: removing a provider must not silently strand an
/// installed consumer.  Requirements are carried in each receipt so this
/// check needs no network and works for receipts from older manager versions
/// (empty requirements are just unconstrained).  Another installed provider
/// that still satisfies the requirement keeps the removal legal.
fn providers_satisfy(required: &Capability, providers: &HashSet<(String, u32)>) -> bool {
    providers.iter().any(|(name, version)| {
        name == &required.name
            && match &required.range {
                Some(range) => version_matches_capability(range, *version).unwrap_or(false),
                None => *version == required.version,
            }
    })
}

pub(crate) fn ensure_no_installed_dependents(paths: &Paths, installed: &Installed) -> Result<()> {
    if installed.provides.is_empty() {
        return Ok(());
    }
    let others = Installed::all(paths)?;
    let mut remaining_providers: HashSet<(String, u32)> = HashSet::new();
    for other in &others {
        if other.id == installed.id {
            continue;
        }
        for cap in &other.provides {
            remaining_providers.insert((cap.name.clone(), cap.version));
        }
    }
    let removed_providers: HashSet<(String, u32)> = installed
        .provides
        .iter()
        .map(|cap| (cap.name.clone(), cap.version))
        .collect();
    for other in &others {
        if other.id == installed.id {
            continue;
        }
        for req in &other.requires {
            if providers_satisfy(req, &removed_providers)
                && !providers_satisfy(req, &remaining_providers)
            {
                bail!(
                    "package {} is required by installed package {} (capability {})",
                    installed.id,
                    other.id,
                    req.name
                );
            }
        }
    }
    Ok(())
}

impl<'a> Engine<'a> {
    pub fn new(paths: &'a Paths) -> Self {
        Engine {
            paths,
            no_systemd: std::env::var_os("SCOURGE_NO_SYSTEMD").is_some(),
            systemctl: std::env::var_os("SCOURGE_SYSTEMCTL")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("systemctl")),
            remove_confirm: std::env::var("SCOURGE_REMOVE_CONFIRM_MS")
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .map(Duration::from_millis)
                .unwrap_or(REMOVE_CONFIRM),
            guard: None,
        }
    }

    /// Test constructor: no service activation and the normal systemctl name.
    pub fn for_test(paths: &'a Paths) -> Self {
        Engine {
            paths,
            no_systemd: true,
            systemctl: PathBuf::from("systemctl"),
            remove_confirm: Duration::from_millis(300),
            guard: None,
        }
    }

    /// Work under a guard the caller already holds. This is the only way a
    /// caller can run a mutation without the engine taking the lock again.
    pub fn with_guard(
        paths: &'a Paths,
        guard: &'a crate::guard::MutationGuard<'a>,
    ) -> Self {
        let mut engine = Engine::new(paths);
        engine.guard = Some(guard);
        engine
    }

    fn systemctl(&self, args: &[&str]) -> Result<()> {
        let status = Command::new(&self.systemctl)
            .args(args)
            .status()
            .map_err(|error| {
                systemd_failure(format!(
                    "cannot run {} {}: {error}",
                    self.systemctl.display(),
                    args.join(" ")
                ))
            })?;
        if !status.success() {
            return Err(systemd_failure(format!(
                "systemctl {} failed",
                args.join(" ")
            )));
        }
        Ok(())
    }

    /// One `systemctl` invocation under an absolute deadline. A non-zero exit
    /// is data, not an error; only a spawn failure is. A child that outlives
    /// the deadline is killed, so no caller can inherit systemd's 90 s wait.
    fn systemctl_bounded(&self, args: &[&str], deadline: Instant) -> Result<Bounded> {
        let mut child = Command::new(&self.systemctl)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                systemd_failure(format!(
                    "cannot run {} {}: {error}",
                    self.systemctl.display(),
                    args.join(" ")
                ))
            })?;
        let mut stdout = child.stdout.take();
        loop {
            match child.try_wait()? {
                Some(status) => {
                    let mut text = String::new();
                    if let Some(out) = stdout.as_mut() {
                        let _ = out.read_to_string(&mut text);
                    }
                    return Ok(Bounded {
                        success: status.success(),
                        stdout: text,
                        timed_out: false,
                    });
                }
                None => {
                    let now = Instant::now();
                    if now >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Ok(Bounded {
                            success: false,
                            stdout: String::new(),
                            timed_out: true,
                        });
                    }
                    std::thread::sleep(
                        Duration::from_millis(10).min(deadline.saturating_duration_since(now)),
                    );
                }
            }
        }
    }

    /// `is-active <unit>` under the caller's deadline. A non-zero exit is the
    /// tool's "not active" answer and is read from stdout, never treated as a
    /// probe failure.
    pub fn unit_state(&self, unit: &str, deadline: Instant) -> Result<Observation> {
        let out = self.systemctl_bounded(&["is-active", "--", unit], deadline)?;
        if out.timed_out {
            return Ok(Observation::Deadline);
        }
        Ok(Observation::State(unit_word(&out.stdout)))
    }

    /// `is-enabled <unit>` under its own short budget. `None` means the probe
    /// did not answer; it is reported, never written and never gating.
    pub fn unit_enabled(&self, unit: &str, deadline: Instant) -> Result<Option<bool>> {
        let out = self.systemctl_bounded(&["is-enabled", "--", unit], deadline)?;
        if out.timed_out {
            return Ok(None);
        }
        Ok(Some(matches!(
            unit_word(&out.stdout).as_str(),
            "enabled" | "enabled-runtime"
        )))
    }

    /// `--no-block start <unit>`: queue the start and return, never wait for
    /// systemd's activation job.
    pub fn start_unit(&self, unit: &str, deadline: Instant) -> Result<Cmd> {
        self.unit_action("start", unit, deadline)
    }

    /// `--no-block stop <unit>`: the same bound as Start.
    pub fn stop_unit(&self, unit: &str, deadline: Instant) -> Result<Cmd> {
        self.unit_action("stop", unit, deadline)
    }

    fn unit_action(&self, verb: &str, unit: &str, deadline: Instant) -> Result<Cmd> {
        let out = self.systemctl_bounded(&["--no-block", verb, "--", unit], deadline)?;
        Ok(if out.timed_out {
            Cmd::TimedOut
        } else if out.success {
            Cmd::Done
        } else {
            Cmd::Failed
        })
    }

    /// Removal's pre-flight. A declared unit that is not down refuses the
    /// removal (the owner must stop it through `/service` first). A file-only
    /// unit is stopped through the same bounded `--no-block stop` path `/service`
    /// uses, then polled with the explicit Stop/removal down predicate
    /// (`inactive`, `failed`, or the vendor systemd 225 `unknown` compatibility
    /// answer). A spawn failure is a `SystemdFailure`; a stop exit is data, and
    /// the probe decides.
    ///
    /// Returns the pre-stop enabled/active snapshot so a later transaction
    /// rollback restores the state that existed before this pre-flight stopped
    /// anything. Every unit is probed before the first stop. Each unit's prior
    /// state is recorded before its stop attempt, and all recorded units are
    /// restored if a later stop or probe is refused, so a pre-flight failure
    /// leaves the live state as it found it.
    fn confirm_removal_units(
        &self,
        units: &[String],
        declared: &[String],
    ) -> Result<Vec<ServicePriorState>> {
        if units.is_empty() {
            return Ok(Vec::new());
        }
        if self.no_systemd {
            return Err(systemd_failure(
                "systemd control is disabled (SCOURGE_NO_SYSTEMD)",
            ));
        }
        let priors = self.capture_units(units)?;
        let mut observed = Vec::with_capacity(units.len());
        for unit in units {
            let deadline = Instant::now() + self.remove_confirm;
            let state = match self.unit_state(unit, deadline)? {
                Observation::State(state) => state,
                Observation::Deadline => {
                    return Err(crate::service::Refusal::UnitRunning {
                        unit: unit.clone(),
                        detail: "is-active did not answer before the deadline".into(),
                    }
                    .into())
                }
            };
            observed.push(state);
        }
        for (unit, state) in units.iter().zip(&observed) {
            if !crate::service::is_down_for_stop(state)
                && declared.iter().any(|declared_unit| declared_unit == unit)
            {
                return Err(crate::service::Refusal::UnitRunning {
                    unit: unit.clone(),
                    detail: format!("state: {state}"),
                }
                .into());
            }
        }
        let mut stopped: Vec<ServicePriorState> = Vec::new();
        for ((unit, state), prior) in units.iter().zip(&observed).zip(&priors) {
            if crate::service::is_down_for_stop(state) {
                continue;
            }
            // A stop can take effect even when its command or the next probe
            // fails. Record this unit before the attempt so every post-stop
            // error path restores it as well as earlier units.
            stopped.push(prior.clone());
            let deadline = Instant::now() + self.remove_confirm;
            let stop_result = (|| -> Result<()> {
                let queued = self.stop_unit(unit, deadline)?;
                if queued == Cmd::TimedOut {
                    return Err(crate::service::Refusal::UnitRunning {
                        unit: unit.clone(),
                        detail: "stop did not answer before the deadline".into(),
                    }
                    .into());
                }
                let mut delay = Duration::ZERO;
                loop {
                    if !delay.is_zero() {
                        std::thread::sleep(delay);
                    }
                    let state = match self.unit_state(unit, deadline)? {
                        Observation::State(state) => state,
                        Observation::Deadline => {
                            return Err(crate::service::Refusal::UnitRunning {
                                unit: unit.clone(),
                                detail: "is-active did not answer before the deadline".into(),
                            }
                            .into())
                        }
                    };
                    if crate::service::is_down_for_stop(&state) {
                        return Ok(());
                    }
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(crate::service::Refusal::UnitRunning {
                            unit: unit.clone(),
                            detail: format!("state: {state}"),
                        }
                        .into());
                    }
                    delay = crate::service::DEFAULT_INTERVAL
                        .min(deadline.saturating_duration_since(now));
                }
            })();
            if let Err(error) = stop_result {
                if let Err(restore_error) = self.restore_services(&stopped) {
                    eprintln!(
                        "warning: could not restore removal units after stop failure: {restore_error:#}"
                    );
                }
                return Err(error);
            }
        }
        Ok(priors)
    }

    /// Preflight and collect every `<base>/*.wants/<unit>` symlink this
    /// removal will delete. All links are validated before any is touched, so
    /// a non-symlink in a later `.wants` directory refuses before the first
    /// unlink. Absent bases/dirs/links are no-ops.
    fn collect_unit_links(&self, units: &[String]) -> Result<Vec<WantsLink>> {
        if units.is_empty() {
            return Ok(Vec::new());
        }
        const BASES: [&str; 2] = ["/etc/systemd/system", "/usr/lib/systemd/system"];
        let mut links = Vec::new();
        for base in BASES {
            let base_host = self.paths.host(base)?;
            let entries = match fs::read_dir(&base_host) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("cannot read {}", base_host.display()))
                }
            };
            for entry in entries {
                let entry = entry?;
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    continue;
                };
                if !name.ends_with(".wants") {
                    continue;
                }
                if !entry.file_type()?.is_dir() {
                    return Err(anyhow::anyhow!(
                        "refusing to sweep {}: not a directory",
                        entry.path().display()
                    ));
                }
                for unit in units {
                    let link = entry.path().join(unit);
                    match fs::symlink_metadata(&link) {
                        Ok(metadata) => {
                            if !metadata.file_type().is_symlink() {
                                return Err(anyhow::anyhow!(
                                    "refusing to remove non-symlink {}",
                                    link.display()
                                ));
                            }
                            let target = fs::read_link(&link)
                                .with_context(|| format!("cannot read {}", link.display()))?;
                            links.push(WantsLink {
                                path: format!("{base}/{name}/{unit}"),
                                target: target.to_string_lossy().to_string(),
                            });
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => {
                            return Err(error)
                                .with_context(|| format!("cannot inspect {}", link.display()))
                        }
                    }
                }
            }
        }
        Ok(links)
    }

    /// Journal the full link set durably, then remove each link. A crash after
    /// the journal has one record per removed link, and `restore_unit_links`
    /// puts them back on rollback or recovery. A non-symlink is rejected by
    /// `collect_unit_links` before the journal/removal.
    fn sweep_unit_links(&self, txn_dir: &Path, units: &[String]) -> Result<()> {
        let links = self.collect_unit_links(units)?;
        if links.is_empty() {
            return Ok(());
        }
        atomic_write(
            &txn_dir.join(WANTS_JOURNAL),
            &serde_json::to_vec_pretty(&links)?,
            0o600,
            0,
            0,
            None,
        )?;
        for link in &links {
            let host = self.paths.host(&link.path)?;
            match fs::remove_file(&host) {
                Ok(()) => crate::util::fsync_dir(host.parent().unwrap_or(&host))?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("cannot remove {}", host.display()))
                }
            }
            crate::failpoint::crash_at("post-link");
        }
        Ok(())
    }

    /// Restore the links journaled by [`Engine::sweep_unit_links`], if any.
    /// Called after service restoration so `enable`/`disable` cannot undo the
    /// recorded pre-state. A non-symlink in the way fails closed.
    fn restore_unit_links(&self, txn_dir: &Path) -> Result<()> {
        let journal = txn_dir.join(WANTS_JOURNAL);
        let bytes = match fs::read(&journal) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("cannot read {}", journal.display()))
            }
        };
        let links: Vec<WantsLink> = serde_json::from_slice(&bytes)
            .with_context(|| format!("malformed {}", journal.display()))?;
        for link in links.iter().rev() {
            let host = self.paths.host(&link.path)?;
            match fs::symlink_metadata(&host) {
                Ok(metadata) => {
                    if !metadata.file_type().is_symlink() {
                        return Err(anyhow::anyhow!(
                            "cannot restore {}: a non-symlink is in the way",
                            link.path
                        ));
                    }
                    if fs::read_link(&host)
                        .map(|target| target == Path::new(&link.target))
                        .unwrap_or(false)
                    {
                        continue;
                    }
                    fs::remove_file(&host)
                        .with_context(|| format!("cannot replace {}", host.display()))?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("cannot inspect {}", host.display()))
                }
            }
            if let Some(parent) = host.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("cannot create {}", parent.display()))?;
            }
            std::os::unix::fs::symlink(&link.target, &host)
                .with_context(|| format!("cannot restore {}", host.display()))?;
            crate::util::fsync_dir(host.parent().unwrap_or(&host))?;
        }
        Ok(())
    }

    /// `systemctl is-enabled/is-active` style probe under an absolute
    /// deadline. A non-zero exit is a false answer, not a transaction error;
    /// a timeout is an error because no answer must never be captured as
    /// `false` in a snapshot or verification.
    fn systemctl_bool(&self, args: &[&str], deadline: Instant) -> Result<bool> {
        let out = self.systemctl_bounded(args, deadline)?;
        if out.timed_out {
            return Err(systemd_failure(format!(
                "systemctl {} did not answer before the deadline",
                args.join(" ")
            )));
        }
        Ok(out.success)
    }

    fn capture_services(&self, plan: &Plan) -> Result<Vec<ServicePriorState>> {
        let mut units: Vec<String> = plan.services.iter().map(|s| s.unit.clone()).collect();
        for unit in &plan.retire_services {
            if !units.contains(unit) {
                units.push(unit.clone());
            }
        }
        self.capture_units(&units)
    }

    /// Probe the current state of `units`, so a rollback or a recovery can put
    /// them back exactly. Both probes for one unit share its confirmation
    /// budget; a timeout is an error, never a captured `false`.
    fn capture_units(&self, units: &[String]) -> Result<Vec<ServicePriorState>> {
        if self.no_systemd {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for unit in units {
            let deadline = Instant::now() + self.remove_confirm;
            let enabled = self.systemctl_bool(&["is-enabled", "--quiet", unit], deadline)?;
            let active = self.systemctl_bool(&["is-active", "--quiet", unit], deadline)?;
            out.push(ServicePriorState {
                unit: unit.clone(),
                enabled: Some(enabled),
                active: Some(active),
            });
        }
        Ok(out)
    }

    fn restore_services(&self, states: &[ServicePriorState]) -> Result<()> {
        let mut restored = Vec::new();
        self.restore_services_tracked(states, &mut restored)
    }

    /// [`Engine::restore_services`], recording each unit as it is put back.
    ///
    /// A caller whose rollback has to retire what this call restored cannot wait
    /// for it to return: a failure on the second unit would leave the first one
    /// running with nothing recording it. Each state therefore enters
    /// `restored` before the unit is touched — `retire_services` is idempotent,
    /// so a unit this call never changed is simply stopped and disabled back to
    /// the state the replacement left it in, while a unit it did start is never
    /// missed.
    fn restore_services_tracked(
        &self,
        states: &[ServicePriorState],
        restored: &mut Vec<ServicePriorState>,
    ) -> Result<()> {
        if self.no_systemd || states.is_empty() {
            return Ok(());
        }
        for state in states {
            if util::is_reserved_unit(&state.unit) {
                bail!(
                    "{} is a reserved manager unit; refusing to restore its state",
                    state.unit
                );
            }
        }
        let _ = self.systemctl(&["daemon-reload"]);
        for state in states {
            restored.push(state.clone());
            if state.active == Some(false) {
                let _ = self.systemctl(&["stop", &state.unit]);
            }
            match state.enabled {
                Some(true) => self.systemctl(&["enable", &state.unit])?,
                Some(false) => {
                    let _ = self.systemctl(&["disable", &state.unit]);
                }
                None => {}
            }
            if state.active == Some(true) {
                self.systemctl(&["start", &state.unit])?;
            }
        }
        Ok(())
    }

    /// Re-retire services a rolled-back removal had just restored. The state
    /// they are returned to is the one a replacement left them in: stopped and
    /// disabled by `prepare_services`.
    fn retire_services(&self, states: &[ServicePriorState]) -> Result<()> {
        if self.no_systemd || states.is_empty() {
            return Ok(());
        }
        for state in states {
            if util::is_reserved_unit(&state.unit) {
                bail!(
                    "{} is a reserved manager unit; refusing to retire it",
                    state.unit
                );
            }
        }
        let _ = self.systemctl(&["daemon-reload"]);
        for state in states {
            self.systemctl(&["stop", &state.unit])?;
            self.systemctl(&["disable", &state.unit])?;
        }
        Ok(())
    }

    fn check_space(&self, plan: &Plan) -> Result<()> {
        let mut per_fs: HashMap<PathBuf, (u64, u64)> = HashMap::new();
        let mut backup_total: u64 = 0;
        for m in &plan.mutations {
            let host = self.paths.host(&m.destination)?;
            let parent = host.parent().unwrap_or(&host).to_path_buf();
            let existing = fs::metadata(&host).map(|md| Some(md.len())).unwrap_or(None).unwrap_or(0);
            backup_total = backup_total.saturating_add(existing);
            let new_bytes = m.contents.as_ref().map(|c| c.len() as u64).unwrap_or(0);
            // An overwrite keeps the old inode, its backup and the new temp
            // file at once; a create needs only the new bytes.
            let need = new_bytes
                .saturating_add(existing)
                .saturating_add(existing)
                .saturating_add(plan.limits.free_space_margin_bytes);
            let entry = per_fs.entry(parent).or_insert((0, 0));
            entry.0 = entry.0.saturating_add(need);
            entry.1 = entry.1.saturating_add(1);
        }
        if backup_total > plan.limits.max_total_backup_bytes {
            bail!(
                "backup requirement {} exceeds max_total_backup_bytes {}",
                backup_total,
                plan.limits.max_total_backup_bytes
            );
        }
        let (backup_free, _) = free_space(&self.paths.backups())?;
        let backup_need = backup_total.saturating_add(plan.limits.free_space_margin_bytes);
        if backup_free < backup_need {
            bail!(
                "not enough free space for backups: need {}, {} available",
                backup_need,
                backup_free
            );
        }
        for (parent, (need, inodes)) in per_fs {
            let (free, free_inodes) = free_space(&parent)?;
            if free < need {
                bail!(
                    "not enough free space for {}: need {} bytes, {} available",
                    parent.display(),
                    need,
                    free
                );
            }
            if free_inodes < inodes {
                bail!(
                    "not enough free inodes for {}: need {}, {} available",
                    parent.display(),
                    inodes,
                    free_inodes
                );
            }
        }
        Ok(())
    }

    fn write_journal(file: &mut File, step: &JournalStep) -> Result<()> {
        serde_json::to_writer(&mut *file, step)?;
        file.write_all(b"\n")?;
        file.sync_data()?;
        Ok(())
    }

    fn prepare_services(&self, plan: &Plan) -> Result<()> {
        if !self.no_systemd && !plan.retire_services.is_empty() {
            self.systemctl(&["daemon-reload"])?;
            for unit in &plan.retire_services {
                self.systemctl(&["stop", unit])?;
                if self.systemctl_bool(
                    &["is-active", "--quiet", unit],
                    Instant::now() + self.remove_confirm,
                )? {
                    bail!("service {unit} is still active after stop");
                }
                self.systemctl(&["disable", unit])?;
            }
        }
        if let Some(migration) = &plan.migration {
            // Stop and quiesce are one path: the legacy writer must really be
            // gone (inactive, declared port closed, declared process absent)
            // before the snapshot or the first mutation. A failure here rolls
            // back with nothing written and restores the captured state.
            crate::migrate::verify_quiesced(migration)?;
        }
        Ok(())
    }

    fn deactivate_services(&self, plan: &Plan) -> Result<()> {
        if self.no_systemd || plan.services.is_empty() {
            return Ok(());
        }
        let _ = self.systemctl(&["daemon-reload"]);
        for service in &plan.services {
            let _ = self.systemctl(&["stop", &service.unit]);
            if service.enable {
                let _ = self.systemctl(&["disable", &service.unit]);
            }
        }
        Ok(())
    }

    fn activate_services(
        &self,
        plan: &Plan,
        remove: bool,
        runtime_soft_warnings: &mut Vec<String>,
    ) -> Result<()> {
        if self.no_systemd || plan.services.is_empty() {
            return Ok(());
        }
        self.systemctl(&["daemon-reload"])?;
        for service in &plan.services {
            if remove {
                let _ = self.systemctl(&["stop", &service.unit]);
                if service.enable {
                    self.systemctl(&["disable", &service.unit])?;
                }
            } else {
                if service.enable {
                    self.systemctl(&["enable", &service.unit])?;
                }
                match service.start {
                    Some(ServiceStart::Try) => {
                        // A try start records the attempt; a failure to become
                        // active is a Soft warning and does not roll back.
                        let restarted = self.systemctl(&["restart", &service.unit]);
                        let active = if restarted.is_ok() {
                            self.systemctl_bool(
                                &["is-active", "--quiet", &service.unit],
                                Instant::now() + self.remove_confirm,
                            )
                                .unwrap_or(false)
                        } else {
                            false
                        };
                        if !active {
                            runtime_soft_warnings.push(format!(
                                "service {} did not become active (start: try)",
                                service.unit
                            ));
                        }
                    }
                    Some(ServiceStart::Require) => {
                        // A failed restart and an inactive unit are the same
                        // transaction failure; report the actionable reason.
                        let _ = self.systemctl(&["restart", &service.unit]);
                        if !self.systemctl_bool(
                            &["is-active", "--quiet", &service.unit],
                            Instant::now() + self.remove_confirm,
                        )? {
                            bail!(
                                "service {} did not become active (start: require); rolling back",
                                service.unit
                            );
                        }
                    }
                    None => {}
                }
            }
        }
        Ok(())
    }

    /// Low-level apply without consent revalidation. External surfaces (CLI,
    /// HTTP, jobs) must use [`Engine::apply_consented`]; this entry point is
    /// kept for internal removal/built-in paths and tests.
    pub fn apply(&self, plan: &Plan) -> Result<Receipt> {
        self.apply_inner(plan, None, &[], &[], self.guard, None)
    }

    /// Apply a plan with per-warning consent. Consent, plan content and the
    /// target live state are revalidated while the mutation lock is held; a
    /// changed state is a stale plan and never auto-replayed.
    pub fn apply_consented(&self, plan: &Plan, consent: &Consent) -> Result<Receipt> {
        self.apply_inner(
            plan,
            Some(consent),
            &consent.accepted_warnings,
            &consent.accepted_warning_ids,
            self.guard,
            None,
        )
    }

    /// `accepted_warnings` is the paired `(code, id)` record and
    /// `accepted_warning_ids` is the full accepted ID set. They are separate
    /// because a warning without a stable code has no pair: its ID is the only
    /// record, and dropping it here would make a receipt (and a queued job's
    /// revalidation) disagree with the consent the owner gave.
    fn apply_inner(
        &self,
        plan: &Plan,
        consent: Option<&Consent>,
        accepted_warnings: &[AcceptedWarning],
        accepted_warning_ids: &[String],
        guard: Option<&crate::guard::MutationGuard<'_>>,
        service_prior_override: Option<Vec<ServicePriorState>>,
    ) -> Result<Receipt> {
        let removing = plan.provenance == "remove";
        // Reserved manager paths are refused before the first effect, whatever
        // produced the plan: an install, a replacement or a removal.
        reject_reserved_manager_plan(plan)?;
        self.paths.ensure_dirs()?;
        self.check_space(plan)?;
        // One guard for the whole mutation: the caller's if it has one, else
        // taken here. It refuses a pending transaction or an unfinished
        // recovery before anything is touched.
        let owned_guard;
        let _guard: &crate::guard::MutationGuard<'_> = match guard.or(self.guard) {
            Some(guard) => guard,
            None => {
                owned_guard = crate::guard::MutationGuard::acquire(
                    self.paths,
                    if removing { "remove" } else { "apply" },
                )?;
                &owned_guard
            }
        };
        // The Park gate is server-side and read under the mutation lock, not
        // from a UI acknowledgement or a plan-time snapshot.
        crate::vehicle::check_park(self.paths).map_err(anyhow::Error::new)?;
        if let Some(consent) = consent {
            plan.validate_consent(consent, self.paths)?;
        }
        let mut replaced_receipts = Vec::new();
        if !removing {
            for id in &plan.replaces {
                if let Some(receipt) = Installed::load(self.paths, id)? {
                    replaced_receipts.push(receipt);
                }
            }
        }
        let txn = new_transaction_id(&plan.id);
        let txn_dir = self.paths.transactions().join(&txn);
        fs::create_dir_all(&txn_dir)?;
        let plan_json = serde_json::to_vec_pretty(&plan.view())?;
        atomic_write(&txn_dir.join("plan.json"), &plan_json, 0o644, 0, 0, None)?;
        let mut service_prior = match service_prior_override {
            Some(prior) => prior,
            None => self.capture_services(plan)?,
        };
        if removing {
            // A removal restores the services a replacement retired. Their
            // current (retired) state belongs in the snapshot too, so a
            // rollback or a crash during the restore returns them to retired
            // instead of leaving an old unit enabled or active.
            if let Some(installed) = Installed::load(self.paths, &plan.id)? {
                let units: Vec<String> = installed
                    .replaced_service_states
                    .iter()
                    .map(|state| state.unit.clone())
                    .collect();
                for state in self.capture_units(&units)? {
                    if !service_prior.iter().any(|prior| prior.unit == state.unit) {
                        service_prior.push(state);
                    }
                }
            }
        }
        atomic_write(
            &txn_dir.join("services.json"),
            &serde_json::to_vec_pretty(&service_prior)?,
            0o600,
            0,
            0,
            None,
        )?;
        snapshot_state(self.paths, &txn_dir.join("state-before"))?;
        // Ownership record first, then the marker: both are durable before the
        // first effect, and the boot id names the transaction's origin.
        crate::guard::mark_pending(self.paths, &txn_dir, &txn, &plan.plan_sha256)?;
        // The audit intent precedes the first effect and blocks on failure
        // (WS5 §1). Nothing has been touched yet, so undo the in-flight
        // bookkeeping: leaving the pending marker would refuse every later
        // mutation over a transaction that never started.
        if let Err(error) = crate::audit::record_intent(
            self.paths,
            &txn,
            if removing { "remove" } else { "apply" },
            &plan.id,
            &format!("version={} plan={}", plan.version, plan.plan_id),
        ) {
            crate::guard::clear_pending(&txn_dir);
            let _ = fs::remove_dir_all(&txn_dir);
            return Err(error);
        }
        let mut journal = OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(txn_dir.join("journal.jsonl"))?;
        let mount = remount_root_rw(&self.paths.fs_root)?;
        let mut applied: Vec<(Mutation, Option<PathBuf>)> = Vec::new();
        let mut records: Vec<FileRecord> = Vec::new();
        let mut unchanged: Vec<String> = Vec::new();
        let mut runtime_soft_warnings: Vec<String> = Vec::new();
        let mut seq = 0u64;
        let mut grant_changed = false;
        // Services a removal re-activated for replaced packages; a later
        // failure in the same transaction must retire them again.
        let mut replaced_restored: Vec<ServicePriorState> = Vec::new();
        // A removal restores the receipts it replaced. One of them can carry
        // this package's own id (a migration replaces the adopted `battery`
        // receipt and keeps it), so its file is the restored record and the
        // removal must not delete it afterwards.
        let mut restored_receipt_ids: Vec<String> = Vec::new();
        let mut dirs = plan.directories.clone();
        dirs.sort_by_key(|dir| dir.path.matches('/').count());
        let mut created_dirs: Vec<String> = Vec::new();
        for dir in &dirs {
            let host = self.paths.host(&dir.path)?;
            if host.exists() || fs::symlink_metadata(&host).is_ok() {
                let meta = fs::symlink_metadata(&host)?;
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    bail!("directory destination is not a real directory: {}", dir.path);
                }
                if meta.mode() & 0o7777 != dir.mode || meta.uid() != dir.uid || meta.gid() != dir.gid {
                    bail!(
                        "directory {} metadata differs (want {:o} {}:{}, got {:o} {}:{})",
                        dir.path,
                        dir.mode,
                        dir.uid,
                        dir.gid,
                        meta.mode() & 0o7777,
                        meta.uid(),
                        meta.gid()
                    );
                }
                continue;
            }
            let parent = host.parent().ok_or_else(|| anyhow::anyhow!("directory has no parent: {}", dir.path))?;
            record_missing_parents(self.paths, &host, &mut created_dirs);
            fs::create_dir_all(parent)?;
            fs::create_dir(&host)?;
            fs::set_permissions(&host, fs::Permissions::from_mode(dir.mode))?;
            chown_path(&host, dir.uid, dir.gid)?;
            created_dirs.push(dir.path.clone());
            Self::persist_created_dirs(&txn_dir, &mut created_dirs)?;
        }
        // `atomic_write` creates a missing parent implicitly, so a crash could
        // leave a directory tree the pre-state never had. Record those parents
        // too, shallowest first, and `remove_created_dirs` can undo the whole
        // tree.
        for m in &plan.mutations {
            let host = self.paths.host(&m.destination)?;
            record_missing_parents(self.paths, &host, &mut created_dirs);
        }
        Self::persist_created_dirs(&txn_dir, &mut created_dirs)?;

        let mut migration_commit: Option<crate::migrate::MigrationCommit> = None;
        let result = (|| -> Result<()> {
            if removing {
                // The links `enable` created are swept while `/` is writable
                // and before any unit file is deleted. A link that cannot be
                // removed fails the removal closed.
                crate::failpoint::crash_at("pre-sweep");
                let units: Vec<String> = plan
                    .services
                    .iter()
                    .map(|service| service.unit.clone())
                    .collect();
                self.sweep_unit_links(&txn_dir, &units).map_err(|error| {
                    crate::service::Refusal::Internal(format!(
                        "cannot sweep systemd enable links: {error:#}"
                    ))
                })?;
                crate::failpoint::crash_at("post-sweep");
            }
            self.prepare_services(plan)?;
            if plan.migration.is_some() {
                // Quiesce first, then snapshot: the captured legacy state is
                // the pre-migration one, and every hash is re-verified against
                // the approved plan before the first write.
                let legacy_unit = plan
                    .migration
                    .as_ref()
                    .map(|migration| migration.service.clone())
                    .unwrap_or_default();
                let prior = service_prior
                    .iter()
                    .find(|state| state.unit == legacy_unit)
                    .cloned();
                migration_commit = Some(crate::migrate::prepare_commit(
                    self.paths,
                    plan,
                    &txn,
                    prior.as_ref(),
                )?);
            }
            for m in &plan.mutations {
                let host = self.paths.host(&m.destination)?;
                reject_symlink_destination(&host)?;
                let exists = host.exists();
                let prior_sha = if exists {
                    Some(sha256_file(&host)?)
                } else {
                    None
                };
                if let Some(current) = &prior_sha {
                    if let Some(result) = &m.result_sha256 {
                        if current == result {
                            seq += 1;
                            Self::write_journal(
                                &mut journal,
                                &JournalStep {
                                    seq,
                                    destination: m.destination.clone(),
                                    backup: None,
                                    prior_sha: None,
                                    installed_sha: Some(current.clone()),
                                    created: false,
                                    status: "already-present".into(),
                                },
                            )?;
                            if !unchanged.contains(&m.destination) {
                                unchanged.push(m.destination.clone());
                            }
                            continue;
                        }
                    }
                    match &m.expected {
                        Expected::Absent => {
                            bail!("{} appeared while applying", m.destination)
                        }
                        Expected::Sha256 { value } if value == current => {}
                        Expected::Sha256 { value } => bail!(
                            "{} changed during the transaction (want {}, got {})",
                            m.destination,
                            value,
                            current
                        ),
                    }
                } else if matches!(m.expected, Expected::Sha256 { .. }) {
                    bail!("{} disappeared during the transaction", m.destination);
                }

                let backup = if exists {
                    let path = backup_path(
                        self.paths,
                        &plan.id,
                        &txn,
                        seq as usize,
                        &m.destination,
                    )?;
                    crate::failpoint::crash_at("pre-backup");
                    copy_file_with_metadata(&host, &path)?;
                    File::open(&path)?.sync_all()?;
                    util::fsync_dir(path.parent().unwrap_or(&path))?;
                    crate::failpoint::crash_at("post-backup");
                    Some(path)
                } else {
                    None
                };
                seq += 1;
                crate::failpoint::crash_at("pre-intent");
                Self::write_journal(
                    &mut journal,
                    &JournalStep {
                        seq,
                        destination: m.destination.clone(),
                        backup: backup.as_ref().map(|p| p.to_string_lossy().to_string()),
                        prior_sha: prior_sha.clone(),
                        installed_sha: m.result_sha256.clone(),
                        created: !exists,
                        status: "intent".into(),
                    },
                )?;
                // From here the destination changes: a crash after this
                // point must be undone from the journaled intent.
                crate::failpoint::crash_at("post-intent");
                applied.push((m.clone(), backup.clone()));
                crate::failpoint::crash_at("pre-write");
                if m.remove {
                    fs::remove_file(&host)
                        .with_context(|| format!("cannot remove {}", host.display()))?;
                    util::fsync_dir(host.parent().unwrap_or(&host))?;
                } else {
                    let contents = m
                        .contents
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("write mutation has no contents"))?;
                    let preserve = if backup.is_some() {
                        backup.as_deref()
                    } else {
                        None
                    };
                    atomic_write(
                        &host,
                        contents,
                        m.mode,
                        m.uid,
                        m.gid,
                        if m.preserve_xattrs { preserve } else { None },
                    )?;
                }
                if let Some(result) = &m.result_sha256 {
                    let got = sha256_file(&host)?;
                    if &got != result {
                        bail!(
                            "{} did not verify after write (want {}, got {})",
                            m.destination,
                            result,
                            got
                        );
                    }
                } else if host.exists() {
                    bail!("{} still exists after remove", m.destination);
                }
                // The write is durable but the journal still says `intent`:
                // this is the window recovery has to undo from the backup.
                crate::failpoint::crash_at("post-write");
                Self::write_journal(
                    &mut journal,
                    &JournalStep {
                        seq,
                        destination: m.destination.clone(),
                        backup: backup.as_ref().map(|p| p.to_string_lossy().to_string()),
                        prior_sha: prior_sha.clone(),
                        installed_sha: m.result_sha256.clone(),
                        created: !exists,
                        status: "applied".into(),
                    },
                )?;
                // Migration bookkeeping (old-receipt retirement, account
                // renames, owner-data moves, shared-QML restore and the
                // marker) is transaction state, not a file owned by the new
                // package receipt. Recording it would make the next same-id
                // plan reject the receipt as an unknown extra managed file.
                let managed_by_receipt = !(m.description.starts_with("restore pre-Wifi1b")
                    || m.description.starts_with("retire Wifi1b")
                    || m.description.starts_with("rename wifi1b account")
                    || m.description.starts_with("wifi data move")
                    || m.description == "wifi namespace marker"
                    // A2 migration bookkeeping: the restored host QML, the
                    // retired legacy files and the marker belong to the
                    // migration, not to the migrated package's inventory.
                    || m.description.starts_with(crate::migrate::STEP_HOST_RESTORE)
                    || m.description.starts_with(crate::migrate::STEP_LEGACY_RETIRE)
                    || m.description == crate::migrate::STEP_MARKER);
                if managed_by_receipt {
                    let operation = if m.description.starts_with("retire replaced package") {
                        "retire"
                    } else if m.description.starts_with("restore replaced package") {
                        "restore-replaced"
                    } else if m.remove {
                        "remove"
                    } else {
                        "write"
                    };
                    records.push(FileRecord {
                        destination: m.destination.clone(),
                        sha256: m.result_sha256.clone().unwrap_or_default(),
                        operation: operation.into(),
                        prior_sha256: prior_sha,
                        backup: backup.as_ref().map(|p| p.to_string_lossy().to_string()),
                    });
                }
            }

            if !removing {
                let grant = crate::micom::issue(self.paths, &plan.id, &plan.micom)?;
                grant_changed = grant.changed;
                if grant.changed {
                    crate::micom::reload_broker();
                }
            }
            self.activate_services(plan, removing, &mut runtime_soft_warnings)?;
            // A migration refreshes the Home UI after the commit instead: the
            // transaction is durable by then, so a missing helper can only add
            // a Soft warning to the committed receipt.
            if plan.migration.is_none()
                && plan
                    .system_steps
                    .iter()
                    .any(|step| step == "home-ui-refresh")
            {
                // A manager-owned system change: the QML is on disk and the
                // services are up, so the live UI can be refreshed. An
                // incomplete refresh is a Soft warning; the layout still
                // survives a reboot, so it never rolls the transaction back.
                if let Some(warning) = crate::homeui::refresh(self.paths).soft_warning() {
                    runtime_soft_warnings.push(warning);
                }
            }
            if !removing && plan.micom.is_empty() {
                // A package that dropped its MICOM requests on upgrade loses
                // the grant, but only after activation has succeeded.
                if crate::micom::revoke(self.paths, &plan.id).unwrap_or(false) {
                    crate::micom::reload_broker();
                }
            }
            // Receipt ownership changes are part of the transaction: a crash
            // before the receipt commit is rolled back from state-before.
            if removing {
                let installed_now = Installed::load(self.paths, &plan.id)?
                    .ok_or_else(|| anyhow::anyhow!("{} is not installed", plan.id))?;
                if crate::micom::revoke(self.paths, &plan.id)? {
                    crate::micom::reload_broker();
                }
                for replaced in &installed_now.replaced_receipts {
                    replaced.save(self.paths)?;
                    restored_receipt_ids.push(replaced.id.clone());
                }
                if !installed_now.replaced_receipts.is_empty() {
                    // Grants and tokens first: a restored service must never
                    // start before the grant it runs under exists.
                    for replaced in &installed_now.replaced_receipts {
                        let requests = [MicomRequest {
                            binary: String::new(),
                            operations: replaced.micom.clone(),
                            reason: "restore replaced package".into(),
                        }];
                        if crate::micom::issue(self.paths, &replaced.id, &requests)?.changed {
                            crate::micom::reload_broker();
                        }
                    }
                    self.restore_services(&installed_now.replaced_service_states)?;
                    replaced_restored = installed_now.replaced_service_states.clone();
                }
                // Restore the captured legacy state in both directions, inside
                // the transaction: a unit captured inactive+disabled is
                // stopped and disabled here too, not left as it is. Doing it
                // before the receipt is dropped keeps a failed restore
                // recoverable; `remove` re-verifies afterwards and keeps the
                // receipt if the post-commit step fails.
                if !installed_now.legacy_id.is_empty() {
                    // Links and labels first: a captured unit that was active
                    // must never start with the package's labels or before its
                    // owner links exist.
                    crate::adopt::restore_after_remove(self.paths, &installed_now)
                        .with_context(|| format!(
                            "captured links or SMACK labels for {} were not restored",
                            installed_now.id))?;
                    if let Some(unit) = &installed_now.legacy_service {
                        crate::adopt::restore_service_state(
                            unit,
                            installed_now.legacy_service_active,
                            installed_now.legacy_service_enabled,
                        )
                        .with_context(|| format!("legacy service {unit} was not restored"))?;
                    }
                }
            } else {
                for replaced in &plan.replaces {
                    if crate::micom::revoke(self.paths, replaced)? {
                        crate::micom::reload_broker();
                    }
                    Installed::remove_file(self.paths, replaced)?;
                }
            }
            Ok(())
        })();

        let mut soft_warnings: Vec<String> = plan
            .warnings
            .iter()
            .filter(|w| !w.accept_required)
            .map(|w| w.id.clone())
            .collect();
        soft_warnings.extend(runtime_soft_warnings.iter().cloned());

        if let Err(error) = result {
            let grant_result = if grant_changed {
                crate::micom::revoke(self.paths, &plan.id).map(|_| ())
            } else {
                Ok(())
            };
            let deactivate_result = self.deactivate_services(plan);
            let retire_result = self.retire_services(&replaced_restored);
            let rollback_result = self.rollback(&txn_dir, &mut journal, &applied);
            let restore_result = self.restore_services(&service_prior);
            // After service restore: an `enable` here may recreate a link, and
            // the journaled pre-state is authoritative.
            let links_result = self.restore_unit_links(&txn_dir);
            if rollback_result.is_ok() {
                // Every journaled mutation is back where it started, so the
                // migration snapshot is dead scratch; a rollback that did not
                // verify keeps it as evidence.
                crate::migrate::discard_snapshot(self.paths, &plan.id, &txn);
            }
            let mount_result = mount.restore();
            let mut note = format!("rolled back: {error}");
            for (label, failed) in [
                ("rollback incomplete", rollback_result.as_ref().err()),
                ("service restore incomplete", restore_result.as_ref().err()),
                ("wants link restore incomplete", links_result.as_ref().err()),
                ("service deactivate incomplete", deactivate_result.as_ref().err()),
                ("replaced service retire incomplete", retire_result.as_ref().err()),
                ("grant revoke incomplete", grant_result.as_ref().err()),
                ("root remount restore incomplete", mount_result.as_ref().err()),
            ] {
                if let Some(e) = failed {
                    note.push_str(&format!("; {label}: {e:#}"));
                }
            }
            let mut receipt = Receipt {
                status: "failed".into(),
                package: plan.id.clone(),
                version: plan.version.clone(),
                transaction: txn.clone(),
                action: if removing { "remove".into() } else { "apply".into() },
                changed: Vec::new(),
                unchanged: unchanged.clone(),
                rolled_back: applied
                    .iter()
                    .map(|(mutation, _)| mutation.destination.clone())
                    .collect(),
                operations: plan.operations.clone(),
                requires_reboot: plan.requires_reboot,
                plan_id: plan.plan_id.clone(),
                consent_fp: plan.consent_fp.clone(),
                trust: plan.trust_decision.clone(),
                accepted_warnings: accepted_warnings.to_vec(),
                accepted_warning_ids: accepted_warning_ids.to_vec(),
                soft_warnings,
                note,
                audit: crate::audit::OK.to_string(),
                source: plan.source.clone(),
                finished_at: util::now_epoch(),
            };
            let complete = rollback_result.is_ok()
                && restore_result.is_ok()
                && links_result.is_ok()
                && deactivate_result.is_ok()
                && retire_result.is_ok()
                && grant_result.is_ok()
                && mount_result.is_ok();
            // A failed transaction still gets its outcome line: the trail then
            // shows intent → failed/rolled-back instead of a dangling intent.
            if !crate::audit::record_outcome(
                self.paths,
                &txn,
                if removing { "remove" } else { "apply" },
                &receipt.package,
                if complete {
                    crate::audit::ROLLED_BACK
                } else {
                    crate::audit::FAILED
                },
                &receipt.note,
            ) {
                receipt.audit = crate::audit::DEGRADED.to_string();
            }
            let _ = receipt.save(self.paths);
            if grant_changed || !replaced_restored.is_empty() {
                // `rollback` restored the policy from state-before; the broker
                // must reload the grants it actually enforces now.
                crate::micom::reload_broker();
            }
            if !complete {
                // Keep the pending marker: startup recovery retries the
                // rollback and the service restore before any mutation.
                return Err(anyhow::anyhow!(
                    "{error:#}; rollback incomplete, do not claim success"
                ));
            }
            atomic_write(
                &txn_dir.join("rolled-back"),
                b"rolled-back\n",
                0o644,
                0,
                0,
                None,
            )?;
            crate::guard::clear_pending(&txn_dir);
            return Err(error);
        }

        if plan.system_steps.iter().any(|step| step == "wifi-namespace-migrate") {
            remove_empty_tree(&self.paths.host(WIFI_OLD_ROOT)?);
            cleanup_wifi_generated_assets(self.paths);
        }
        mount.restore()?;
        // A migration receipt points at the snapshot its transaction created;
        // dropping that transaction directory would leave the receipt with a
        // dangling restore point.
        let retain = (plan.removable || plan.migration.is_some()) && !removing;
        let mut retired_state: Vec<ServicePriorState> = service_prior
            .iter()
            .filter(|state| plan.retire_services.contains(&state.unit))
            .cloned()
            .collect();
        // A migrated receipt always names the legacy unit's captured state,
        // even when the capture itself is empty (`SCOURGE_NO_SYSTEMD`, or a
        // run where systemd could not answer): the inverse cross-checks the
        // snapshot against that entry and treats a missing one as a rewritten
        // record, so the migration has to write the same pair the snapshot
        // recorded — the captured state, defaulted exactly as the snapshot
        // defaults it.
        if let Some(migration) = &plan.migration {
            if !migration.service.is_empty()
                && !retired_state
                    .iter()
                    .any(|state| state.unit == migration.service)
            {
                let prior = service_prior
                    .iter()
                    .find(|state| state.unit == migration.service);
                retired_state.push(ServicePriorState {
                    unit: migration.service.clone(),
                    enabled: prior.and_then(|state| state.enabled),
                    active: Some(prior.and_then(|state| state.active).unwrap_or(false)),
                });
            }
        }
        if !removing && replaced_receipts.is_empty() {
            // A repeated idempotent apply no longer sees the replaced
            // packages installed, but the receipt must keep the ownership
            // needed to restore them when this package is removed.
            if let Some(previous) = Installed::load(self.paths, &plan.id)? {
                if !previous.replaced_receipts.is_empty() {
                    replaced_receipts = previous.replaced_receipts.clone();
                    retired_state = previous.replaced_service_states.clone();
                }
            }
        }
        // `changed` reports this transaction's own writes; the merged
        // inventory below also carries files an earlier version installed.
        let changed_this_txn: Vec<String> = records
            .iter()
            .map(|record| record.destination.clone())
            .collect();
        let mut receipt_files = records;
        if retain {
            // An upgrade must keep the original restore point for every file
            // the package already owned, and unchanged (already-present) files
            // must stay in the receipt inventory. A migration is not an
            // upgrade: the receipt under this id is the *adopted* legacy
            // install, whose file records describe legacy files this package
            // does not own. They stay in the retained receipt instead.
            if plan.migration.is_none() {
                if let Some(previous) = Installed::load(self.paths, &plan.id)? {
                    for previous_file in &previous.files {
                        if receipt_files
                            .iter()
                            .any(|record| record.destination == previous_file.destination)
                        {
                            continue;
                        }
                        receipt_files.push(previous_file.clone());
                    }
                    for record in &mut receipt_files {
                        if let Some(previous_file) = previous
                            .files
                            .iter()
                            .find(|file| file.destination == record.destination)
                        {
                            record.backup = previous_file.backup.clone();
                        }
                    }
                }
            }
            // The receipt points at a transaction backup directory; a later
            // apply uses a fresh transaction id, so it can never overwrite a
            // backup that the current receipt still needs.
            for record in &receipt_files {
                if let Some(path) = &record.backup {
                    if !Path::new(path).is_file() {
                        bail!("retained backup for {} is missing: {path}", record.destination);
                    }
                }
            }
        } else {
            // Keep the in-flight backups until the receipt commits; recovery
            // needs them if a state write fails after this point.
            for rec in &mut receipt_files {
                rec.backup = None;
            }
        }
        let retained_files = receipt_files.clone();
        let mut receipt = Receipt {
            status: "ok".into(),
            package: plan.id.clone(),
            version: plan.version.clone(),
            transaction: txn.clone(),
            action: if removing { "remove".into() } else { "apply".into() },
            changed: changed_this_txn,
            unchanged: unchanged.clone(),
            rolled_back: Vec::new(),
            operations: plan.operations.clone(),
            requires_reboot: plan.requires_reboot,
            plan_id: plan.plan_id.clone(),
            consent_fp: plan.consent_fp.clone(),
            trust: plan.trust_decision.clone(),
            accepted_warnings: accepted_warnings.to_vec(),
            accepted_warning_ids: accepted_warning_ids.to_vec(),
            soft_warnings,
            audit: crate::audit::OK.to_string(),
            source: plan.source.clone(),
            note: if plan.requires_reboot {
                "installed; reboot required for replaced running binaries".into()
            } else {
                String::new()
            },
            finished_at: util::now_epoch(),
        };
        if !removing {
            // A repeated idempotent apply must not replace the installed
            // receipt with an empty mutation list; remove/rollback still need
            // the original file backups.
            // A reapply can produce only already-present mutations (for
            // example preserve-and-replace drop-ins) and therefore no new
            // file records. Keep the existing package receipt and its
            // file/backup inventory instead of replacing it with files: [].
            if receipt_files.is_empty() {
                if let Some(mut existing) = Installed::load(self.paths, &plan.id)? {
                    // `trust` is the one installed field that comes from the
                    // consent rather than the manifest (byte-identical here), so
                    // a no-op reapply must refresh it; otherwise `status` keeps
                    // reporting the stale decision ("unknown" for a record
                    // written before the field existed) next to a receipt that
                    // knows it.
                    if existing.trust != receipt.trust {
                        existing.trust = receipt.trust.clone();
                    }
                    // A flag-only reapply still refreshes the runtime service
                    // grant from the plan, so a revoked grant cannot survive
                    // just because no file changed.
                    existing.services =
                        plan.services.iter().map(|s| s.unit.clone()).collect();
                    existing.service_specs = plan.services.clone();
                    existing.save(self.paths)?;
                    // Same durable commit point as the main path; a reapply with
                    // no new file records must fail injectably there too.
                    crate::failpoint::crash_at("pre-receipt");
                    receipt.save(self.paths)?;
                    crate::failpoint::crash_at("post-receipt");
                    atomic_write(&txn_dir.join("complete"), b"complete\n", 0o644, 0, 0, None)?;
                    crate::guard::clear_pending(&txn_dir);
                    self.record_commit_outcome(
                        &mut receipt,
                        &txn,
                        if removing { "remove" } else { "apply" },
                        if removing {
                            crate::audit::REMOVED
                        } else {
                            crate::audit::APPLIED
                        },
                    );
                    return Ok(receipt);
                }
            }
            // A plan that carries no migration of its own still describes a
            // package whose install replaced a legacy one: an upgrade writes a
            // fresh file inventory, but the migration record is the only
            // description of what this install replaced and the only reference
            // to the snapshot holding the patched host QML. Dropping it would
            // prune that snapshot as unreferenced and lose the audit trail, so
            // it is carried over unchanged.
            let carried_migration = if plan.migration.is_none() {
                Installed::load(self.paths, &plan.id)?.and_then(|previous| previous.migration)
            } else {
                None
            };
            let mut installed = Installed {
                id: plan.id.clone(),
                version: plan.version.clone(),
                display_name: plan.display_name.clone(),
                manifest_sha256: plan.manifest_sha256.clone(),
                provenance: plan.provenance.clone(),
                trust: plan.trust_decision.clone(),
                protected: plan.protected,
                removable: plan.removable,
                requires_reboot: plan.requires_reboot,
                installed_at: util::now_epoch(),
                files: receipt_files,
                operations: plan
                    .operations
                    .iter()
                    .filter_map(|s| {
                        let (name, version) = s.split_once('@')?;
                        Some(OperationRecord {
                            name: name.to_string(),
                            version: version.parse().ok()?,
                            result: "ok".into(),
                        })
                    })
                    .collect(),
                services: plan.services.iter().map(|s| s.unit.clone()).collect(),
                service_specs: plan.services.clone(),
                data: Vec::new(),
                micom: crate::micom::operations_for(self.paths, &plan.id).unwrap_or_default(),
                lineage: plan.lineage.clone(),
                class: String::new(),
                scope: plan.scope.clone(),
                provides: plan.provides.clone(),
                requires: plan.requires.clone(),
                conflicts: plan.conflicts.clone(),
                replaces: plan.replace_specs.clone(),
                ui_tiles: plan
                    .tiles
                    .iter()
                    .map(|t| InstalledTile {
                        tile_id: t.tile_id.clone(),
                        order: t.order,
                        display_name: t.display_name.clone(),
                        tile_qml: t.tile_qml.clone(),
                        page_qml: t.page_qml.clone(),
                        icon: t.icon.clone(),
                        allow_driving: t.allow_driving,
                        qml_generation: t.qml_generation,
                    })
                    .collect(),
                ui_contributions: plan.contributions.clone(),
                legacy_id: String::new(),
                adoption_backup: None,
                replaced_receipts: replaced_receipts.clone(),
                replaced_service_states: retired_state,
                owner_links: Vec::new(),
                legacy_service: None,
                legacy_service_active: false,
                legacy_service_enabled: None,
                migration: migration_commit
                    .as_ref()
                    .map(|commit| commit.record.clone())
                    .or(carried_migration),
                source: plan.source.clone(),
            };
            if let Some(commit) = &migration_commit {
                // The legacy receipt is retained *inside* the migrated receipt
                // so removal can restore it; it must not stay a second live
                // package next to the one that replaced it. A migration bundle
                // may also declare `replaces` for another installed package,
                // so the two sets merge instead of one overwriting the other:
                // the generic removal path restores every receipt either edge
                // recorded, while the A2 inverse refuses a migrated receipt
                // that retained more than the legacy adoption until that
                // capability lands (docs/25 §4.2).
                for replaced in &commit.replaced_receipts {
                    if !installed
                        .replaced_receipts
                        .iter()
                        .any(|kept| kept.id == replaced.id)
                    {
                        installed.replaced_receipts.push(replaced.clone());
                    }
                }
            }
            installed.save(self.paths)?;
            if !plan.replaces.is_empty() {
                crate::failpoint::crash_at("pre-replace");
                for replaced in &plan.replaces {
                    let _ = crate::micom::revoke(self.paths, replaced);
                    let _ = Installed::remove_file(self.paths, replaced);
                }
                crate::failpoint::crash_at("post-replace");
            }
            if let Some(commit) = &migration_commit {
                // The legacy receipt now lives inside the migrated receipt.
                // Dropping the live file is part of the same commit: a crash
                // before the receipt write is rolled back from state-before.
                // A retained adoption has no file to drop (its id is the
                // package id, and that file is the receipt just written).
                crate::failpoint::crash_at("pre-replace");
                if let Some(id) = &commit.retire_receipt {
                    Installed::remove_file(self.paths, id)?;
                }
                crate::failpoint::crash_at("post-replace");
            }
        } else if !restored_receipt_ids.iter().any(|id| id == &plan.id) {
            // The removed package's own receipt goes, unless the removal just
            // restored a replaced receipt under the same id.
            Installed::remove_file(self.paths, &plan.id)?;
        }
        crate::failpoint::crash_at("pre-registry");
        match self.paths.bump_registry_rev().and_then(|revision| {
            crate::registry::publish(self.paths, revision)?;
            crate::layout::publish(self.paths, revision)
        }) {
            Ok(()) => {}
            Err(error) => receipt
                .soft_warnings
                .push(format!("installed, activation pending: {error:#}")),
        }
        crate::failpoint::crash_at("post-registry");
        // The receipt write is the durable commit point recovery reads; a
        // crash before it must roll back, a crash after it must complete.
        crate::failpoint::crash_at("pre-receipt");
        receipt.save(self.paths)?;
        crate::failpoint::crash_at("post-receipt");
        atomic_write(&txn_dir.join("complete"), b"complete\n", 0o644, 0, 0, None)?;
        crate::guard::clear_pending(&txn_dir);
        self.record_commit_outcome(
                    &mut receipt,
                    &txn,
                    if removing { "remove" } else { "apply" },
                    if removing {
                        crate::audit::REMOVED
                    } else {
                        crate::audit::APPLIED
                    },
                );
        if plan.migration.is_some()
            && plan
                .system_steps
                .iter()
                .any(|step| step == crate::migrate::STEP_HOME_UI_REFRESH)
        {
            // The migration is committed: the files, the receipt and the
            // marker are durable. An incomplete refresh is recorded on the
            // committed receipt as a Soft warning and never reported as a
            // completed refresh, and it can never roll the commit back.
            if let Some(warning) = crate::homeui::refresh(self.paths).soft_warning() {
                receipt.soft_warnings.push(warning);
                let _ = receipt.save(self.paths);
            }
        }
        if !retain {
            if let Ok(dir) = self.paths.backup_txn_dir(&plan.id, &txn) {
                let _ = fs::remove_dir_all(dir);
            }
        } else {
            // The commit already landed: a receipt that cannot be read is a
            // reason to skip the prune and say so, never a reason to fail a
            // committed transaction.
            if let Err(error) = prune_package_backups(self.paths, &plan.id, &txn, &retained_files) {
                receipt.soft_warnings.push(format!("{error:#}"));
                let _ = receipt.save(self.paths);
            }
        }
        Ok(receipt)
    }

    /// Record the outcome of a committed transaction (WS5 §1).
    ///
    /// The commit already landed, so a failed append never undoes it: the
    /// trail is marked degraded, the receipt carries `audit: degraded` and is
    /// written again, and the caller still returns the receipt. Only the
    /// *intent* can stop a mutation.
    fn record_commit_outcome(
        &self,
        receipt: &mut Receipt,
        txn: &str,
        operation: &str,
        result: &str,
    ) {
        let recorded = crate::audit::record_outcome(
            self.paths,
            txn,
            operation,
            &receipt.package,
            result,
            &receipt.note,
        );
        if recorded {
            return;
        }
        receipt.audit = crate::audit::DEGRADED.to_string();
        // The receipt is the commit record; re-saving it is how the missing
        // outcome is visible after the fact. A failure here cannot lose the
        // commit either — the first save already landed.
        let _ = receipt.save(self.paths);
    }

    fn rollback(
        &self,
        txn_dir: &Path,
        journal: &mut File,
        applied: &[(Mutation, Option<PathBuf>)],
    ) -> Result<()> {
        for (seq, (m, backup)) in applied.iter().enumerate().rev() {
            let host = self.paths.host(&m.destination)?;
            reject_symlink_destination(&host)?;
            if let Some(backup) = backup {
                if !backup.is_file() {
                    bail!(
                        "rollback backup for {} is missing; refusing to report a complete rollback",
                        m.destination
                    );
                }
                if let Expected::Sha256 { value } = &m.expected {
                    if &sha256_file(backup)? != value {
                        bail!(
                            "rollback backup for {} does not match the planned prior hash",
                            m.destination
                        );
                    }
                }
                let data = read_bytes(backup)?;
                let meta = fs::metadata(backup)?;
                atomic_write(
                    &host,
                    &data,
                    meta.mode() & 0o7777,
                    meta.uid(),
                    meta.gid(),
                    Some(backup),
                )?;
            } else if host.exists() {
                fs::remove_file(&host)?;
            }
            let _ = Self::write_journal(
                journal,
                &JournalStep {
                    seq: seq as u64 + 1,
                    destination: m.destination.clone(),
                    backup: backup.as_ref().map(|p| p.to_string_lossy().to_string()),
                    prior_sha: None,
                    installed_sha: None,
                    created: false,
                    status: "rolled-back".into(),
                },
            );
        }
        self.remove_created_dirs(txn_dir);
        restore_state(self.paths, &txn_dir.join("state-before"))?;
        // The state snapshot carries the MICOM policy; the broker must reload
        // the grants it actually enforces, whether or not this transaction
        // changed one itself.
        crate::micom::reload_broker();
        publish_registry(self.paths)?;
        Ok(())
    }

    /// Record the directories this transaction created, shallowest first, so
    /// `remove_created_dirs` can undo them deepest first.
    fn persist_created_dirs(txn_dir: &Path, created: &mut Vec<String>) -> Result<()> {
        created.sort_by_key(|path| (path.matches('/').count(), path.clone()));
        created.dedup();
        if created.is_empty() {
            return Ok(());
        }
        atomic_write(
            &txn_dir.join("dirs.json"),
            &serde_json::to_vec(created)?,
            0o644,
            0,
            0,
            None,
        )
    }

    /// `retain == plan.removable && !removing` in `apply_inner`. A rollback is
    /// unconditional; a committed apply only drops its transaction directory
    /// when the plan was not retained, so recovery reads the plan it journaled.
    fn plan_removable(txn_dir: &Path) -> bool {
        fs::read(txn_dir.join("plan.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|value| value.get("removable").and_then(|flag| flag.as_bool()))
            // An unreadable plan keeps its backups: never drop what might still
            // be a restore point.
            .unwrap_or(true)
    }

    /// A migration receipt points at the snapshot its own transaction created
    /// (`PlanMigration`), so recovery must keep that directory even for a
    /// package whose own receipt is not retained. An unreadable plan keeps its
    /// backups, like [`Engine::plan_removable`].
    /// The legacy unit a half-done inverse restored, from its `plan.json`. A
    /// removal that crashed after it started the legacy unit leaves that unit
    /// running while the journal rollback takes its files away again, so
    /// recovery stops and disables it first.
    /// The inverse facts a crashed removal journaled, when this transaction is
    /// one. Recovery needs them to put the migration marker back.
    fn plan_inverse(txn_dir: &Path) -> Option<crate::remove_migrated::PlanRemoveMigrated> {
        let bytes = fs::read(txn_dir.join("plan.json")).ok()?;
        let plan: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        serde_json::from_value(plan.get("remove_migration")?.clone()).ok()
    }

    fn plan_inverse_unit(txn_dir: &Path) -> Option<String> {
        let bytes = fs::read(txn_dir.join("plan.json")).ok()?;
        let plan: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        plan.get("remove_migration")?
            .get("service")?
            .as_str()
            .filter(|unit| !unit.is_empty())
            .map(|unit| unit.to_string())
    }

    fn plan_is_migration(txn_dir: &Path) -> bool {
        let Some(value) = fs::read(txn_dir.join("plan.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        else {
            // Never drop what might still be a restore point.
            return true;
        };
        value
            .get("migration")
            .map(|migration| !migration.is_null())
            .unwrap_or(false)
    }

    /// Drop `backups/<package>/<txn>` for this transaction, and the package's
    /// backup directory when nothing else lives there.
    fn remove_transaction_backups(&self, txn: &str) {
        let Ok(entries) = fs::read_dir(self.paths.backups()) else {
            return;
        };
        for entry in entries.flatten() {
            let package_dir = entry.path();
            if !package_dir.is_dir() {
                continue;
            }
            let transaction_dir = package_dir.join(txn);
            if transaction_dir.is_dir() {
                let _ = fs::remove_dir_all(&transaction_dir);
            }
            if fs::read_dir(&package_dir)
                .map(|mut rest| rest.next().is_none())
                .unwrap_or(false)
            {
                let _ = fs::remove_dir(&package_dir);
            }
        }
    }

    /// Remove the directories the forward path created for this transaction.
    /// A crash leaves the record in `dirs.json`; recovery has to replay the
    /// removal, or an abandoned package directory survives a rollback.
    fn remove_created_dirs(&self, txn_dir: &Path) {
        if let Ok(bytes) = fs::read(txn_dir.join("dirs.json")) {
            if let Ok(dirs) = serde_json::from_slice::<Vec<String>>(&bytes) {
                for path in dirs.iter().rev() {
                    // A recorded parent can sit above an allowlisted root
                    // (`/opt`), which `host()` rejects with a destination
                    // error. It came from the filesystem, not from a manifest.
                    let host = self
                        .paths
                        .host(path)
                        .unwrap_or_else(|_| self.paths.fs_root.join(path.trim_start_matches('/')));
                    let _ = fs::remove_dir(&host);
                }
            }
        }
    }

    /// Conservative recovery: any transaction with a pending marker and no
    /// completion marker is rolled back before a new transaction is allowed.
    pub fn recover(&self) -> Result<Vec<String>> {
        self.paths.ensure_dirs()?;
        // Recovery is the repair path, so it takes the guard in recovery mode:
        // the marker or a pending transaction must not lock the repair out.
        let guard = crate::guard::MutationGuard::acquire_recovery(self.paths)?;
        let pending = pending_transaction(self.paths)?;
        // Name the transaction, not its absolute path: the marker is read by an
        // owner looking at one device.
        let pending_name = pending.as_ref().map(|path| {
            Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| path.clone())
        });
        let mut marker = crate::guard::RecoveryMarker::begin(self.paths, pending_name)?;
        let outcome = self.recover_inner();
        match outcome {
            Ok(out) => {
                // Verified success: nothing may still be pending, and the
                // marker is removed only now.
                if let Some(still) = pending_transaction(self.paths)? {
                    let reason = format!("recovery left {still} pending; not verified");
                    marker.fail(self.paths, &reason)?;
                    bail!("{reason}");
                }
                crate::guard::RecoveryMarker::clear(self.paths)?;
                drop(guard);
                Ok(out)
            }
            Err(error) => {
                let reason = format!("{error:#}");
                // Keep the marker: the next mutation is refused until a
                // recovery verifies, and the reason is visible to the owner.
                marker.fail(self.paths, reason)?;
                Err(error)
            }
        }
    }

    fn recover_inner(&self) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.paths.transactions())? {
            let entry = entry?;
            let dir = entry.path();
            if !dir.is_dir() || !dir.join("pending").exists() {
                continue;
            }
            let txn = entry.file_name().to_string_lossy().to_string();
            if dir.join("complete").exists() {
                crate::guard::clear_pending(&dir);
                continue;
            }
            if dir.join("adoption.json").exists() {
                out.push(crate::adopt::recover_pending(self.paths, &dir)?);
                continue;
            }
            let commit_receipt = fs::read(self.paths.receipts().join(format!("{txn}.json")))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Receipt>(&bytes).ok());
            let committed = commit_receipt
                .as_ref()
                .is_some_and(|receipt| receipt.status == "ok");
            if committed {
                // Mirror the forward cleanup exactly. `Engine::remove` drops
                // the removed package's transaction directories but keeps every
                // snapshot a restored receipt still names; `apply_inner` drops
                // only its own transaction directory when the plan is not
                // retained (`removable: false`). Anything else leaves a restore
                // point the natural post-state does not have.
                if let Some(receipt) = commit_receipt.as_ref() {
                    if receipt.action == "remove" {
                        // The removed package's own receipt is gone, so the
                        // snapshots to keep are read from what is installed now.
                        // An unreadable receipt set is never an empty keep set:
                        // skipping the prune loses scratch, deleting it loses a
                        // restore point.
                        match Installed::all(self.paths) {
                            Ok(installed_now) => {
                                prune_removed_backups(self.paths, &receipt.package, &installed_now)
                            }
                            Err(error) => out.push(format!(
                                "{txn}: committed, backups not pruned: {error:#}"
                            )),
                        }
                    } else if !Self::plan_removable(&dir) && !Self::plan_is_migration(&dir) {
                        if let Ok(txn_dir) = self.paths.backup_txn_dir(&receipt.package, &txn) {
                            let _ = fs::remove_dir_all(txn_dir);
                        }
                    }
                }
                // The receipt is the commit point; registry and layout are
                // derived. A crash between them must not leave them stale.
                republish_registry(self.paths)?;
                // A committed inverse removes the migration marker after its
                // commit record. A crash in between leaves the marker behind,
                // so the recovery finishes that step instead of leaving the
                // restored legacy install carrying the migration's marker.
                if commit_receipt
                    .as_ref()
                    .is_some_and(|receipt| receipt.action == "remove")
                {
                    if let Some(inverse) = Self::plan_inverse(&dir) {
                        crate::remove_migrated::remove_marker(self.paths, &inverse)?;
                    }
                }
                atomic_write(&dir.join("complete"), b"complete\n", 0o644, 0, 0, None)?;
                crate::guard::clear_pending(&dir);
                out.push(format!("{txn}: committed, registry republished"));
                continue;
            }
            // A crash between the pending marker and the journal create leaves
            // no journal at all; that is an empty journal, not a stuck state.
            let mut journal = OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("journal.jsonl"))?;
            let mut steps: Vec<JournalStep> = Vec::new();
            let journal_path = dir.join("journal.jsonl");
            if journal_path.exists() {
                let text = fs::read_to_string(&journal_path)
                    .with_context(|| format!("cannot read {}", journal_path.display()))?;
                for (number, line) in text.lines().enumerate() {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let step = serde_json::from_str::<JournalStep>(line).with_context(|| {
                        format!("malformed journal line {} in {}", number + 1, journal_path.display())
                    })?;
                    steps.push(step);
                }
            }
            for step in steps.iter().rev() {
                if step.status != "applied" && step.status != "intent" {
                    continue;
                }
                // A journal written before a reservation existed is not a
                // reason to write manager territory: recovery stops and keeps
                // its marker so the owner sees why.
                if util::is_reserved_manager_path(&step.destination) {
                    bail!(
                        "recovery refuses reserved manager path {}; repair the transaction by hand",
                        step.destination
                    );
                }
                let host = self.paths.host(&step.destination)?;
                reject_symlink_destination(&host)?;
                if let Some(backup) = &step.backup {
                    let backup = PathBuf::from(backup);
                    if !backup.exists() {
                        bail!(
                            "recovery backup for {} is missing; refusing to report a complete rollback",
                            step.destination
                        );
                    }
                    if let Some(expected) = &step.prior_sha {
                        if &sha256_file(&backup)? != expected {
                            bail!(
                                "recovery backup for {} does not match the journaled prior hash",
                                step.destination
                            );
                        }
                    }
                    let data = read_bytes(&backup)?;
                    let meta = fs::metadata(&backup)?;
                    atomic_write(
                        &host,
                        &data,
                        meta.mode() & 0o7777,
                        meta.uid(),
                        meta.gid(),
                        Some(&backup),
                    )?;
                } else if host.exists() {
                    fs::remove_file(&host)?;
                }
                Self::write_journal(
                    &mut journal,
                    &JournalStep {
                        seq: step.seq,
                        destination: step.destination.clone(),
                        backup: step.backup.clone(),
                        prior_sha: None,
                        installed_sha: None,
                        created: false,
                        status: "recovered-rollback".into(),
                    },
                )?;
            }
            self.remove_created_dirs(&dir);
            // Every journaled file is back where it started, so this
            // transaction's backups are dead scratch: the pre-state never had
            // them, and the forward removal path drops them after a commit.
            self.remove_transaction_backups(&txn);
            restore_state(self.paths, &dir.join("state-before"))?;
            // Restored grants are only real once the broker reloads them.
            crate::micom::reload_broker();
            publish_registry(self.paths)?;
            let services_path = dir.join("services.json");
            if services_path.exists() {
                let text = fs::read_to_string(&services_path)
                    .with_context(|| format!("cannot read {}", services_path.display()))?;
                let states = serde_json::from_str::<Vec<ServicePriorState>>(&text)
                    .with_context(|| format!("malformed {}", services_path.display()))?;
                // A crashed inverse may have started the legacy unit. Its files
                // are back to the pre-removal state, so the unit has to be
                // retired again before the captured state of this transaction's
                // own units is restored. A shared unit name is one unit, and the
                // captured state wins there.
                if let Some(unit) = Self::plan_inverse_unit(&dir) {
                    if !states.iter().any(|state| state.unit == unit) {
                        self.retire_services(&[ServicePriorState {
                            unit,
                            enabled: Some(false),
                            active: Some(false),
                        }])?;
                    }
                }
                self.restore_services(&states)?;
            }
            // After service restore: an `enable` may recreate a link, and the
            // journaled pre-state is authoritative.
            self.restore_unit_links(&dir)?;
            crate::guard::clear_pending(&dir);
            atomic_write(&dir.join("rolled-back"), b"rolled-back\n", 0o644, 0, 0, None)?;
            out.push(format!("{txn}: rolled back"));
        }
        Ok(out)
    }

    /// The ordered inverse of A2 `migrate` (docs/25 §4.2): remove a package a
    /// migration installed and put the legacy install back in one journaled
    /// plan.
    ///
    /// The order is the contract, and it is asserted rather than inherited from
    /// `apply_inner`:
    ///
    /// 1. stop the new unit(s) and verify inactive, declared port closed,
    ///    declared process gone,
    /// 2. disable them and verify disabled,
    /// 3. remove the package files (owner data and the shared unit file stay),
    /// 4. write the previous unit back from the migration snapshot,
    /// 5. `daemon-reload`,
    /// 6. write the patched host QML and the legacy QML/daemon/helpers back,
    /// 7. revoke the migrated package's grant and issue the restored receipt's
    ///    grant — grants before any service start, as on the generic removal
    ///    path — then enable and start the legacy unit only once its bytes are
    ///    back, and replay the captured state of every other unit the
    ///    replacement retired,
    /// 8. restore the receipt the migration replaced, remove the marker,
    ///    publish registry and layout.
    ///
    /// A failure before the commit inverts every journaled mutation, so the
    /// migrated receipt, the migration snapshot and the marker all stay and the
    /// removal can be retried.
    pub fn remove_migrated(&self, plan: &Plan, consent: &Consent) -> Result<Receipt> {
        let inverse = crate::remove_migrated::facts(plan)?.clone();
        let owned_guard;
        let guard: &crate::guard::MutationGuard<'_> = match self.guard {
            Some(guard) => guard,
            None => {
                owned_guard = crate::guard::MutationGuard::acquire(self.paths, "remove-migrated")?;
                &owned_guard
            }
        };
        self.remove_migrated_inner(plan, &inverse, consent, guard)
    }

    fn remove_migrated_inner(
        &self,
        plan: &Plan,
        inverse: &crate::remove_migrated::PlanRemoveMigrated,
        consent: &Consent,
        guard: &crate::guard::MutationGuard<'_>,
    ) -> Result<Receipt> {
        // Reserved manager paths are refused before the first effect, exactly
        // as on every other mutation.
        reject_reserved_manager_plan(plan)?;
        self.paths.ensure_dirs()?;
        self.check_space(plan)?;
        let _guard = guard;
        // The Park gate is server-side and read under the mutation lock.
        crate::vehicle::check_park(self.paths).map_err(anyhow::Error::new)?;
        // Consent, plan content and the target live state are revalidated under
        // the lock: a rewritten snapshot, host file, service state or registry
        // is a stale plan and writes nothing.
        plan.validate_consent(consent, self.paths)?;
        // Every receipt the migration replaced, the legacy one first, re-read
        // under the lock and checked against the digests the plan carries.
        let restored = crate::remove_migrated::restored_receipts(self.paths, inverse)?;
        let legacy = restored
            .first()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("the inverse plan restores no receipt"))?;
        let mut changed: Vec<String> = Vec::new();

        let txn = new_transaction_id(&plan.id);
        let txn_dir = self.paths.transactions().join(&txn);
        fs::create_dir_all(&txn_dir)?;
        let plan_json = serde_json::to_vec_pretty(&plan.view())?;
        atomic_write(&txn_dir.join("plan.json"), &plan_json, 0o644, 0, 0, None)?;
        // Only the units this removal stops are captured: the legacy unit's
        // captured state comes from the migration snapshot, not from the device
        // the migration already changed.
        let units: Vec<String> = plan.services.iter().map(|spec| spec.unit.clone()).collect();
        let service_prior = self.capture_units(&units)?;
        atomic_write(
            &txn_dir.join("services.json"),
            &serde_json::to_vec_pretty(&service_prior)?,
            0o600,
            0,
            0,
            None,
        )?;
        snapshot_state(self.paths, &txn_dir.join("state-before"))?;
        crate::guard::mark_pending(self.paths, &txn_dir, &txn, &plan.plan_sha256)?;
        if let Err(error) = crate::audit::record_intent(
            self.paths,
            &txn,
            "remove",
            &plan.id,
            &format!(
                "version={} plan={} inverse-of={}",
                plan.version, plan.plan_id, inverse.legacy_id
            ),
        ) {
            crate::guard::clear_pending(&txn_dir);
            let _ = fs::remove_dir_all(&txn_dir);
            return Err(error);
        }
        let mut journal = OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(txn_dir.join("journal.jsonl"))?;
        let mount = remount_root_rw(&self.paths.fs_root)?;
        let mut applied: Vec<(Mutation, Option<PathBuf>)> = Vec::new();
        let mut seq = 0u64;
        let mut created_dirs: Vec<String> = Vec::new();
        for mutation in &plan.mutations {
            let host = self.paths.host(&mutation.destination)?;
            record_missing_parents(self.paths, &host, &mut created_dirs);
        }
        Self::persist_created_dirs(&txn_dir, &mut created_dirs)?;
        let mut legacy_restored = false;
        let mut restored_services: Vec<ServicePriorState> = Vec::new();
        let result = (|| -> Result<()> {
            // 1 + 2: the new writer goes first, and the state is verified
            // rather than assumed.
            self.stop_new_units(plan, inverse)?;
            // 3 + 4 + 5 + 6: the mutations in plan order, with the reload
            // between the unit restore and the legacy files.
            let mut reloaded = false;
            for mutation in &plan.mutations {
                if !reloaded
                    && mutation
                        .description
                        .starts_with(crate::remove_migrated::STEP_RESTORE_FILE)
                {
                    self.daemon_reload()?;
                    reloaded = true;
                }
                self.apply_ordered_mutation(
                    &mut journal,
                    &plan.id,
                    &txn,
                    &mut seq,
                    mutation,
                    &mut applied,
                    &mut changed,
                )?;
            }
            if !reloaded {
                self.daemon_reload()?;
            }
            // 7a: grants and tokens first, the order the generic removal path
            // uses. The new unit is already stopped, so the migrated package's
            // grant is revoked here and every restored receipt's grant issued
            // before any of their services is enabled or started: a restored
            // service must never start before the grant it runs under exists.
            // Only a receipt that records MICOM operations needs one, so a
            // restored adoption — which never has any — leaves the broker alone.
            if crate::micom::revoke(self.paths, &plan.id)? {
                crate::micom::reload_broker();
            }
            for receipt in &restored {
                if receipt.micom.is_empty() {
                    continue;
                }
                let requests = [crate::manifest::MicomRequest {
                    binary: String::new(),
                    operations: receipt.micom.clone(),
                    reason: "restore replaced package".into(),
                }];
                if crate::micom::issue(self.paths, &receipt.id, &requests)?.changed {
                    crate::micom::reload_broker();
                }
            }
            // 7b: the legacy unit is enabled and started here, after its bytes,
            // the legacy files, its grant, and its captured links and labels
            // are back, never before.
            legacy_restored = !inverse.service.is_empty();
            crate::adopt::restore_after_remove(self.paths, &legacy)?;
            self.restore_unit_state(&inverse.service, inverse.service_active, inverse.service_enabled)?;
            // The rest of the replacement's captured service state, recorded as
            // each unit goes back so a failure in a later one still retires the
            // earlier ones on rollback.
            self.restore_services_tracked(&inverse.service_states, &mut restored_services)?;
            // 8: the receipts, then the marker, then the published state. A
            // failure in any of these is still before the transaction's commit
            // record, so the rollback puts the migrated state back and the
            // receipts, snapshot and marker all stay.
            // The restored legacy receipt is written back — the plan refused a
            // receipt that merged another replaced package, so this is the one
            // install the inverse restores — and only then is the migrated
            // receipt deleted. The legacy receipt can carry the migrated
            // package's own id (a retained adoption), in which case the write
            // above is the removal of the migrated record.
            for receipt in &restored {
                receipt.save(self.paths)?;
            }
            if !restored.iter().any(|receipt| receipt.id == plan.id) {
                Installed::remove_file(self.paths, &plan.id)?;
            }
            Ok(())
        })();

        let soft_warnings: Vec<String> = plan
            .warnings
            .iter()
            .filter(|warning| !warning.accept_required)
            .map(|warning| warning.id.clone())
            .collect();
        if let Err(error) = result {
            let rollback_result = self.rollback(&txn_dir, &mut journal, &applied);
            let retire_result = if legacy_restored {
                self.retire_services(&[ServicePriorState {
                    unit: inverse.service.clone(),
                    enabled: Some(false),
                    active: Some(false),
                }])
            } else {
                Ok(())
            };
            // A restored unit of a replaced package is retired again first:
            // the state the migration left it in is stopped and disabled, and
            // its bytes are the pre-removal ones.
            let retire_restored_result = self.retire_services(&restored_services);
            let deactivate_result = self.deactivate_services(plan);
            let restore_result = self.restore_services(&service_prior);
            self.remove_created_dirs(&txn_dir);
            let state_result = restore_state(self.paths, &txn_dir.join("state-before"));
            let registry_result = publish_registry(self.paths);
            let mount_result = mount.restore();
            let mut note = format!("rolled back: {error}");
            for (label, failed) in [
                ("rollback incomplete", rollback_result.as_ref().err()),
                ("legacy service retire incomplete", retire_result.as_ref().err()),
                ("replaced service retire incomplete", retire_restored_result.as_ref().err()),
                ("service deactivate incomplete", deactivate_result.as_ref().err()),
                ("service restore incomplete", restore_result.as_ref().err()),
                ("state restore incomplete", state_result.as_ref().err()),
                ("registry republish incomplete", registry_result.as_ref().err()),
                ("root remount restore incomplete", mount_result.as_ref().err()),
            ] {
                if let Some(failed) = failed {
                    note.push_str(&format!("; {label}: {failed:#}"));
                }
            }
            let complete = rollback_result.is_ok()
                && retire_result.is_ok()
                && retire_restored_result.is_ok()
                && deactivate_result.is_ok()
                && restore_result.is_ok()
                && state_result.is_ok()
                && registry_result.is_ok()
                && mount_result.is_ok();
            let mut receipt = Receipt {
                status: "failed".into(),
                package: plan.id.clone(),
                version: plan.version.clone(),
                transaction: txn.clone(),
                action: "remove".into(),
                changed: Vec::new(),
                unchanged: Vec::new(),
                rolled_back: applied
                    .iter()
                    .map(|(mutation, _)| mutation.destination.clone())
                    .collect(),
                operations: plan.operations.clone(),
                requires_reboot: plan.requires_reboot,
                plan_id: plan.plan_id.clone(),
                consent_fp: plan.consent_fp.clone(),
                trust: plan.trust_decision.clone(),
                accepted_warnings: consent.accepted_warnings.clone(),
                accepted_warning_ids: consent.accepted_warning_ids.clone(),
                soft_warnings: soft_warnings.clone(),
                note,
                audit: crate::audit::OK.to_string(),
                source: plan.source.clone(),
                finished_at: util::now_epoch(),
            };
            if !crate::audit::record_outcome(
                self.paths,
                &txn,
                "remove",
                &receipt.package,
                if complete {
                    crate::audit::ROLLED_BACK
                } else {
                    crate::audit::FAILED
                },
                &receipt.note,
            ) {
                receipt.audit = crate::audit::DEGRADED.to_string();
            }
            let _ = receipt.save(self.paths);
            if !complete {
                // Keep the pending marker: startup recovery retries the
                // rollback before any other mutation.
                return Err(anyhow::anyhow!(
                    "{error:#}; rollback incomplete, do not claim success"
                ));
            }
            atomic_write(
                &txn_dir.join("rolled-back"),
                b"rolled-back\n",
                0o644,
                0,
                0,
                None,
            )?;
            crate::guard::clear_pending(&txn_dir);
            return Err(error);
        }
        mount.restore()?;
        let mut receipt = Receipt {
            status: "ok".into(),
            package: plan.id.clone(),
            version: plan.version.clone(),
            transaction: txn.clone(),
            action: "remove".into(),
            changed: changed.clone(),
            unchanged: Vec::new(),
            rolled_back: Vec::new(),
            operations: plan.operations.clone(),
            requires_reboot: plan.requires_reboot,
            plan_id: plan.plan_id.clone(),
            consent_fp: plan.consent_fp.clone(),
            trust: plan.trust_decision.clone(),
            accepted_warnings: consent.accepted_warnings.clone(),
            accepted_warning_ids: consent.accepted_warning_ids.clone(),
            soft_warnings,
            note: format!(
                "inverse of the migration of legacy install {}; receipt {} restored",
                inverse.legacy_id, legacy.id
            ),
            audit: crate::audit::OK.to_string(),
            source: plan.source.clone(),
            finished_at: util::now_epoch(),
        };
        // The restored receipt is live and the migrated one is gone; the
        // marker is removed. The registry and layout are derived state, so a
        // failure here is a soft warning, never a rollback of restored bytes.
        match self.paths.bump_registry_rev().and_then(|revision| {
            crate::registry::publish(self.paths, revision)?;
            crate::layout::publish(self.paths, revision)
        }) {
            Ok(()) => {}
            Err(error) => receipt
                .soft_warnings
                .push(format!("removed, activation pending: {error:#}")),
        }
        if plan.system_steps.iter().any(|step| {
            step == crate::remove_migrated::STEP_HOME_UI_REFRESH
        }) {
            // The patched host QML is back; the running HomeScreen only picks
            // it up after its QML cache is dropped. A missing helper is a Soft
            // warning, never a success claim and never a rollback.
            if let Some(warning) = crate::homeui::refresh(self.paths).soft_warning() {
                receipt.soft_warnings.push(warning);
            }
        }
        crate::failpoint::crash_at("pre-receipt");
        receipt.save(self.paths)?;
        crate::failpoint::crash_at("post-receipt");
        // The marker goes only once the receipt is durable: until then a
        // failure or a crash keeps the migrated receipt and its marker
        // together, and recovery either rolls the transaction back (marker
        // still there) or finishes the committed removal by removing it. A
        // failed unlink is a Soft warning, never a rollback of restored bytes.
        if let Err(error) = crate::remove_migrated::remove_marker(self.paths, inverse) {
            receipt
                .soft_warnings
                .push(format!("the migration marker was not removed: {error:#}"));
            receipt.save(self.paths)?;
        }
        atomic_write(&txn_dir.join("complete"), b"complete\n", 0o644, 0, 0, None)?;
        crate::guard::clear_pending(&txn_dir);
        self.record_commit_outcome(
            &mut receipt,
            &txn,
            "remove",
            crate::audit::REMOVED,
        );
        // The removed package's own transaction directories go; the snapshot
        // the restored receipt names stays, because a later removal restores
        // bytes from it. A receipt set that cannot be read is never treated as
        // empty: an empty keep set would delete a snapshot a live receipt still
        // names, so the prune is skipped instead and the receipt says so.
        match Installed::all(self.paths) {
            Ok(installed_now) => prune_removed_backups(self.paths, &plan.id, &installed_now),
            Err(error) => receipt.soft_warnings.push(format!(
                "transaction backups were not pruned: {error:#}"
            )),
        }
        Ok(receipt)
    }

    /// Steps 1 and 2: stop the units the receipt lists, verify the state
    /// (inactive, declared port closed, declared process gone), then disable
    /// them and verify that too.
    fn stop_new_units(
        &self,
        plan: &Plan,
        inverse: &crate::remove_migrated::PlanRemoveMigrated,
    ) -> Result<()> {
        if self.no_systemd {
            return Ok(());
        }
        for spec in &plan.services {
            if util::is_reserved_unit(&spec.unit) {
                bail!(
                    "{} is a reserved manager unit; refusing to stop it",
                    spec.unit
                );
            }
            self.systemctl(&["stop", &spec.unit])?;
        }
        crate::remove_migrated::verify_stopped(plan, inverse)?;
        for spec in &plan.services {
            if spec.enable {
                self.systemctl(&["disable", &spec.unit])?;
                if self.systemctl_bool(
                    &["is-enabled", "--quiet", &spec.unit],
                    Instant::now() + self.remove_confirm,
                )? {
                    bail!("service {} is still enabled after disable", spec.unit);
                }
            }
        }
        Ok(())
    }

    fn daemon_reload(&self) -> Result<()> {
        if self.no_systemd {
            return Ok(());
        }
        self.systemctl(&["daemon-reload"])
    }

    /// Step 7: put the captured active/enabled state of the legacy unit back,
    /// in both directions, and verify it. An unknown captured enablement is
    /// left alone, never replayed as a disable.
    fn restore_unit_state(&self, unit: &str, active: bool, enabled: Option<bool>) -> Result<()> {
        if unit.is_empty() || self.no_systemd {
            return Ok(());
        }
        if let Some(want) = enabled {
            if self.systemctl_bool(
                &["is-enabled", "--quiet", unit],
                Instant::now() + self.remove_confirm,
            )? != want {
                self.systemctl(&[if want { "enable" } else { "disable" }, unit])?;
                if self.systemctl_bool(
                    &["is-enabled", "--quiet", unit],
                    Instant::now() + self.remove_confirm,
                )? != want {
                    bail!("legacy service {unit} did not return to enabled={want} after restore");
                }
            }
        }
        if self.systemctl_bool(
            &["is-active", "--quiet", unit],
            Instant::now() + self.remove_confirm,
        )? != active {
            self.systemctl(&[if active { "start" } else { "stop" }, unit])?;
            if self.systemctl_bool(
                &["is-active", "--quiet", unit],
                Instant::now() + self.remove_confirm,
            )? != active {
                bail!("legacy service {unit} did not return to active={active} after restore");
            }
        }
        Ok(())
    }

    /// One ordered mutation: back up, journal the intent, write, journal the
    /// result. A mutation whose target already holds the planned bytes is
    /// journaled as `already-present` and not written, so a retry after a
    /// partial rollback lands on the same state.
    #[allow(clippy::too_many_arguments)]
    fn apply_ordered_mutation(
        &self,
        journal: &mut File,
        id: &str,
        txn: &str,
        seq: &mut u64,
        mutation: &Mutation,
        applied: &mut Vec<(Mutation, Option<PathBuf>)>,
        changed: &mut Vec<String>,
    ) -> Result<()> {
        let host = self.paths.host(&mutation.destination)?;
        reject_symlink_destination(&host)?;
        let exists = host.exists();
        let prior_sha = if exists {
            Some(sha256_file(&host)?)
        } else {
            None
        };
        if let Some(current) = &prior_sha {
            if let Some(result) = &mutation.result_sha256 {
                if current == result {
                    // The bytes are already the planned ones, but the metadata
                    // may not be: a file left by an earlier partial restore can
                    // have the right content with the wrong mode, owner or
                    // SMACK label. A snapshot restore therefore applies its
                    // recorded metadata here too — or fails, because the plan
                    // promised the owner those bytes *and* that metadata.
                    if let Some(source) = mutation.xattr_source.as_deref() {
                        // Applying metadata is a change like any other, so it
                        // gets the same rollback record as a write: a backup of
                        // the file as it stands now, which carries the mode,
                        // owner and labels a later failure has to put back, and
                        // a journal step `recovery` can invert. Without it the
                        // rollback would restore the bytes and leave metadata
                        // the transaction never promised to keep.
                        let backup =
                            backup_path(self.paths, id, txn, *seq as usize, &mutation.destination)?;
                        copy_file_with_metadata(&host, &backup)?;
                        File::open(&backup)?.sync_all()?;
                        util::fsync_dir(backup.parent().unwrap_or(&backup))?;
                        *seq += 1;
                        Self::write_journal(
                            journal,
                            &JournalStep {
                                seq: *seq,
                                destination: mutation.destination.clone(),
                                backup: Some(backup.to_string_lossy().to_string()),
                                prior_sha: Some(current.clone()),
                                installed_sha: Some(current.clone()),
                                created: false,
                                status: "applied".into(),
                            },
                        )?;
                        applied.push((mutation.clone(), Some(backup)));
                        util::apply_file_metadata(
                            &host,
                            mutation.mode,
                            mutation.uid,
                            mutation.gid,
                        )?;
                        // The snapshot copy is the recorded label state. Clear
                        // a live label it does not carry before copying, so a
                        // package label cannot survive a restore.
                        util::clear_smack_xattrs(&host).with_context(|| {
                            format!(
                                "cannot clear the live SMACK labels of {}",
                                mutation.destination
                            )
                        })?;
                        util::copy_smack_xattrs_strict(source, &host).with_context(|| {
                            format!(
                                "cannot restore the SMACK labels of {} from {}",
                                mutation.destination,
                                source.display()
                            )
                        })?;
                    } else {
                        *seq += 1;
                        Self::write_journal(
                            journal,
                            &JournalStep {
                                seq: *seq,
                                destination: mutation.destination.clone(),
                                backup: None,
                                prior_sha: None,
                                installed_sha: Some(current.clone()),
                                created: false,
                                status: "already-present".into(),
                            },
                        )?;
                    }
                    return Ok(());
                }
            }
            match &mutation.expected {
                Expected::Absent => bail!("{} appeared while removing", mutation.destination),
                Expected::Sha256 { value } if value == current => {}
                Expected::Sha256 { value } => bail!(
                    "{} changed during the transaction (want {}, got {})",
                    mutation.destination,
                    value,
                    current
                ),
            }
        } else if matches!(mutation.expected, Expected::Sha256 { .. }) {
            bail!("{} disappeared during the transaction", mutation.destination);
        }
        let backup = if exists {
            let path = backup_path(self.paths, id, txn, *seq as usize, &mutation.destination)?;
            copy_file_with_metadata(&host, &path)?;
            File::open(&path)?.sync_all()?;
            util::fsync_dir(path.parent().unwrap_or(&path))?;
            Some(path)
        } else {
            None
        };
        *seq += 1;
        Self::write_journal(
            journal,
            &JournalStep {
                seq: *seq,
                destination: mutation.destination.clone(),
                backup: backup.as_ref().map(|p| p.to_string_lossy().to_string()),
                prior_sha: prior_sha.clone(),
                installed_sha: mutation.result_sha256.clone(),
                created: !exists,
                status: "intent".into(),
            },
        )?;
        applied.push((mutation.clone(), backup.clone()));
        if mutation.remove {
            fs::remove_file(&host)
                .with_context(|| format!("cannot remove {}", host.display()))?;
            util::fsync_dir(host.parent().unwrap_or(&host))?;
        } else {
            let contents = mutation
                .contents
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("write mutation has no contents"))?;
            // A named label source wins over the live bytes: a restored
            // snapshot entry carries the labels the legacy install had, and the
            // live file holds the package's.
            let preserve_from = match mutation.xattr_source.as_deref() {
                Some(source) => Some(source),
                None if mutation.preserve_xattrs => backup.as_deref(),
                None => None,
            };
            atomic_write(
                &host,
                contents,
                mutation.mode,
                mutation.uid,
                mutation.gid,
                preserve_from,
            )?;
        }
        if let Some(result) = &mutation.result_sha256 {
            let got = sha256_file(&host)?;
            if &got != result {
                bail!(
                    "{} did not verify after write (want {}, got {})",
                    mutation.destination,
                    result,
                    got
                );
            }
        } else if host.exists() {
            bail!("{} still exists after remove", mutation.destination);
        }
        changed.push(mutation.destination.clone());
        Self::write_journal(
            journal,
            &JournalStep {
                seq: *seq,
                destination: mutation.destination.clone(),
                backup: backup.as_ref().map(|p| p.to_string_lossy().to_string()),
                prior_sha,
                installed_sha: mutation.result_sha256.clone(),
                created: !exists,
                status: "applied".into(),
            },
        )?;
        Ok(())
    }

    /// The dispatch target for a migrated receipt on the no-consent entry
    /// point ([`Engine::remove`]).
    ///
    /// Building the plan proves the retained receipt and every byte of the
    /// snapshot are intact and names the exact codes the owner must accept. The
    /// engine has no owner consent on this path, so it stops here instead of
    /// running the inverse unapproved: nothing is written and the receipt, the
    /// snapshot and the marker all stay.
    fn remove_migrated_unconsented(&self, installed: &Installed) -> Result<Receipt> {
        let record = installed
            .migration
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("{} records no migration", installed.id))?;
        let context = format!(
            "{} was installed by `migrate` of legacy install {}, so removal runs the ordered \
             inverse (`remove_migrated`) under the owner's consent",
            installed.id, record.legacy_id
        );
        let gates = Gates::embedded()?;
        let request = crate::remove_migrated::RemoveRequest {
            package: installed.id.clone(),
            allow_unsigned: false,
            approve: true,
        };
        // The codes the inverse can ask for are a public contract, so a caller
        // that cannot even build the plan (an unsigned receipt needs
        // --allow-unsigned first) still learns what it will have to accept.
        let inverse_codes: Vec<&str> = crate::warnings::STABLE_CODES
            .iter()
            .copied()
            .filter(|code| code.starts_with("remove."))
            .collect();
        let plan = crate::remove_migrated::plan(self.paths, &gates, &request).map_err(|error| {
            anyhow::anyhow!(
                "{error:#}; {context} (--accept-warning for each of [{}]); nothing was written",
                inverse_codes.join(", ")
            )
        })?;
        let codes = crate::warnings::acceptance_values(&plan.warnings);
        bail!(
            "{context}. Re-run with --approve --consent-fp {} --confirm-h1 and --accept-warning for \
             each of [{}]{}. Nothing was written: the package, its receipt, the snapshot at {} and \
             the marker are unchanged",
            plan.consent_fp,
            codes.join(", "),
            if installed.trust == "unsigned" {
                ", plus --allow-unsigned (its recorded trust decision is `unsigned`)"
            } else {
                ""
            },
            record.snapshot
        );
    }

    pub fn remove(&self, id: &str) -> Result<Receipt> {
        // The guard comes first: a pending transaction or an unfinished
        // recovery refuses the removal before any state is read, and the one
        // guard is passed down to the apply it performs.
        let owned_guard;
        let guard: &crate::guard::MutationGuard<'_> = match self.guard {
            Some(guard) => guard,
            None => {
                owned_guard = crate::guard::MutationGuard::acquire(self.paths, "remove")?;
                &owned_guard
            }
        };
        let installed = Installed::load(self.paths, id)?
            .ok_or_else(|| anyhow::anyhow!("package {id} is not installed"))?;
        if installed.protected || !installed.removable {
            bail!(
                "{} is a protected platform package; removal is not supported",
                id
            );
        }
        // A receipt that carries `migration` is dispatched to the ordered
        // inverse, never to this generic path: the generic path restores
        // services from `replaced_service_states`, so it would start the legacy
        // unit before the legacy daemon file is back — the migration deleted
        // it — fail the start and roll the removal back (docs/25 §4.1–4.2).
        if installed.migration.is_some() {
            return self.remove_migrated_unconsented(&installed);
        }
        if !installed.legacy_id.is_empty() {
            let snapshot = installed
                .adoption_backup
                .as_deref()
                .filter(|path| Path::new(path).is_dir())
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "adoption snapshot for {} is missing; refusing to remove an adopted receipt",
                        installed.id
                    )
                })?;
            for file in &installed.files {
                let backup = file.backup.as_deref().ok_or_else(|| {
                    anyhow::anyhow!(
                        "adoption backup for {} is missing; refusing to remove",
                        file.destination
                    )
                })?;
                if !Path::new(backup).starts_with(snapshot) {
                    bail!(
                        "adoption backup for {} is outside the snapshot; refusing to remove",
                        file.destination
                    );
                }
            }
        }
        ensure_no_installed_dependents(self.paths, &installed)?;
        self.paths.ensure_dirs()?;
        // Park before any stop side effect: `apply_inner` checks again under
        // the same guard, but a driving refusal must not leave a file-only
        // unit stopped.
        crate::vehicle::check_park(self.paths).map_err(anyhow::Error::new)?;
        // The removal unit set is the receipt's declared services plus every
        // exact unit file it installed. Adopted receipts have no `/service`
        // surface and keep their existing legacy-service restore path.
        let units = crate::service::removal_units(&installed);
        let mut mutations = Vec::new();
        for file in &installed.files {
            let host = self.paths.host(&file.destination)?;
            if !host.exists() {
                if let Some(backup) = &file.backup {
                    let backup = PathBuf::from(backup);
                    if !backup.exists() {
                        bail!(
                            "backup for missing {} is missing; refusing to remove",
                            file.destination
                        );
                    }
                    if !installed.legacy_id.is_empty()
                        && sha256_file(&backup)? != file.sha256
                    {
                        bail!(
                            "adoption snapshot for missing {} was modified; refusing to remove",
                            file.destination
                        );
                    }
                    let data = read_bytes(&backup)?;
                    let meta = fs::metadata(&backup)?;
                    mutations.push(Mutation {
                        destination: file.destination.clone(),
                        expected: Expected::Absent,
                        result_sha256: Some(sha256_bytes(&data)),
                        contents: Some(data),
                        mode: meta.mode() & 0o7777,
                        uid: meta.uid(),
                        gid: meta.gid(),
                        preserve_xattrs: true,
                        xattr_source: None,
                        description: "restore replaced file".into(),
                        remove: false,
                    });
                    continue;
                }
                bail!("{} is missing; refusing to remove", file.destination);
            }
            let current = sha256_file(&host)?;
            if current != file.sha256 {
                bail!(
                    "{} has drifted (want {}, got {}); refusing to remove",
                    file.destination,
                    file.sha256,
                    current
                );
            }
            if let Some(backup) = &file.backup {
                let backup = PathBuf::from(backup);
                if !backup.exists() {
                    bail!("backup for {} is missing; refusing to remove", file.destination);
                }
                if !installed.legacy_id.is_empty()
                    && sha256_file(&backup)? != file.sha256
                {
                    bail!(
                        "adoption snapshot for {} was modified; refusing to remove",
                        file.destination
                    );
                }
                let data = read_bytes(&backup)?;
                let meta = fs::metadata(&backup)?;
                mutations.push(Mutation {
                    destination: file.destination.clone(),
                    expected: Expected::Sha256 { value: current },
                    result_sha256: Some(sha256_bytes(&data)),
                    contents: Some(data),
                    mode: meta.mode() & 0o7777,
                    uid: meta.uid(),
                    gid: meta.gid(),
                    preserve_xattrs: true,
                    xattr_source: None,
                    description: "restore original".into(),
                    remove: false,
                });
            } else {
                mutations.push(Mutation {
                    destination: file.destination.clone(),
                    expected: Expected::Sha256 { value: current },
                    result_sha256: None,
                    contents: None,
                    mode: 0,
                    uid: 0,
                    gid: 0,
                    preserve_xattrs: false,
                    xattr_source: None,
                    description: "remove package-created file".into(),
                    remove: true,
                });
            }
        }
        let mut plan = Plan {
            id: installed.id.clone(),
            version: installed.version.clone(),
            display_name: installed.display_name.clone(),
            manifest_sha256: installed.manifest_sha256.clone(),
            protected: false,
            removable: true,
            requires_reboot: installed.requires_reboot,
            provenance: "remove".into(),
            mutations,
            directories: Vec::new(),
            services: units
                .iter()
                .map(|unit| ServiceSpec {
                    unit: unit.clone(),
                    enable: false,
                    start: None,
                    runtime_control: false,
                    listen: Vec::new(),
                })
                .collect(),
            operations: Vec::new(),
            notes: Vec::new(),
            micom: Vec::new(),
            schema: 1,
            lineage: installed.lineage.clone(),
            scope: installed.scope.clone(),
            provides: Vec::new(),
            requires: Vec::new(),
            conflicts: Vec::new(),
            replaces: Vec::new(),
            replace_specs: Vec::new(),
            retire_services: Vec::new(),
            tiles: Vec::new(),
            contributions: Vec::new(),
            limits: Gates::embedded()
                .map(|gates| gates.limits)
                .unwrap_or(Limits {
                    max_payload_file_bytes: 32 * 1024 * 1024,
                    max_total_backup_bytes: 32 * 1024 * 1024,
                    free_space_margin_bytes: 0,
                }),
            system_steps: Vec::new(),
            warnings: Vec::new(),
            firmware: String::new(),
            bundle_sha256: installed.manifest_sha256.clone(),
            // A removal reports the removed package's own trust decision, so
            // the receipt never upgrades an unsigned install to a
            // manager-owned one. An old receipt's `unknown` stays unknown.
            trust_decision: if installed.trust.is_empty() {
                crate::state::TRUST_UNKNOWN.into()
            } else {
                installed.trust.clone()
            },
            source: installed.source.clone(),
            registry_rev: 0,
            live_state: String::new(),
            plan_sha256: String::new(),
            plan_id: String::new(),
            consent_fp: String::new(),
            migration: None,
            remove_migration: None,
        };
        let _ = seal_plan(&mut plan, self.paths);
        // Probe/stop before any file or receipt is deleted, after every plan
        // and drift check has passed. The snapshot is the state before this
        // pre-flight stopped file-only units, so rollback/recovery restores it.
        let service_prior = self
            .confirm_removal_units(&units, &installed.services)
            .map_err(map_removal_systemd)?;
        let receipt = match self.apply_inner(
            &plan,
            None,
            &[],
            &[],
            Some(guard),
            Some(service_prior.clone()),
        ) {
            Ok(receipt) => receipt,
            Err(error) => {
                // `apply_inner` restores services from its own rollback path;
                // an early refusal before that path must not leave the
                // pre-flight stop in place either.
                if let Err(restore_error) = self.restore_services(&service_prior) {
                    eprintln!(
                        "warning: could not restore removal units after failed remove: {restore_error:#}"
                    );
                }
                return Err(map_removal_systemd(error));
            }
        };
        if id == "wifi" {
            let marker = self.paths.host(WIFI_MARKER)?;
            if marker.exists() {
                let ours = fs::read_to_string(&marker)
                    .map(|text| text.lines().any(|line| line == "package=wifi"))
                    .unwrap_or(false);
                if ours {
                    fs::remove_file(&marker)
                        .with_context(|| format!("cannot remove {}", marker.display()))?;
                    util::fsync_dir(marker.parent().unwrap_or(&marker))?;
                }
            }
        }
        // The captured legacy service state, owner links and SMACK labels are
        // restored inside `apply_inner`, under the remove transaction and
        // before the installed record is dropped. A failure there rolls the
        // transaction back; a crash can leave the receipt for a retry, never a
        // dropped receipt with the legacy state lost.
        // A removal restores the receipts it replaced. One of them can carry
        // this package's own id — a migration replaces the adopted `battery`
        // receipt and keeps it — so the live file is the restored record, not
        // a leftover to delete.
        if !installed
            .replaced_receipts
            .iter()
            .any(|replaced| replaced.id == id)
        {
            Installed::remove_file(self.paths, id)?;
            // The receipt is the successful-removal commit; only now does the
            // last service observation stop describing an installed package.
            let _ = crate::service::remove_state(self.paths, id);
        }
        // The removed package's own transaction directories go; a snapshot a
        // restored receipt still names stays. A migration keeps its snapshot
        // under the removed package's backup tree, and a retained adoption
        // keeps the one `adopt` wrote there, so a blanket delete would leave
        // the restored receipt pointing at deleted paths.
        prune_removed_backups(self.paths, id, &installed.replaced_receipts);
        Ok(receipt)
    }

    /// Move one contribution descriptor from the package that currently owns
    /// it to another installed package, in one transaction over both receipts.
    ///
    /// `expected_generation` is a compare-and-swap on the committed registry
    /// generation: a lower value is `stale-generation`, a higher one is
    /// `future-generation`, and both abort before any write. The source
    /// `(host, id)` is resolved from the committed registry, never from a
    /// caller-supplied package, so a transfer cannot invent ownership. The
    /// source keeps a tombstone in the new generation.
    pub fn transfer(
        &self,
        host: &str,
        id: &str,
        to: &str,
        expected_generation: u64,
    ) -> Result<Receipt> {
        if !crate::registry::HOSTS.iter().any(|(name, _)| *name == host) {
            bail!("unknown contribution host {host}");
        }
        if id.is_empty() {
            bail!("a contribution id is required");
        }
        if !Paths::id_is_safe(to) {
            bail!("invalid package id: {to}");
        }
        // The guard comes first, as on every other mutating surface.
        let owned_guard;
        let _guard: &crate::guard::MutationGuard<'_> = match self.guard {
            Some(guard) => guard,
            None => {
                owned_guard = crate::guard::MutationGuard::acquire(self.paths, "transfer")?;
                &owned_guard
            }
        };
        crate::vehicle::check_park(self.paths).map_err(anyhow::Error::new)?;
        // The two counters are bound separately and never compared to each
        // other: this is the registry generation only.
        let generation = self.paths.registry_rev()?;
        if expected_generation < generation {
            bail!(
                "stale-generation: transfer was planned against registry generation {expected_generation}, committed is {generation}"
            );
        }
        if expected_generation > generation {
            bail!(
                "future-generation: transfer names registry generation {expected_generation}, committed is {generation}"
            );
        }

        let installed = Installed::all(self.paths)?;
        let source = crate::registry::live_entries(self.paths)?
            .into_iter()
            .find(|entry| entry.host == host && entry.id == id)
            .map(|entry| entry.owner.package)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "{host} contribution {id} is not registered to an installed package"
                )
            })?;
        if source == to {
            bail!("{host} contribution {id} is already registered to {to}");
        }
        let mut target = installed
            .iter()
            .find(|receipt| receipt.id == to)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("target package {to} is not installed"))?;
        let mut owner = installed
            .iter()
            .find(|receipt| receipt.id == source)
            .cloned()
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "the registry names {source} as the owner of {host} {id}, but {source} is not installed"
                )
            })?;
        if declares_contribution(&target, host, id) {
            bail!("{to} already declares {host} contribution {id}; refusing a duplicate");
        }
        if let Some(other) = installed
            .iter()
            .find(|receipt| receipt.id != source && declares_contribution(receipt, host, id))
        {
            bail!(
                "{host} contribution {id} is already declared by installed package {}",
                other.id
            );
        }
        let taken = take_contribution(&mut owner, host, id)?;
        if !taken.contributions.is_empty()
            && target
                .ui_contributions
                .iter()
                .any(|descriptor| descriptor.host == host && !descriptor.contributions.is_empty())
        {
            bail!("{to} already contributes a {host} page; refusing a second page");
        }
        let mut moved = rebind_contribution(taken, host, &source, &target)?;
        moved.package = to.to_string();
        target.ui_contributions.push(moved);

        self.paths.ensure_dirs()?;
        let txn = new_transaction_id(&format!("transfer-{id}"));
        let txn_dir = self.paths.transactions().join(&txn);
        fs::create_dir_all(&txn_dir)?;
        atomic_write(
            &txn_dir.join("plan.json"),
            &serde_json::to_vec_pretty(&serde_json::json!({
                "action": "transfer",
                "host": host,
                "id": id,
                "from": source,
                "to": to,
                "generation": generation,
                "target_generation": generation + 1,
            }))?,
            0o644,
            0,
            0,
            None,
        )?;
        snapshot_state(self.paths, &txn_dir.join("state-before"))?;
        let plan_sha = sha256_bytes(&serde_json::to_vec(&serde_json::json!({
            "action": "transfer",
            "host": host,
            "id": id,
            "from": source,
            "to": to,
            "generation": generation,
        }))?);
        crate::guard::mark_pending(self.paths, &txn_dir, &txn, &plan_sha)?;
        // A transfer moves an owner's tile between packages, so it records the
        // same intent/outcome pair an apply does (WS5 §1).
        if let Err(error) = crate::audit::record_intent(
            self.paths,
            &txn,
            "transfer",
            to,
            &format!("{host}/{id} from {source}"),
        ) {
            crate::guard::clear_pending(&txn_dir);
            let _ = fs::remove_dir_all(&txn_dir);
            return Err(error);
        }
        let mut journal = OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(txn_dir.join("journal.jsonl"))?;

        // Both receipts, then the registry, then the commit receipt. A crash
        // before the commit receipt leaves an uncommitted pending transaction,
        // which recovery rolls back from `state-before`.
        let effect = (|| -> Result<()> {
            owner.save(self.paths)?;
            target.save(self.paths)?;
            let revision = self.paths.bump_registry_rev()?;
            crate::registry::publish_with(
                self.paths,
                revision,
                &crate::registry::PublishContext::transferred(host, id),
            )?;
            let _ = crate::layout::publish(self.paths, revision);
            Ok(())
        })();
        if let Err(error) = effect {
            let restore = restore_state(self.paths, &txn_dir.join("state-before"));
            let publish = publish_registry(self.paths);
            let mut note = format!("{error:#}");
            for (label, failed) in [
                ("receipt restore incomplete", restore.as_ref().err()),
                ("registry republish incomplete", publish.as_ref().err()),
            ] {
                if let Some(failed) = failed {
                    note.push_str(&format!("; {label}: {failed:#}"));
                }
            }
            let mut failed = Receipt {
                status: "failed".into(),
                package: to.to_string(),
                version: target.version.clone(),
                transaction: txn.clone(),
                action: "transfer".into(),
                changed: Vec::new(),
                unchanged: Vec::new(),
                rolled_back: vec![format!("{host}/{id}")],
                operations: Vec::new(),
                requires_reboot: false,
                plan_id: String::new(),
                consent_fp: plan_sha.clone(),
                trust: "manager".into(),
                audit: crate::audit::OK.to_string(),
                source: None,
                accepted_warnings: Vec::new(),
                accepted_warning_ids: Vec::new(),
                soft_warnings: Vec::new(),
                note,
                finished_at: util::now_epoch(),
            };
            if !crate::audit::record_outcome(
                self.paths,
                &txn,
                "transfer",
                to,
                crate::audit::FAILED,
                &failed.note,
            ) {
                failed.audit = crate::audit::DEGRADED.to_string();
            }
            let _ = failed.save(self.paths);
            if restore.is_err() || publish.is_err() {
                // Keep the pending marker: recovery retries the receipt
                // restore and the registry republish before any mutation.
                return Err(anyhow::anyhow!(
                    "{error:#}; rollback incomplete, do not claim success"
                ));
            }
            atomic_write(&txn_dir.join("rolled-back"), b"rolled-back\n", 0o644, 0, 0, None)?;
            crate::guard::clear_pending(&txn_dir);
            let _ = Self::write_journal(
                &mut journal,
                &JournalStep {
                    seq: 1,
                    destination: format!("{host}/{id}"),
                    backup: None,
                    prior_sha: None,
                    installed_sha: None,
                    created: false,
                    status: "rolled-back".into(),
                },
            );
            return Err(error);
        }
        let mut receipt = Receipt {
            status: "ok".into(),
            package: to.to_string(),
            version: target.version.clone(),
            transaction: txn.clone(),
            action: "transfer".into(),
            changed: vec![format!("{host}/{id}")],
            unchanged: Vec::new(),
            rolled_back: Vec::new(),
            operations: Vec::new(),
            requires_reboot: false,
            plan_id: String::new(),
            consent_fp: plan_sha,
            trust: "manager".into(),
            audit: crate::audit::OK.to_string(),
            source: None,
            accepted_warnings: Vec::new(),
            accepted_warning_ids: Vec::new(),
            soft_warnings: Vec::new(),
            note: format!("{host} contribution {id} moved from {source} to {to}"),
            finished_at: util::now_epoch(),
        };
        receipt.save(self.paths)?;
        atomic_write(&txn_dir.join("complete"), b"complete\n", 0o644, 0, 0, None)?;
        crate::guard::clear_pending(&txn_dir);
        self.record_commit_outcome(&mut receipt, &txn, "transfer", crate::audit::APPLIED);
        Ok(receipt)
    }

    pub fn verify(&self, id: &str, gates: &Gates) -> Result<Vec<builtin::VerifyItem>> {
        let installed = Installed::load(self.paths, id)?;
        let mut out = Vec::new();
        if let Some(installed) = &installed {
            for drift in installed.verify_current(self.paths)? {
                out.push(builtin::VerifyItem {
                    name: installed.id.clone(),
                    status: "drift".into(),
                    detail: drift,
                });
            }
            for op in &installed.operations {
                out.extend(builtin::verify(&op.name, op.version, gates, &self.paths.fs_root)?);
            }
        } else if id == "sigfree" {
            out.extend(builtin::verify("update-gates", 1, gates, &self.paths.fs_root)?);
            out.extend(builtin::verify(
                "smack-permissive",
                1,
                gates,
                &self.paths.fs_root,
            )?);
        } else {
            bail!("package {id} is not installed");
        }
        Ok(out)
    }

    pub fn list(&self) -> Result<Vec<ListEntry>> {
        let installed = Installed::all(self.paths)?;
        let mut out: Vec<ListEntry> = installed
            .iter()
            .map(|i| ListEntry {
                id: i.id.clone(),
                version: i.version.clone(),
                display_name: i.display_name.clone(),
                provenance: i.provenance.clone(),
                protected: i.protected,
                removable: i.removable,
                status: if i.verify_current(self.paths).map(|d| d.is_empty()).unwrap_or(false) {
                    "ok".into()
                } else {
                    "drift".into()
                },
            })
            .collect();
        for default in default_packages() {
            if out.iter().any(|i| i.id == default.id) {
                continue;
            }
            out.push(ListEntry {
                id: default.id.clone(),
                version: default.version.clone(),
                display_name: default.display_name.clone(),
                provenance: default.provenance.clone(),
                protected: default.protected,
                removable: false,
                status: "image-baked".into(),
            });
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ListEntry {
    pub id: String,
    pub version: String,
    pub display_name: String,
    pub provenance: String,
    pub protected: bool,
    pub removable: bool,
    pub status: String,
}

/// Load the active package mode without failing if the config is absent.
pub fn package_mode(paths: &Paths) -> Result<String> {
    Ok(Config::load(paths)?.package_mode)
}

#[cfg(test)]
fn parked_for_test(paths: &Paths) {
    std::fs::create_dir_all(&paths.root).unwrap();
    std::fs::write(
        crate::vehicle::vehicle_path(paths),
        br#"{"gear":"P","known":true,"age_ms":0}"#,
    )
    .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gates::{BinaryGate, Gates, Limits, Patch, SmackGate, SmackReplacement};
    use crate::manifest::Bundle;
    use crate::state::Paths;
    use crate::util::{sha256_bytes, sha256_file};
    use serde_json::json;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn unique(prefix: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "scourge-txn-{prefix}-{}-{}-{}-{:?}",
            std::process::id(),
            util::now_epoch(),
            N.fetch_add(1, Ordering::Relaxed),
            std::thread::current().id()
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn make_bundle(
        root: &Path,
        id: &str,
        protected: bool,
        removable: bool,
        files: &[(&str, &[u8], Option<&str>)],
        operations: &[&str],
    ) -> PathBuf {
        let bundle = root.join("bundle");
        fs::create_dir_all(bundle.join("payload")).unwrap();
        let mut payload = Vec::new();
        let mut specs = Vec::new();
        for (i, (dest, data, prior)) in files.iter().enumerate() {
            let name = format!("f{i}");
            fs::write(bundle.join("payload").join(&name), data).unwrap();
            payload.push(json!({
                "path": name,
                "sha256": sha256_bytes(data),
                "size": data.len(),
            }));
            specs.push(json!({
                "payload": name,
                "destination": dest,
                "sha256": sha256_bytes(data),
                "size": data.len(),
                "mode": 420,
                "prior": match prior {
                    Some(v) => json!({"kind":"sha256","value":v}),
                    None => json!({"kind":"absent"}),
                },
            }));
        }
        let ops: Vec<serde_json::Value> = operations
            .iter()
            .map(|n| json!({"name": n, "version": 1}))
            .collect();
        let manifest = json!({
            "schema": 1,
            "id": id,
            "version": "1.0.0",
            "class": if protected { "platform" } else { "app" },
            "display_name": id,
            "firmware": ["TEST"],
            "arch": ["x86_64"],
            "manager_min": "0.7.0",
            "protected": protected,
            "removable": removable,
            "requires_reboot": false,
            "payload": payload,
            "files": specs,
            "operations": ops,
        });
        fs::write(
            bundle.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        bundle
    }

    /// Build a minimal schema-2 bundle. Payload names are p0, p1, ... in the
    /// same order as `files`; the caller may mutate the manifest before it is
    /// written, so tests can add relations, UI, services and system changes.
    fn make_schema2_bundle(
        root: &Path,
        id: &str,
        files: &[(&str, &[u8])],
        mutate: impl FnOnce(&mut serde_json::Value),
    ) -> PathBuf {
        let bundle = root.join(format!("bundle-{id}"));
        fs::create_dir_all(bundle.join("payload")).unwrap();
        let mut payload = Vec::new();
        let mut specs = Vec::new();
        for (index, (destination, data)) in files.iter().enumerate() {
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
                "mode": 420,
                "prior": {"kind": "absent"},
            }));
        }
        let mut manifest = json!({
            "schema": 2,
            "id": id,
            "version": "1.0.0",
            "class": "app",
            "scope": "package",
            "lineage": format!("scourge.{id}"),
            "display_name": id,
            "firmware": ["TEST"],
            "arch": ["x86_64"],
            "manager_min": "0.7.0",
            "removable": true,
            "payload": payload,
            "files": specs,
        });
        mutate(&mut manifest);
        fs::write(
            bundle.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        bundle
    }

    fn accept_all_hard(plan: &Plan) -> Consent {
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

    fn tiny_gates() -> Gates {
        let stock = b"0123456789ABCDEF".to_vec();
        let mut patched = stock.clone();
        patched[4..7].copy_from_slice(&[0x31, 0xc0, 0xc3]);
        Gates {
            schema: 1,
            firmware: "TEST".into(),
            generated_by: "test".into(),
            binary_order: vec!["launcher".into()],
            binaries: vec![BinaryGate {
                kind: "launcher".into(),
                label: "Test".into(),
                path: "/app/bin/AppLauncher".into(),
                size: stock.len() as u64,
                stock_sha256: sha256_bytes(&stock),
                patched_sha256: sha256_bytes(&patched),
                stub_hex: "31c0c3".into(),
                patches: vec![Patch {
                    name: "p".into(),
                    offset: 4,
                    expect_hex: hex::encode(&stock[4..7]),
                }],
            }],
            smack_permissive: SmackGate {
                script: "/etc/smack_setup.sh".into(),
                flag: "/etc/smack_permissive".into(),
                flag_text: "flag\n".into(),
                stock_sha256: Some(sha256_bytes(b"echo Privileged\n")),
                provisioned: true,
                replacements: vec![SmackReplacement {
                    label: "onlycap".into(),
                    old: "echo Privileged\n".into(),
                    new: "if [ -f /etc/smack_permissive ]; then printf '-' > /dev/null; fi\n".into(),
                }],
            },
            limits: Limits {
                max_payload_file_bytes: 1024,
                max_total_backup_bytes: 4096,
                free_space_margin_bytes: 0,
            },
        }
    }

    #[test]
    fn create_apply_and_remove() {
        let root = unique("create");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let bundle_dir = make_bundle(&root, "demo", false, true, &[("/etc/demo.conf", b"v1", None)], &[]);
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let gates = tiny_gates();
        let plan = build_plan(&bundle, &gates, &paths, None).unwrap();
        let receipt = Engine::for_test(&paths).apply(&plan).unwrap();
        assert_eq!(receipt.status, "ok");
        assert_eq!(fs::read_to_string(root.join("etc/demo.conf")).unwrap(), "v1");
        let installed = Installed::load(&paths, "demo").unwrap().unwrap();
        assert_eq!(installed.files.len(), 1);
        let noop = build_plan(&bundle, &gates, &paths, Some(&installed)).unwrap();
        assert!(noop.mutations.is_empty());
        Engine::for_test(&paths).apply(&noop).unwrap();
        let kept = Installed::load(&paths, "demo").unwrap().unwrap();
        assert_eq!(kept.files.len(), 1, "no-op apply lost the receipt files");
        Engine::for_test(&paths).remove("demo").unwrap_or_else(|e| panic!("{e:#}"));
        assert!(!root.join("etc/demo.conf").exists());
        assert!(Installed::load(&paths, "demo").unwrap().is_none());
    }

    #[test]
    fn repeated_noop_apply_keeps_receipt_for_remove() {
        let root = unique("noop-receipt");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let bundle_dir = make_bundle(
            &root,
            "demo",
            false,
            true,
            &[("/etc/demo.conf", b"v1", None)],
            &[],
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let gates = tiny_gates();
        let plan = build_plan(&bundle, &gates, &paths, None).unwrap();
        Engine::for_test(&paths).apply(&plan).unwrap();
        let installed = Installed::load(&paths, "demo").unwrap().unwrap();
        let again = build_plan(&bundle, &gates, &paths, Some(&installed)).unwrap();
        assert!(again.mutations.is_empty());
        Engine::for_test(&paths).apply(&again).unwrap();
        let kept = Installed::load(&paths, "demo").unwrap().unwrap();
        assert_eq!(kept.files.len(), 1, "no-op apply dropped the file receipt");
        Engine::for_test(&paths).remove("demo").unwrap();
        assert!(!root.join("etc/demo.conf").exists());
    }

    #[test]
    fn replace_then_remove_restores_original() {
        let root = unique("replace");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(root.join("etc/demo.conf"), b"old").unwrap();
        let bundle_dir = make_bundle(
            &root,
            "demo",
            false,
            true,
            &[("/etc/demo.conf", b"new", Some(&sha256_bytes(b"old")))],
            &[],
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let gates = tiny_gates();
        let plan = build_plan(&bundle, &gates, &paths, None).unwrap();
        Engine::for_test(&paths).apply(&plan).unwrap();
        assert_eq!(fs::read_to_string(root.join("etc/demo.conf")).unwrap(), "new");
        Engine::for_test(&paths).remove("demo").unwrap_or_else(|e| panic!("{e:#}"));
        assert_eq!(fs::read_to_string(root.join("etc/demo.conf")).unwrap(), "old");
    }

    #[test]
    fn platform_package_applies_and_cannot_be_removed() {
        let root = unique("sigfree");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        fs::create_dir_all(root.join("app/bin")).unwrap();
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(root.join("app/bin/AppLauncher"), b"0123456789ABCDEF").unwrap();
        fs::write(root.join("etc/smack_setup.sh"), b"echo Privileged\n").unwrap();
        let bundle_dir = make_bundle(
            &root,
            "sigfree",
            true,
            false,
            &[],
            &["update-gates", "smack-permissive"],
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let gates = tiny_gates();
        let plan = build_plan(&bundle, &gates, &paths, None).unwrap();
        Engine::for_test(&paths).apply(&plan).unwrap();
        assert_eq!(
            sha256_file(&root.join("app/bin/AppLauncher")).unwrap(),
            gates.binaries[0].patched_sha256
        );
        assert!(root.join("etc/smack_permissive").exists());
        assert!(root.join("etc/smack_setup.sh").exists());
        let err = Engine::for_test(&paths)
            .remove("sigfree")
            .unwrap_err();
        assert!(err.to_string().contains("protected"));
    }

    #[test]
    fn failure_after_first_file_rolls_back() {
        let _env = crate::test_env::Env::no_systemd();
        let root = unique("rollback");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let bundle_dir = make_bundle(
            &root,
            "demo",
            false,
            true,
            &[("/etc/a.conf", b"a", None), ("/etc/b.conf", b"b", None)],
            &[],
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let gates = tiny_gates();
        let plan = build_plan(&bundle, &gates, &paths, None).unwrap();
        fs::create_dir_all(root.join("etc")).unwrap();
        std::os::unix::fs::symlink("somewhere", root.join("etc/b.conf")).unwrap();
        let err = Engine::for_test(&paths).apply(&plan).unwrap_err();
        assert!(err.to_string().contains("symlink"), "{err}");
        assert!(!root.join("etc/a.conf").exists());
    }

    #[test]
    fn recovery_restores_a_pending_transaction() {
        let _env = crate::test_env::Env::no_systemd();
        let root = unique("recover");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(root.join("etc/recover.conf"), b"new").unwrap();
        let backup = paths.backups().join("demo/txn/000-recover.conf");
        fs::create_dir_all(backup.parent().unwrap()).unwrap();
        fs::write(&backup, b"old").unwrap();
        let txn = paths.transactions().join("demo-1-1");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        let step = serde_json::json!({
            "seq": 1,
            "destination": "/etc/recover.conf",
            "backup": backup.to_string_lossy(),
            "installed_sha": sha256_bytes(b"new"),
            "created": false,
            "status": "applied",
        });
        fs::write(txn.join("journal.jsonl"), format!("{step}\n")).unwrap();
        let out = Engine::for_test(&paths).recover().unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(fs::read_to_string(root.join("etc/recover.conf")).unwrap(), "old");
        assert!(txn.join("rolled-back").exists());
    }

    #[test]
    fn apply_refuses_while_a_transaction_is_pending() {
        let root = unique("pending-blocks");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let txn = paths.transactions().join("stale-1-1");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        let destination = "/app/share/scourge/packages/blocked/file";
        let bundle_dir = make_schema2_bundle(&root, "blocked", &[(destination, b"x")], |_| {});
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let err = Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap_err();
        assert!(format!("{err:#}").contains("pending transaction"), "{err:#}");
        assert!(!root.join(destination.trim_start_matches('/')).exists());
    }

    #[test]
    fn recovery_refuses_a_missing_backup() {
        let root = unique("recover-missing");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(root.join("etc/recover.conf"), b"new").unwrap();
        let txn = paths.transactions().join("demo-1-2");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        let step = serde_json::json!({
            "seq": 1,
            "destination": "/etc/recover.conf",
            "backup": paths.backups().join("demo/txn/missing").to_string_lossy(),
            "installed_sha": sha256_bytes(b"new"),
            "created": false,
            "status": "applied",
        });
        fs::write(txn.join("journal.jsonl"), format!("{step}\n")).unwrap();
        let err = Engine::for_test(&paths).recover().unwrap_err();
        assert!(format!("{err:#}").contains("backup"), "{err:#}");
        assert!(!txn.join("rolled-back").exists());
    }

    #[test]
    fn recovery_rejects_a_malformed_journal_line() {
        let root = unique("recover-bad-journal");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let txn = paths.transactions().join("demo-1-3");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        fs::write(txn.join("journal.jsonl"), b"{\"seq\":1,\n").unwrap();
        let err = Engine::for_test(&paths).recover().unwrap_err();
        assert!(format!("{err:#}").contains("malformed journal"), "{err:#}");
        assert!(
            txn.join("pending").exists(),
            "a malformed journal must not clear the pending marker"
        );
        assert!(!txn.join("rolled-back").exists());
    }

    #[test]
    fn recovery_rejects_malformed_services_json() {
        let _env = crate::test_env::Env::no_systemd();
        let root = unique("recover-bad-services");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let txn = paths.transactions().join("demo-1-4");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        fs::write(txn.join("journal.jsonl"), b"").unwrap();
        fs::write(txn.join("services.json"), b"{not json").unwrap();
        let err = Engine::for_test(&paths).recover().unwrap_err();
        assert!(format!("{err:#}").contains("malformed"), "{err:#}");
        assert!(
            txn.join("pending").exists(),
            "an unreadable service record must not clear the pending marker"
        );
    }

    #[test]
    fn recovery_rolls_back_a_pending_transaction_with_no_journal() {
        let _env = crate::test_env::Env::no_systemd();
        // Crash window: the pending marker is durable before the journal file
        // is created, so recovery must treat a missing journal as empty.
        let root = unique("recover-no-journal");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let txn = paths.transactions().join("demo-1-5");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        let out = Engine::for_test(&paths).recover().unwrap();
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(txn.join("rolled-back").exists());
        assert!(!txn.join("pending").exists());
    }

    #[test]
    fn recovery_republishes_the_registry_for_a_committed_receipt() {
        let root = unique("recover-committed");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let ui = paths.root.join("ui");
        fs::create_dir_all(&ui).unwrap();
        fs::write(
            ui.join("oem_layout.json"),
            br#"{"pages":1,"cells_per_page":4,"occupied":[],"all_apps":true}"#,
        )
        .unwrap();
        let destination = "/app/share/scourge/packages/demo/a";
        let bundle_dir = make_schema2_bundle(&root, "demo", &[(destination, b"v1")], |_| {});
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let receipt = Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        // Simulate a crash between the receipt commit and the derived
        // registry/layout publish.
        let txn = paths.transactions().join(&receipt.transaction);
        fs::remove_file(txn.join("complete")).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        let revision = paths.registry_rev().unwrap();
        assert!(revision > 0);
        fs::remove_dir_all(paths.registry_dir()).unwrap();
        fs::remove_file(ui.join("layout.json")).unwrap();

        let out = Engine::for_test(&paths).recover().unwrap();
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].contains("committed"), "{out:?}");
        assert!(paths.registry_dir().is_dir(), "registry was not republished");
        assert!(
            !fs::read_dir(paths.registry_dir()).unwrap().next().is_none(),
            "registry directory is empty"
        );
        assert!(ui.join("layout.json").is_file(), "layout was not republished");
        assert_eq!(
            paths.registry_rev().unwrap(),
            revision,
            "a republish must not bump the revision"
        );
        assert!(!txn.join("pending").exists());
        assert!(txn.join("complete").exists());
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
    }

    #[test]
    fn plan_blocks_overflow_when_all_apps_is_unavailable() {
        let root = unique("layout-overflow");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let ui = paths.root.join("ui");
        fs::create_dir_all(&ui).unwrap();
        fs::write(
            ui.join("oem_layout.json"),
            r#"{"pages":1,"cells_per_page":1,"occupied":[],"all_apps":false}"#,
        )
        .unwrap();
        installed_receipt(
            "blocker",
            "1.0.0",
            "scourge.blocker",
            &[],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec!["tile-a"],
        )
        .save(&paths)
        .unwrap();
        let package = "/app/share/scourge/packages/new";
        let bundle_dir = make_schema2_bundle(
            &root,
            "new",
            &[
                (&format!("{package}/Tile.qml"), b"tile"),
                (&format!("{package}/Page.qml"), b"page"),
                (&format!("{package}/icon.png"), b"icon"),
            ],
            |m| {
                m["ui"] = json!({"tiles": [{
                    "tile_id": "tile-b", "order": 2, "display_name": "B",
                    "tile_qml": format!("{package}/Tile.qml"),
                    "page_qml": format!("{package}/Page.qml"),
                    "icon": format!("{package}/icon.png")
                }]});
            },
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(
            format!("{err:#}").contains("All Apps host is unavailable"),
            "{err:#}"
        );
    }

    #[test]
    fn payload_gate_limit_is_enforced_before_planning() {
        let root = unique("payload-limit");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let destination = "/app/share/scourge/packages/big/file";
        let bundle_dir = make_schema2_bundle(&root, "big", &[(destination, &[0u8; 2048])], |_| {});
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("above the gate limit"), "{err:#}");
    }

    #[test]
    fn backup_limit_is_enforced_before_writes() {
        let root = unique("backup-limit");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let destination = "/app/share/scourge/packages/limit/file";
        let bundle_dir = make_schema2_bundle(&root, "limit", &[(destination, b"new")], |_| {});
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let mut plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        fs::create_dir_all(root.join(destination.trim_start_matches('/')).parent().unwrap()).unwrap();
        fs::write(root.join(destination.trim_start_matches('/')), b"old").unwrap();
        plan.limits.max_total_backup_bytes = 1;
        let err = Engine::for_test(&paths).check_space(&plan).unwrap_err();
        assert!(format!("{err:#}").contains("max_total_backup_bytes"), "{err:#}");
        assert_eq!(fs::read(root.join(destination.trim_start_matches('/'))).unwrap(), b"old");
    }

    #[test]
    fn recovery_honours_a_committed_receipt_and_rolls_back_intent() {
        let _env = crate::test_env::Env::no_systemd();
        let root = unique("recover-order");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(root.join("etc/recover.conf"), b"new").unwrap();
        let txn = paths.transactions().join("demo-1-3");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        fs::create_dir_all(paths.receipts()).unwrap();
        fs::write(
            paths.receipts().join("demo-1-3.json"),
            serde_json::to_vec(&serde_json::json!({
                "status": "ok", "package": "demo", "version": "1.0.0",
                "transaction": "demo-1-3", "action": "apply"
            }))
            .unwrap(),
        )
        .unwrap();
        let out = Engine::for_test(&paths).recover().unwrap();
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].contains("committed"), "{out:?}");
        assert!(txn.join("complete").exists());
        assert_eq!(fs::read_to_string(root.join("etc/recover.conf")).unwrap(), "new");

        let root = unique("recover-intent");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(root.join("etc/recover.conf"), b"new").unwrap();
        let backup = paths.backups().join("demo/txn/000-intent.conf");
        fs::create_dir_all(backup.parent().unwrap()).unwrap();
        fs::write(&backup, b"old").unwrap();
        let txn = paths.transactions().join("demo-1-4");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        let step = serde_json::json!({
            "seq": 1, "destination": "/etc/recover.conf",
            "backup": backup.to_string_lossy(), "installed_sha": sha256_bytes(b"new"),
            "created": false, "status": "intent"
        });
        fs::write(txn.join("journal.jsonl"), format!("{step}\n")).unwrap();
        Engine::for_test(&paths).recover().unwrap();
        assert_eq!(fs::read_to_string(root.join("etc/recover.conf")).unwrap(), "old");
    }

    fn installed_receipt(
        id: &str,
        version: &str,
        lineage: &str,
        files: &[(&str, &[u8])],
        provides: Vec<Capability>,
        conflicts: Vec<Conflict>,
        replaces: Vec<ReplaceSpec>,
        tiles: Vec<&str>,
    ) -> Installed {
        Installed {
            id: id.into(),
            version: version.into(),
            display_name: id.into(),
            manifest_sha256: sha256_bytes(format!("{id}-{version}").as_bytes()),
            provenance: "test".into(),
            trust: crate::state::TRUST_UNKNOWN.into(),
            protected: false,
            removable: true,
            requires_reboot: false,
            installed_at: 0,
            files: files
                .iter()
                .map(|(destination, data)| FileRecord {
                    destination: (*destination).into(),
                    sha256: sha256_bytes(data),
                    operation: "write".into(),
                    prior_sha256: None,
                    backup: None,
                })
                .collect(),
            operations: Vec::new(),
            services: Vec::new(),
            service_specs: Vec::new(),
            data: Vec::new(),
            micom: Vec::new(),
            lineage: lineage.into(),
            class: "app".into(),
            scope: "package".into(),
            provides,
            requires: Vec::new(),
            conflicts,
            replaces,
            ui_tiles: tiles
                .iter()
                .map(|tile_id| InstalledTile {
                    tile_id: (*tile_id).into(),
                    order: 0,
                    display_name: (*tile_id).into(),
                    tile_qml: String::new(),
                    page_qml: String::new(),
                    icon: String::new(),
                    allow_driving: false,
                    qml_generation: 1,
                })
                .collect(),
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

    #[test]
    fn schema2_package_plan_scope_warnings_and_consent() {
        let root = unique("schema2-plan");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let binary = "/app/share/scourge/packages/demo2/bin/demo";
        let unit = "/etc/systemd/system/demo2.service";
        let bundle_dir = make_schema2_bundle(&root, "demo2", &[(binary, b"v1"), (unit, b"unit")], |m| {
            m["ui"] = json!({"tiles": [{
                "tile_id": "demo2",
                "order": 10,
                "display_name": "Demo",
                "tile_qml": binary,
                "page_qml": binary,
                "icon": binary
            }]});
            m["services"] = json!([{
                "unit": "demo2.service", "enable": true, "start": "try"
            }]);
            m["validation"] = json!({
                "level": "offline-only",
                "facets": ["manager plan/apply", {"name": "ui", "level": "vm-validated"}]
            });
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        assert!(plan.warnings.iter().any(|w| w.family == "package-ui" && w.accept_required));
        assert!(plan.warnings.iter().any(|w| w.family == "start-try" && !w.accept_required));
        assert!(plan.warnings.iter().any(|w| w.family == "validation-not-car"));
        assert!(!plan.plan_id.is_empty());
        assert!(!plan.consent_fp.is_empty());

        let mut consent = accept_all_hard(&plan);
        consent.accepted_warnings.clear();
        consent.accepted_warning_ids.clear();
        let err = Engine::for_test(&paths)
            .apply_consented(&plan, &consent)
            .unwrap_err();
        assert!(format!("{err:#}").contains("must be accepted"), "{err:#}");
        assert!(!root.join(binary.trim_start_matches('/')).exists());

        let receipt = Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        assert_eq!(receipt.status, "ok");
        assert_eq!(fs::read_to_string(root.join(binary.trim_start_matches('/'))).unwrap(), "v1");
        assert!(receipt.soft_warnings.iter().any(|id| id.starts_with("warn-")));
    }

    #[test]
    fn ui_contribution_apply_publishes_and_remove_clears_registry() {
        let root = unique("registry-apply");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let unit = "/etc/systemd/system/demo.service";
        let bundle_dir = make_schema2_bundle(&root, "demo", &[(unit, b"unit")], |m| {
            m["class"] = json!("mod");
            m["scope"] = json!("system");
            m["services"] = json!([{"unit": "demo.service", "enable": true, "start": "try"}]);
            m["ui"] = json!({"contributions": [{
                "contract": "ui.contributions@1",
                "schema": 1,
                "host": "tweaks",
                "host_abi": "ui.host.tweaks@1",
                "package": "demo",
                "type": "control",
                "controls": [{
                    "id": "demo.control",
                    "kind": "toggle",
                    "title": "Demo",
                    "order": 20,
                    "default": true,
                    "apply": {"kind": "http", "service": "demo"}
                }]
            }]});
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        let first: serde_json::Value =
            serde_json::from_slice(&fs::read(paths.registry_path("tweaks")).unwrap()).unwrap();
        assert_eq!(first["contract"], "ui.contributions@1");
        assert_eq!(first["host"], "tweaks");
        assert_eq!(first["descriptors"][0]["controls"][0]["id"], "demo.control");
        let first_rev = first["state_revision"].as_str().unwrap().to_string();
        assert!(!first_rev.is_empty());

        let engine = removal_engine(&paths, removal_systemctl(&root, false, true), 300);
        engine.remove("demo").unwrap();
        let second: serde_json::Value =
            serde_json::from_slice(&fs::read(paths.registry_path("tweaks")).unwrap()).unwrap();
        assert_eq!(second["descriptors"].as_array().unwrap().len(), 0);
        assert_ne!(second["state_revision"], first["state_revision"]);
    }

    #[test]
    fn apply_refuses_driving_unknown_malformed_and_stale_vehicle_states() {
        let root = unique("park-gate");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let destination = "/app/share/scourge/packages/parkdemo/x";
        let bundle_dir = make_schema2_bundle(&root, "parkdemo", &[(destination, b"x")], |_| {});
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let vehicle = crate::vehicle::vehicle_path(&paths);
        for (label, text) in [
            ("driving", Some(r#"{"gear":"D","known":true,"age_ms":0}"#)),
            ("unknown", Some(r#"{"gear":"P","known":false,"age_ms":0}"#)),
            ("malformed", Some("{not json")),
            ("stale", Some(r#"{"gear":"P","known":true,"age_ms":60000}"#)),
            ("missing", None),
        ] {
            match text {
                Some(text) => fs::write(&vehicle, text).unwrap(),
                None => {
                    let _ = fs::remove_file(&vehicle);
                }
            }
            let err = Engine::for_test(&paths)
                .apply_consented(&plan, &accept_all_hard(&plan))
                .unwrap_err();
            assert!(
                crate::vehicle::is_park_refusal(&err),
                "{label} was not refused: {err:#}"
            );
            assert!(!root.join(destination.trim_start_matches('/')).exists());
        }
        parked_for_test(&paths);
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
    }

    #[test]
    fn package_scope_allows_package_owned_vendor_copy_and_home_refresh() {
        let root = unique("battery-scope");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        fs::create_dir_all(root.join("usr/bin")).unwrap();
        let vendor = b"#!/bin/sh\n";
        fs::write(root.join("usr/bin/dbus-send"), vendor).unwrap();
        let destination = "/rw_data/battery/bin/CANService";
        let bundle_dir = make_schema2_bundle(&root, "battery", &[], |m| {
            m["system_changes"] = json!([
                {
                    "kind": "vendor-copy",
                    "source": "/usr/bin/dbus-send",
                    "destination": destination,
                    "sha256": sha256_bytes(vendor),
                    "mode": 493
                },
                {"kind": "home-ui-refresh"}
            ]);
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        assert_eq!(plan.scope, "package");
        assert!(!plan.warnings.iter().any(|w| w.family == "scope-system"));
        assert!(plan.warnings.iter().any(|w| w.family == "vendor-copy" && w.h1 == false));
        assert!(plan.warnings.iter().any(|w| w.family == "multi-step"));
        assert!(plan.system_steps.iter().any(|s| s == "home-ui-refresh"));
        let receipt = Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        assert_eq!(
            fs::read(root.join(destination.trim_start_matches('/'))).unwrap(),
            vendor
        );
        assert!(receipt
            .soft_warnings
            .iter()
            .any(|w| w.contains("home-ui-refresh")));
    }

    #[test]
    fn home_ui_refresh_clears_qml_caches_and_records_a_soft_fallback() {
        // The apply path uses the production `homeui::refresh`, so the test
        // points discovery at an empty proc root (no real launcher) and keeps
        // an explicit helper so the restart path is not skipped by the
        // SCOURGE_NO_SYSTEMD seam.
        static HOMEUI_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _env = HOMEUI_ENV
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        struct EnvGuard;
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                std::env::remove_var(crate::homeui::PROC_ROOT_ENV);
                std::env::remove_var(crate::homeui::HELPER_ENV);
            }
        }
        let _guard = EnvGuard;
        let root = unique("home-ui-refresh");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let proc_root = root.join("proc-empty");
        fs::create_dir_all(&proc_root).unwrap();
        std::env::set_var(crate::homeui::PROC_ROOT_ENV, &proc_root);
        std::env::set_var(crate::homeui::HELPER_ENV, "/nonexistent/dbus-send");
        for destination in crate::homeui::QML_CACHE_DIRS {
            let host = root.join(destination.trim_start_matches('/'));
            fs::create_dir_all(host.join("nested")).unwrap();
            fs::write(host.join("nested/stale.qmlc"), b"stale").unwrap();
        }
        let bundle_dir = make_schema2_bundle(
            &root,
            "homeui",
            &[("/app/share/scourge/packages/homeui/x", b"x")],
            |m| {
                m["system_changes"] = json!([{"kind": "home-ui-refresh"}]);
            },
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        assert!(plan.system_steps.iter().any(|step| step == "home-ui-refresh"));
        assert!(
            plan.notes
                .iter()
                .any(|note| note.contains("clears the Qt QML caches")),
            "{:?}",
            plan.notes
        );
        let receipt = Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        for destination in crate::homeui::QML_CACHE_DIRS {
            assert!(
                !root.join(destination.trim_start_matches('/')).exists(),
                "{destination} survived the refresh"
            );
        }
        assert!(
            receipt
                .soft_warnings
                .iter()
                .any(|warning| warning.contains("AppLauncher is not running")),
            "{:?}",
            receipt.soft_warnings
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn installed_trust_records_the_plan_decision_and_old_receipts_stay_unknown() {
        let root = unique("installed-trust");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let bundle_dir = make_schema2_bundle(
            &root,
            "trustdemo",
            &[("/app/share/scourge/packages/trustdemo/x", b"x")],
            |_| {},
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let consent = accept_all_hard(&plan);
        let receipt = Engine::for_test(&paths)
            .apply_consented(&plan, &consent)
            .unwrap();
        let installed = Installed::load(&paths, "trustdemo").unwrap().unwrap();
        assert_eq!(installed.trust, "unsigned");
        assert_eq!(receipt.trust, "unsigned");
        assert_eq!(receipt.accepted_warnings, consent.accepted_warnings);
        assert_eq!(receipt.accepted_warning_ids, plan.hard_warning_ids());
        assert_eq!(
            serde_json::to_value(&installed).unwrap()["trust"],
            "unsigned"
        );

        // A receipt written before the field existed loads as unknown, not as
        // the current plan's trust decision.
        let path = paths.installed_path("trustdemo").unwrap();
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        value.as_object_mut().unwrap().remove("trust");
        fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        let old = Installed::load(&paths, "trustdemo").unwrap().unwrap();
        assert_eq!(old.trust, crate::state::TRUST_UNKNOWN);

        // Put the recorded decision back for the removal check.
        value
            .as_object_mut()
            .unwrap()
            .insert("trust".into(), serde_json::json!("unsigned"));
        fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();

        // A removal reports the removed package's trust, not a manager-owned
        // upgrade of it.
        let removed = Engine::for_test(&paths).remove("trustdemo").unwrap();
        assert_eq!(removed.trust, "unsigned");
        fs::remove_dir_all(&root).ok();
    }

    /// A no-op reapply writes a receipt but adds no file record, so it takes
    /// the "keep the existing installed record" path. The trust decision comes
    /// from the consent, not from the (byte-identical) manifest, so that path
    /// must refresh it instead of leaving `status` on a stale `unknown`.
    #[test]
    fn idempotent_reapply_refreshes_installed_trust() {
        let root = unique("reapply-trust");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        // Non-removable is the retained-file edge: nothing is merged back into
        // the receipt inventory, so a reapply really has no file records.
        let bundle_dir = make_schema2_bundle(
            &root,
            "reapply",
            &[("/app/share/scourge/packages/reapply/x", b"x")],
            |m| {
                m["removable"] = json!(false);
            },
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();

        // A record written before the field existed loads as unknown.
        let path = paths.installed_path("reapply").unwrap();
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        value.as_object_mut().unwrap().remove("trust");
        fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        let stripped = Installed::load(&paths, "reapply").unwrap().unwrap();
        assert_eq!(stripped.trust, crate::state::TRUST_UNKNOWN);

        let installed = Installed::load(&paths, "reapply").unwrap();
        let again = build_plan(&bundle, &tiny_gates(), &paths, installed.as_ref()).unwrap();
        let receipt = Engine::for_test(&paths)
            .apply_consented(&again, &accept_all_hard(&again))
            .unwrap();
        assert_eq!(receipt.status, "ok");
        assert_eq!(receipt.trust, "unsigned");
        let refreshed = Installed::load(&paths, "reapply").unwrap().unwrap();
        assert_eq!(refreshed.trust, "unsigned");
        assert_eq!(
            serde_json::to_value(&refreshed.files).unwrap(),
            serde_json::to_value(&stripped.files).unwrap(),
            "a no-op reapply must keep the file inventory"
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn manager_min_0_8_is_refused_by_a_simulated_0_7_platform() {
        let root = unique("manager-min");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let bundle_dir = make_schema2_bundle(
            &root,
            "needs-0-8",
            &[("/app/share/scourge/packages/needs-0-8/x", b"x")],
            |m| {
                m["manager_min"] = json!("0.8.0");
            },
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let error = check_manager_min("0.7.0", &bundle.manifest).unwrap_err();
        assert!(
            format!("{error:#}").contains("needs manager >= 0.8.0, this is 0.7.0"),
            "{error:#}"
        );
        check_manager_min("0.8.0", &bundle.manifest).unwrap();
        assert_eq!(crate::PLATFORM_VERSION, "0.9.0");
        // The compiled platform is 0.9.0, so the real planner accepts it.
        assert!(build_plan(&bundle, &tiny_gates(), &paths, None).is_ok());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn package_scope_rejects_system_only_changes() {
        let root = unique("package-system-only");
        let paths = Paths::for_test(&root);
        for change in [
            json!({"kind": "account-ensure", "name": "demo"}),
            json!({"kind": "data-move", "from": "/rw_data/demo/a", "to": "/rw_data/demo/b"}),
            json!({"kind": "file-retire", "path": "/app/share/demo/old.qml", "sha256": "a".repeat(64)}),
        ] {
            let bundle_dir = make_schema2_bundle(&root, "demo", &[], |m| {
                m["system_changes"] = json!([change.clone()]);
            });
            let bundle = Bundle::open(&bundle_dir).unwrap();
            let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
            assert!(
                format!("{err:#}").contains("requires scope: system"),
                "{change}: {err:#}"
            );
        }
    }

    #[test]
    fn remove_refuses_provider_required_by_installed_package() {
        let root = unique("remove-provider");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let provider_file = "/app/share/scourge/packages/provider/bin/x";
        let provider_dir = make_schema2_bundle(&root, "provider", &[(provider_file, b"x")], |m| {
            m["class"] = json!("runtime");
            m["relations"] = json!({
                "provides": [{"name": "scourge.test.cap", "version": 1}],
                "requires": []
            });
        });
        let provider = Bundle::open(&provider_dir).unwrap();
        let plan = build_plan(&provider, &tiny_gates(), &paths, None).unwrap();
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        let consumer_dir = make_schema2_bundle(&root, "consumer", &[], |m| {
            m["class"] = json!("runtime");
            m["relations"] = json!({
                "provides": [],
                "requires": [{"name": "scourge.test.cap", "version": 1}]
            });
        });
        let consumer = Bundle::open(&consumer_dir).unwrap();
        let plan = build_plan(&consumer, &tiny_gates(), &paths, None).unwrap();
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        let err = Engine::for_test(&paths).remove("provider").unwrap_err();
        assert!(format!("{err:#}").contains("required by installed package consumer"),
                "{err:#}");
        assert!(Installed::load(&paths, "provider").unwrap().is_some());
        Engine::for_test(&paths).remove("consumer").unwrap();
        Engine::for_test(&paths).remove("provider").unwrap();
        assert!(Installed::load(&paths, "provider").unwrap().is_none());
    }

    #[test]
    fn provider_upgrade_cannot_drop_capability_required_by_installed_package() {
        let root = unique("upgrade-provider");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let provider_file = "/app/share/scourge/packages/provider/bin/x";
        let provider_dir = make_schema2_bundle(&root, "provider", &[(provider_file, b"x")], |m| {
            m["class"] = json!("runtime");
            m["relations"] = json!({
                "provides": [{"name": "scourge.test.cap", "version": 1}],
                "requires": []
            });
        });
        let provider = Bundle::open(&provider_dir).unwrap();
        let plan = build_plan(&provider, &tiny_gates(), &paths, None).unwrap();
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        let consumer_dir = make_schema2_bundle(&root, "consumer", &[], |m| {
            m["class"] = json!("runtime");
            m["relations"] = json!({
                "provides": [],
                "requires": [{"name": "scourge.test.cap", "version": 1}]
            });
        });
        let consumer = Bundle::open(&consumer_dir).unwrap();
        let plan = build_plan(&consumer, &tiny_gates(), &paths, None).unwrap();
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        let upgrade_dir = make_schema2_bundle(&root, "provider", &[(provider_file, b"y")], |m| {
            m["version"] = json!("1.1.0");
            m["class"] = json!("runtime");
            m["files"][0]["prior"] = json!({"kind": "installed"});
            m["relations"] = json!({"provides": [], "requires": []});
        });
        let upgrade = Bundle::open(&upgrade_dir).unwrap();
        let err = build_plan(&upgrade, &tiny_gates(), &paths, None).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("installed package consumer requires capability"), "{text}");
        assert!(Installed::load(&paths, "provider").unwrap().is_some());
    }

    #[test]
    fn remove_allows_redundant_provider_but_blocks_last_one() {
        let root = unique("remove-provider-redundant");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        for id in ["provider1", "provider2"] {
            let file = format!("/app/share/scourge/packages/{id}/bin/x");
            let dir = make_schema2_bundle(&root, id, &[(&file, b"x")], |m| {
                m["class"] = json!("runtime");
                m["relations"] = json!({
                    "provides": [{"name": "scourge.test.cap", "version": 1}],
                    "requires": []
                });
            });
            let bundle = Bundle::open(&dir).unwrap();
            let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
            Engine::for_test(&paths)
                .apply_consented(&plan, &accept_all_hard(&plan))
                .unwrap();
        }
        let consumer_dir = make_schema2_bundle(&root, "consumer", &[], |m| {
            m["class"] = json!("runtime");
            m["relations"] = json!({
                "provides": [],
                "requires": [{"name": "scourge.test.cap", "version": 1}]
            });
        });
        let consumer = Bundle::open(&consumer_dir).unwrap();
        let plan = build_plan(&consumer, &tiny_gates(), &paths, None).unwrap();
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        Engine::for_test(&paths).remove("provider1").unwrap();
        let err = Engine::for_test(&paths).remove("provider2").unwrap_err();
        assert!(
            format!("{err:#}").contains("required by installed package consumer"),
            "{err:#}"
        );
        Engine::for_test(&paths).remove("consumer").unwrap();
        Engine::for_test(&paths).remove("provider2").unwrap();
    }

    #[test]
    fn schema2_scope_violation_fails_closed() {
        let root = unique("scope");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let bundle_dir = make_schema2_bundle(&root, "demo2", &[("/opt/demo/x", b"x")], |_| {});
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("may not write"), "{err:#}");
    }

    #[test]
    fn vendor_copy_reads_hash_gated_vendor_source() {
        let root = unique("vendor-copy");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        fs::create_dir_all(root.join("usr/bin")).unwrap();
        let vendor = b"vendor-bytes";
        fs::write(root.join("usr/bin/dbus-send"), vendor).unwrap();
        let destination = "/rw_data/demo/bin/CANService";
        let bundle_dir = make_schema2_bundle(&root, "demo", &[], |m| {
            m["class"] = json!("mod");
            m["scope"] = json!("system");
            m["system_changes"] = json!([{
                "kind": "vendor-copy",
                "source": "/usr/bin/dbus-send",
                "destination": destination,
                "sha256": sha256_bytes(vendor),
                "mode": 493
            }]);
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        assert!(plan.warnings.iter().any(|w| w.family == "vendor-copy" && w.accept_required));
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        assert_eq!(
            fs::read(root.join(destination.trim_start_matches('/'))).unwrap(),
            vendor
        );
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(root.join(destination.trim_start_matches('/')))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
    }

    #[test]
    fn system_change_host_files_and_prior_gates() {
        let _env = crate::test_env::Env::no_systemd();
        let root = unique("host-gate");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let source = "/rw_data/demo/Page.qml";
        let bundle_dir = make_schema2_bundle(&root, "demo", &[(source, b"page")], |m| {
            m["class"] = json!("mod");
            m["scope"] = json!("system");
            m["system_changes"] = json!([{
                "kind": "qml-replace",
                "source": source,
                "destination": "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
            }]);
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("HomeScreen host QML"), "{err:#}");

        let old = "/rw_data/demo/old.bin";
        fs::create_dir_all(root.join("rw_data/demo")).unwrap();
        fs::write(root.join("rw_data/demo/old.bin"), b"legacy").unwrap();
        let bundle_dir = make_schema2_bundle(&root, "demo", &[], |m| {
            m["class"] = json!("mod");
            m["scope"] = json!("system");
            m["system_changes"] = json!([{
                "kind": "file-retire", "path": old, "reason": "test",
                "sha256": sha256_bytes(b"legacy")
            }]);
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let retire = plan
            .warnings
            .iter()
            .find(|w| w.family == "file-retire")
            .expect("h1 warning");
        assert!(retire.h1);
        fs::write(root.join("rw_data/demo/old.bin"), b"changed").unwrap();
        let err = Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap_err();
        assert!(format!("{err:#}").contains("changed during the transaction"), "{err:#}");
        assert!(root.join("rw_data/demo/old.bin").exists());
    }

    #[test]
    fn schema2_relations_ranges_replaces_and_conflicts() {
        let root = unique("relations");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let old_file = "/app/share/scourge/packages/old/bin/old";
        let old_host = root.join(old_file.trim_start_matches('/'));
        fs::create_dir_all(old_host.parent().unwrap()).unwrap();
        fs::write(&old_host, b"old").unwrap();
        installed_receipt(
            "old",
            "1.2.0",
            "scourge.old",
            &[(old_file, b"old")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .save(&paths)
        .unwrap();
        installed_receipt(
            "core",
            "2.0.0",
            "scourge.core",
            &[],
            vec![Capability { name: "scourge.core".into(), version: 2, range: None }],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .save(&paths)
        .unwrap();

        let bundle_dir = make_schema2_bundle(&root, "demo3", &[], |m| {
            m["relations"] = json!({
                "requires": [{"name": "scourge.core", "range": ">=2.0.0"}],
                "replaces": [{"id": "old", "range": ">=1.0.0"}]
            });
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        assert!(plan.warnings.iter().any(|w| w.family == "replaces-installed"));
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        assert!(!root.join(old_file.trim_start_matches('/')).exists());
        assert!(Installed::load(&paths, "old").unwrap().is_none());
        assert!(Installed::load(&paths, "demo3").unwrap().is_some());

        let bundle_dir = make_schema2_bundle(&root, "demo4", &[], |m| {
            m["relations"] = json!({
                "requires": [{"name": "scourge.core", "range": ">=3.0.0"}]
            });
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("missing required capability"), "{err:#}");

        let bundle_dir = make_schema2_bundle(&root, "demo5", &[], |m| {
            m["relations"] = json!({
                "conflicts": [{"name": "core", "kind": "package", "range": ">=2.0.0", "severity": "hard"}]
            });
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("exclusive conflict"), "{err:#}");
    }

    #[test]
    fn schema2_lineage_unknown_file_and_tile_conflicts() {
        let root = unique("identity");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let old_file = "/app/share/scourge/packages/demo6/bin/demo";
        let old_host = root.join(old_file.trim_start_matches('/'));
        fs::create_dir_all(old_host.parent().unwrap()).unwrap();
        fs::write(&old_host, b"old").unwrap();
        installed_receipt(
            "demo6",
            "0.9.0",
            "scourge.other",
            &[
                (old_file, b"old"),
                ("/app/share/scourge/packages/demo6/extra", b"extra"),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec!["demo6"],
        )
        .save(&paths)
        .unwrap();
        let bundle_dir = make_schema2_bundle(&root, "demo6", &[(old_file, b"new")], |m| {
            m["files"][0]["prior"] = json!({"kind": "installed"});
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("lineage mismatch"), "{err:#}");

        let mut receipt = Installed::load(&paths, "demo6").unwrap().unwrap();
        receipt.lineage = "scourge.demo6".into();
        receipt.save(&paths).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("unknown extra managed file"), "{err:#}");

        installed_receipt(
            "other",
            "1.0.0",
            "scourge.other",
            &[],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec!["demo6"],
        )
        .save(&paths)
        .unwrap();
        let tile = "/app/share/scourge/packages/demo7/Tile.qml";
        let bundle_dir = make_schema2_bundle(&root, "demo7", &[(tile, b"t")], |m| {
            m["ui"] = json!({"tiles": [{
                "tile_id": "demo6", "order": 1, "display_name": "Demo",
                "tile_qml": tile,
                "page_qml": tile,
                "icon": tile
            }]});
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("tile id demo6"), "{err:#}");
    }

    #[test]
    fn schema2_adoption_and_unsupported_changes_fail_closed_contributions_plan() {
        let root = unique("refusals");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let bundle_dir = make_schema2_bundle(&root, "demo", &[], |m| {
            m["adopt"] = json!({"legacy_id": "legacy", "inventory_path": "/rw_data/legacy"});
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("adoption"), "{err:#}");

        let bundle_dir = make_schema2_bundle(
            &root,
            "demo",
            &[("/etc/systemd/system/demo.service", b"unit")],
            |m| {
            m["services"] = json!([{"unit": "demo.service", "enable": true}]);
            m["ui"] = json!({"contributions": [{
                "contract": "ui.contributions@1",
                "schema": 1,
                "host": "tweaks",
                "host_abi": "ui.host.tweaks@1",
                "package": "demo",
                "type": "control",
                "controls": [{
                    "id": "demo",
                    "kind": "toggle",
                    "title": "Demo",
                    "order": 1,
                    "default": true,
                    "apply": {"kind": "http", "service": "demo"}
                }]
            }]});
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        assert_eq!(plan.contributions.len(), 1);
        assert_eq!(plan.contributions[0].controls[0].id, "demo");

        let no_service = make_schema2_bundle(&root, "demo-nosvc", &[], |m| {
            m["ui"] = json!({"contributions": [{
                "contract": "ui.contributions@1",
                "schema": 1,
                "host": "tweaks",
                "host_abi": "ui.host.tweaks@1",
                "package": "demo-nosvc",
                "type": "control",
                "controls": [{
                    "id": "demo-nosvc",
                    "kind": "toggle",
                    "title": "Demo",
                    "order": 1,
                    "default": true,
                    "apply": {"kind": "http", "service": "demo-nosvc"}
                }]
            }]});
        });
        let bundle = Bundle::open(&no_service).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(
            format!("{err:#}").contains("not an installed service package"),
            "{err:#}"
        );

        let bundle_dir = make_schema2_bundle(&root, "demo", &[], |m| {
            m["class"] = json!("mod");
            m["scope"] = json!("system");
            m["system_changes"] = json!([{"kind": "account-ensure", "name": "demo"}]);
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("account-ensure"), "{err:#}");
        assert!(format!("{err:#}").contains("not implemented"), "{err:#}");
    }

    #[test]
    fn replacing_and_removing_restores_the_replaced_receipt_and_file() {
        let _env = crate::test_env::Env::no_systemd();
        let root = unique("replace-remove");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let old_destination = "/rw_data/old/file";
        let new_destination = "/rw_data/new/file";
        let old_bundle = make_schema2_bundle(&root, "old", &[(old_destination, b"old")], |_| {});
        let old = Bundle::open(&old_bundle).unwrap();
        let old_plan = build_plan(&old, &tiny_gates(), &paths, None).unwrap();
        Engine::for_test(&paths)
            .apply_consented(&old_plan, &accept_all_hard(&old_plan))
            .unwrap();

        let new_bundle = make_schema2_bundle(&root, "new", &[(new_destination, b"new")], |m| {
            m["relations"] = json!({"replaces": [{"id": "old", "range": ">=1.0.0"}]});
        });
        let new = Bundle::open(&new_bundle).unwrap();
        let new_plan = build_plan(&new, &tiny_gates(), &paths, None).unwrap();
        Engine::for_test(&paths)
            .apply_consented(&new_plan, &accept_all_hard(&new_plan))
            .unwrap();
        assert!(Installed::load(&paths, "old").unwrap().is_none());
        let receipt = Installed::load(&paths, "new").unwrap().unwrap();
        assert_eq!(receipt.replaced_receipts.len(), 1);
        assert_eq!(fs::read(root.join(new_destination.trim_start_matches('/'))).unwrap(), b"new");
        Engine::for_test(&paths).remove("new").unwrap();
        assert!(Installed::load(&paths, "new").unwrap().is_none());
        let restored = Installed::load(&paths, "old").unwrap().unwrap();
        assert_eq!(restored.id, "old");
        assert_eq!(fs::read(root.join(old_destination.trim_start_matches('/'))).unwrap(), b"old");
    }

    #[test]
    fn replaces_range_mismatch_and_soft_conflict_are_explicit() {
        let root = unique("replace-range");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        installed_receipt(
            "old",
            "1.2.0",
            "scourge.old",
            &[],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .save(&paths)
        .unwrap();
        installed_receipt(
            "core",
            "2.0.0",
            "scourge.core",
            &[],
            vec![Capability { name: "scourge.core".into(), version: 2, range: None }],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .save(&paths)
        .unwrap();

        let bundle_dir = make_schema2_bundle(&root, "demo9", &[], |m| {
            m["relations"] = json!({"replaces": [{"id": "old", "range": ">=2.0.0"}]});
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("does not match"), "{err:#}");

        let bundle_dir = make_schema2_bundle(&root, "demo9", &[], |m| {
            m["relations"] = json!({"conflicts": [{
                "name": "core", "kind": "package", "range": ">=2.0.0", "severity": "soft"
            }]});
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        assert!(plan.warnings.iter().any(|w| w.family == "conflict-soft"));
    }

    #[test]
    fn preserve_and_replace_requires_the_declared_vendor_prior() {
        let root = unique("preserve");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        fs::create_dir_all(root.join("app/bin")).unwrap();
        fs::write(root.join("app/bin/VendorWrapper"), b"vendor").unwrap();
        let source = "/rw_data/demo/bin/wrapper";
        let bundle_dir = make_schema2_bundle(&root, "demo", &[(source, b"replacement")], |m| {
            m["class"] = json!("mod");
            m["scope"] = json!("system");
            m["system_changes"] = json!([{
                "kind": "preserve-and-replace",
                "source": source,
                "destination": "/app/bin/VendorWrapper",
                "sha256": sha256_bytes(b"wrong")
            }]);
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("unexpected bytes"), "{err:#}");
    }

    #[test]
    fn unsigned_bundle_is_h1_and_needs_typed_confirmation() {
        let root = unique("unsigned-h1");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let bundle_dir = make_schema2_bundle(
            &root,
            "unsigned-demo",
            &[("/app/share/scourge/packages/unsigned-demo/x", b"x")],
            |_| {},
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let warning = plan
            .warnings
            .iter()
            .find(|w| w.family == "unsigned-bundle")
            .expect("unsigned warning");
        assert!(warning.h1);
        assert!(warning.accept_required);

        let mut consent = accept_all_hard(&plan);
        consent.confirm_h1 = false;
        let err = Engine::for_test(&paths)
            .apply_consented(&plan, &consent)
            .unwrap_err();
        assert!(format!("{err:#}").contains("typed confirmation"), "{err:#}");
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
    }

    #[test]
    fn root_mode_is_a_h1_warning() {
        let root = unique("root-mode");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        crate::state::Config {
            package_mode: "root".into(),
            ..crate::state::Config::default()
        }
        .save(&paths)
        .unwrap();
        let bundle_dir = make_schema2_bundle(
            &root,
            "root-demo",
            &[("/app/share/scourge/packages/root-demo/x", b"x")],
            |_| {},
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let warning = plan
            .warnings
            .iter()
            .find(|w| w.family == "root-mode")
            .expect("root mode warning");
        assert!(warning.h1);
        assert!(warning.accept_required);
    }

    #[test]
    fn schema1_unsigned_bundle_is_h1_and_requires_confirmation() {
        let root = unique("schema1-unsigned");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let destination = "/etc/legacy.conf";
        let bundle_dir = make_bundle(
            &root,
            "legacy",
            false,
            true,
            &[(destination, b"v1", None)],
            &[],
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let warning = plan
            .warnings
            .iter()
            .find(|w| w.family == "unsigned-bundle")
            .expect("schema 1 lost the unsigned H1");
        assert!(warning.h1);
        assert!(warning.accept_required);

        // The ID alone is not consent: the H1 needs `confirm_h1` too.
        let mut no_typed = accept_all_hard(&plan);
        no_typed.confirm_h1 = false;
        let err = Engine::for_test(&paths)
            .apply_consented(&plan, &no_typed)
            .unwrap_err();
        assert!(
            format!("{err:#}").contains("requires typed confirmation"),
            "{err:#}"
        );
        assert!(!root.join(destination.trim_start_matches('/')).exists());

        let receipt = Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        assert_eq!(receipt.status, "ok");
        assert_eq!(receipt.trust, "unsigned");
        assert_eq!(
            fs::read_to_string(root.join(destination.trim_start_matches('/'))).unwrap(),
            "v1"
        );
    }

    #[test]
    fn schema1_root_mode_is_a_h1_warning() {
        let root = unique("schema1-root");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        crate::state::Config {
            package_mode: "root".into(),
            ..crate::state::Config::default()
        }
        .save(&paths)
        .unwrap();
        let bundle_dir = make_bundle(
            &root,
            "legacy-root",
            false,
            true,
            &[("/etc/legacy-root.conf", b"x", None)],
            &[],
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let warning = plan
            .warnings
            .iter()
            .find(|w| w.family == "root-mode")
            .expect("schema 1 lost the root-mode H1");
        assert!(warning.h1);
        assert!(warning.accept_required);
    }

    #[test]
    fn repo_trust_is_still_unsigned_for_the_h1() {
        let root = unique("repo-trust");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let bundle_dir = make_bundle(
            &root,
            "repo-trust-demo",
            false,
            true,
            &[("/etc/repo-trust.conf", b"x", None)],
            &[],
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        for trust in ["unsigned", "repo-trust", "unsigned:repo-trust"] {
            let plan = build_plan_with(&bundle, &tiny_gates(), &paths, None, trust, None).unwrap();
            let warning = plan
                .warnings
                .iter()
                .find(|w| w.family == "unsigned-bundle")
                .unwrap_or_else(|| panic!("trust {trust:?} suppressed the unsigned H1"));
            assert!(warning.h1, "trust {trust:?} lost the H1");
            assert!(plan.hard_warning_ids().contains(&warning.id));
            let mut consent = accept_all_hard(&plan);
            consent.accepted_warnings.clear();
            consent.accepted_warning_ids.clear();
            let err = Engine::for_test(&paths)
                .apply_consented(&plan, &consent)
                .unwrap_err();
            assert!(
                format!("{err:#}").contains("must be accepted"),
                "trust {trust:?}: {err:#}"
            );
        }
        let signed = build_plan_with(&bundle, &tiny_gates(), &paths, None, "signed:owner", None).unwrap();
        assert!(!signed
            .warnings
            .iter()
            .any(|w| w.family == "unsigned-bundle"));
    }

    #[test]
    fn consent_fingerprint_covers_the_schema() {
        let root = unique("consent-schema");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let bundle_dir = make_schema2_bundle(
            &root,
            "conspkg",
            &[("/app/share/scourge/packages/conspkg/f", b"x")],
            |_| {},
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan =
            build_plan_with(&bundle, &tiny_gates(), &paths, None, "signed:owner-key", None).unwrap();
        let signed_fp = plan.consent_fp.clone();
        assert!(!plan
            .warnings
            .iter()
            .any(|w| w.family == "unsigned-bundle"));
        // `schema` is hashed through the canonical plan, so a schema change
        // expires consent without a consent-format bump.
        let mut altered = plan.clone();
        altered.schema = 1;
        altered.reseal(&paths).unwrap();
        assert_ne!(altered.consent_fp, signed_fp);
        assert_ne!(altered.plan_sha256, plan.plan_sha256);
    }

    #[test]
    fn schema1_rejects_relations_and_contributions() {
        let root = unique("schema1-reject");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        for (key, value, expected) in [
            (
                "relations",
                json!({"provides": [], "conflicts": [], "replaces": []}),
                "schema 1 manifest may not declare the schema-2 field `relations`",
            ),
            (
                "ui",
                json!({"contributions": [{
                    "contract": "ui.contributions@1",
                    "schema": 1,
                    "host": "tweaks",
                    "host_abi": "ui.host.tweaks@1",
                    "package": "legacy",
                    "type": "control",
                    "controls": []
                }]}),
                "schema 1 manifest may not declare the schema-2 field `ui`",
            ),
        ] {
            let bundle_dir = make_bundle(
                &root,
                "legacy",
                false,
                true,
                &[("/etc/legacy-reject.conf", b"x", None)],
                &[],
            );
            let manifest_path = bundle_dir.join("manifest.json");
            let mut manifest: serde_json::Value =
                serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
            manifest[key] = value;
            fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
            let err = Bundle::open(&bundle_dir).unwrap_err();
            assert!(format!("{err:#}").contains(expected), "{key}: {err:#}");
        }
    }

    #[test]
    fn stale_plan_is_rejected_after_state_change() {
        let root = unique("stale");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let bundle_dir = make_schema2_bundle(
            &root,
            "demo8",
            &[("/app/share/scourge/packages/demo8/x", b"x")],
            |_| {},
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        paths.bump_registry_rev().unwrap();
        let err = Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap_err();
        assert!(is_stale_plan(&err), "{err:#}");
    }

    fn fake_systemctl(root: &Path, restart_fails: bool) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let log = root.join("systemctl.log");
        let failed_flag = root.join("fake-systemctl-restart-failed");
        let script = root.join("fake-systemctl");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$@\" >> \"{}\"\ncase \"$1\" in\n  is-enabled) exit 0 ;;\n  is-active) if [ -f \"{}\" ]; then exit 1; else exit 0; fi ;;\n  restart) touch \"{}\"; exit {} ;;\n  *) exit 0 ;;\nesac\n",
                log.display(),
                failed_flag.display(),
                failed_flag.display(),
                if restart_fails { 1 } else { 0 }
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    /// A stateful removal fake: `is-active` follows a marker file, `stop`
    /// clears it when asked, and every call is logged. `enable`/`disable` are
    /// logged but never touch the wants tree, so a stray one is visible.
    fn removal_systemctl(root: &Path, active: bool, stop_works: bool) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script = root.join("removal-systemctl");
        let state = root.join("removal-active");
        let log = root.join("removal-systemctl.log");
        if active {
            fs::write(&state, b"").unwrap();
        } else {
            let _ = fs::remove_file(&state);
        }
        let stop = if stop_works {
            format!("rm -f \"{}\"", state.display())
        } else {
            ":".to_string()
        };
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$*\" >> \"{log}\"\ncase \"$1\" in\n  is-active) if [ -f \"{state}\" ]; then echo active; exit 0; else echo inactive; exit 3; fi ;;\n  is-enabled) exit 1 ;;\n  daemon-reload) exit 0 ;;\n  --no-block) case \"$2\" in start) touch \"{state}\"; exit 0;; stop) {stop}; exit 0;; esac ;;\n  stop) {stop}; exit 0 ;;\n  enable|disable) exit 0 ;;\n  start|restart) touch \"{state}\"; exit 0 ;;\n  *) exit 0 ;;\nesac\n",
                log = log.display(),
                state = state.display(),
                stop = stop
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    /// A removal fake with explicit vendor-state and probe-failure modes.
    fn removal_systemctl_mode(root: &Path, mode: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script = root.join(format!("removal-systemctl-{mode}"));
        let body = r#"#!/bin/sh
echo "$*" >> "__ROOT__/removal-systemctl.log"
case "$1" in
  is-enabled) exit 1 ;;
  is-active)
    case "__MODE__" in
      hang-capture) sleep 5;;
      stop-probe-hang)
        if [ -f "__ROOT__/removal-stop-attempted" ]; then sleep 5; fi;;
    esac
    case "__MODE__" in
      unknown) echo unknown; exit 3;;
      empty) echo ""; exit 3;;
    esac
    if [ -f "__ROOT__/removal-active" ]; then
      echo active
      exit 0
    fi
    echo inactive
    exit 3
    ;;
  daemon-reload) exit 0 ;;
  --no-block)
    case "$2" in
      start) touch "__ROOT__/removal-active"; exit 0;;
      stop)
        case "__MODE__" in
          stop-probe-hang) touch "__ROOT__/removal-stop-attempted";;
        esac
        rm -f "__ROOT__/removal-active"
        exit 0;;
    esac
    ;;
  stop) rm -f "__ROOT__/removal-active"; exit 0 ;;
  start|restart) touch "__ROOT__/removal-active"; exit 0 ;;
  enable|disable) exit 0 ;;
  *) exit 0 ;;
esac
exit 0
"#;
        let body = body
            .replace("__ROOT__", &root.to_string_lossy())
            .replace("__MODE__", mode);
        fs::write(&script, body).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        if matches!(mode, "unknown" | "empty") {
            let _ = fs::remove_file(root.join("removal-active"));
        } else {
            fs::write(root.join("removal-active"), b"").unwrap();
        }
        script
    }

    fn removal_engine<'a>(
        paths: &'a Paths,
        script: PathBuf,
        confirm_ms: u64,
    ) -> Engine<'a> {
        Engine {
            paths,
            no_systemd: false,
            systemctl: script,
            remove_confirm: Duration::from_millis(confirm_ms),
            guard: None,
        }
    }

    fn seed_service_state(paths: &Paths, id: &str) {
        paths.ensure_dirs().unwrap();
        fs::write(
            paths.service_state_dir().join(format!("{id}.json")),
            br#"{"format":"scourge-service-state-v1","id":"test"}"#,
        )
        .unwrap();
    }

    fn service_bundle(root: &Path, start: &str) -> Bundle {
        let unit = "/etc/systemd/system/demo.service";
        let dest = "/app/share/scourge/packages/demo/bin/demo";
        let dir = make_schema2_bundle(root, "demo", &[(unit, b"unit"), (dest, b"bin")], |m| {
            m["services"] = json!([{
                "unit": "demo.service", "enable": true, "start": start
            }]);
        });
        Bundle::open(&dir).unwrap()
    }

    #[test]
    fn runtime_service_grant_roundtrips_install_and_flag_only_reapply() {
        let root = unique("runtime-grant");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "/etc/systemd/system/demo.service";
        let binary = "/app/share/scourge/packages/demo/bin/demo";

        let v1 = make_schema2_bundle(&root, "demo", &[(unit, b"unit"), (binary, b"v1")], |m| {
            m["services"] = json!([{
                "unit": "demo.service", "enable": false, "runtime_control": true
            }]);
        });
        let bundle = Bundle::open(&v1).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let engine = Engine::for_test(&paths);
        engine.apply_consented(&plan, &accept_all_hard(&plan)).unwrap();

        let installed = Installed::load(&paths, "demo").unwrap().unwrap();
        assert_eq!(installed.services, vec!["demo.service".to_string()]);
        assert_eq!(installed.service_specs.len(), 1);
        assert!(installed.service_specs[0].runtime_control);
        assert!(installed.runtime_control_granted("demo", "demo.service"));
        let raw: serde_json::Value = serde_json::from_slice(
            &fs::read(paths.installed_path("demo").unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(raw["service_specs"][0]["runtime_control"], true);

        // Removable reapply: `retain` merges the previous file inventory, so
        // `receipt_files` is non-empty and this takes the normal install path
        // (the version bump to 1.1.0 proves it). The grant is still refreshed
        // from the plan.
        let v2 = make_schema2_bundle(&root, "demo", &[(unit, b"unit"), (binary, b"v1")], |m| {
            m["version"] = json!("1.1.0");
            m["services"] = json!([{
                "unit": "demo.service", "enable": false
            }]);
        });
        let bundle = Bundle::open(&v2).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        assert!(plan.mutations.is_empty(), "{:?}", plan.mutations);
        let receipt = engine
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        assert!(receipt.changed.is_empty(), "{:?}", receipt.changed);

        let installed = Installed::load(&paths, "demo").unwrap().unwrap();
        assert_eq!(installed.version, "1.1.0");
        assert_eq!(installed.service_specs.len(), 1);
        assert!(!installed.service_specs[0].runtime_control);
        assert!(!installed.runtime_control_granted("demo", "demo.service"));
        let raw: serde_json::Value = serde_json::from_slice(
            &fs::read(paths.installed_path("demo").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(
            raw["service_specs"][0].get("runtime_control").is_none(),
            "the revoked grant serializes as the serde default"
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn runtime_service_grant_refreshes_on_the_non_removable_early_return() {
        let root = unique("runtime-grant-protected");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "/etc/systemd/system/demo-protected.service";
        let binary = "/app/share/scourge/packages/demo-protected/bin/demo";

        let v1 = make_schema2_bundle(
            &root,
            "demo-protected",
            &[(unit, b"unit"), (binary, b"v1")],
            |m| {
                m["removable"] = json!(false);
                m["services"] = json!([{
                    "unit": "demo-protected.service",
                    "enable": false,
                    "runtime_control": true
                }]);
            },
        );
        let bundle = Bundle::open(&v1).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        assert!(!plan.removable);
        let engine = Engine::for_test(&paths);
        engine.apply_consented(&plan, &accept_all_hard(&plan)).unwrap();

        let installed = Installed::load(&paths, "demo-protected").unwrap().unwrap();
        assert_eq!(installed.version, "1.0.0");
        assert_eq!(installed.files.len(), 2);
        assert_eq!(installed.services, vec!["demo-protected.service".to_string()]);
        assert!(installed.runtime_control_granted("demo-protected", "demo-protected.service"));
        let first_manifest = installed.manifest_sha256.clone();

        // Non-removable reapply: `retain` is false, so the previous inventory
        // is not merged and `receipt_files` stays empty when the bytes are
        // already present. This is the early-return branch.
        let v2 = make_schema2_bundle(
            &root,
            "demo-protected",
            &[(unit, b"unit"), (binary, b"v1")],
            |m| {
                m["removable"] = json!(false);
                m["version"] = json!("1.1.0");
                m["services"] = json!([{
                    "unit": "demo-protected.service",
                    "enable": false
                }]);
            },
        );
        let bundle = Bundle::open(&v2).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        assert!(!plan.removable);
        assert!(plan.mutations.is_empty(), "{:?}", plan.mutations);
        let receipt = engine
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        assert!(receipt.changed.is_empty(), "{:?}", receipt.changed);

        let installed = Installed::load(&paths, "demo-protected").unwrap().unwrap();
        // The early return refreshes the grant but not the identity fields, so
        // the installed version/manifest hash stay at their v1 values.
        assert_eq!(installed.version, "1.0.0");
        assert_eq!(installed.manifest_sha256, first_manifest);
        assert_eq!(installed.files.len(), 2);
        assert_eq!(installed.services, vec!["demo-protected.service".to_string()]);
        assert_eq!(installed.service_specs.len(), 1);
        assert!(!installed.service_specs[0].runtime_control);
        assert!(!installed.runtime_control_granted("demo-protected", "demo-protected.service"));
        let raw: serde_json::Value = serde_json::from_slice(
            &fs::read(paths.installed_path("demo-protected").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(
            raw["service_specs"][0].get("runtime_control").is_none(),
            "the revoked grant serializes as the serde default"
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn upgrade_keeps_original_backups_and_unchanged_inventory() {
        let root = unique("retain");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let a = "/app/share/scourge/packages/demo/a";
        let b = "/app/share/scourge/packages/demo/b";
        write_rel(&root, a, b"stock-a");
        write_rel(&root, b, b"stock-b");

        let bundle_dir = make_schema2_bundle(
            &root,
            "demo",
            &[(a, b"v1-a"), (b, b"v1-b")],
            |m| {
                m["files"][0]["prior"] =
                    json!({"kind": "sha256", "value": sha256_bytes(b"stock-a")});
                m["files"][1]["prior"] =
                    json!({"kind": "sha256", "value": sha256_bytes(b"stock-b")});
            },
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let engine = Engine::for_test(&paths);
        engine.apply_consented(&plan, &accept_all_hard(&plan)).unwrap();
        let first = Installed::load(&paths, "demo").unwrap().unwrap();
        let first_a = first
            .files
            .iter()
            .find(|file| file.destination == a)
            .and_then(|file| file.backup.clone())
            .expect("first backup");
        let first_dir = Path::new(&first_a).parent().unwrap().to_path_buf();
        assert_eq!(fs::read(&first_a).unwrap(), b"stock-a");

        let bundle_dir = make_schema2_bundle(
            &root,
            "demo",
            &[(a, b"v2-a"), (b, b"v1-b")],
            |m| {
                m["files"][0]["prior"] =
                    json!({"kind": "sha256", "value": sha256_bytes(b"v1-a")});
                m["files"][1]["prior"] =
                    json!({"kind": "sha256", "value": sha256_bytes(b"v1-b")});
            },
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        engine.apply_consented(&plan, &accept_all_hard(&plan)).unwrap();
        let second = Installed::load(&paths, "demo").unwrap().unwrap();
        assert_eq!(second.files.len(), 2, "unchanged file dropped: {:?}", second.files);
        for destination in [a, b] {
            let record = second
                .files
                .iter()
                .find(|file| file.destination == destination)
                .unwrap();
            let backup = record.backup.as_deref().expect("original backup");
            assert!(
                Path::new(backup).starts_with(&first_dir),
                "{destination}: {backup} is not the original restore point"
            );
        }
        assert!(first_dir.is_dir(), "referenced backup directory was pruned");

        engine.remove("demo").unwrap();
        assert_eq!(fs::read(root.join(a.trim_start_matches('/'))).unwrap(), b"stock-a");
        assert_eq!(fs::read(root.join(b.trim_start_matches('/'))).unwrap(), b"stock-b");
    }

    /// A migration keeps its snapshot under the package's own backup tree, and
    /// the retained legacy receipt names it. Pruning after a later transaction
    /// must keep it: it is a restore point, not transaction scratch.
    #[test]
    fn pruning_keeps_a_snapshot_the_receipt_still_names() {
        let root = unique("prune-migration");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let mut receipt = installed_receipt(
            "demo",
            "1.0.0",
            "scourge.demo",
            &[],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let snapshot = paths
            .backup_txn_dir("demo", "migrate-txn")
            .unwrap()
            .join("migration");
        fs::create_dir_all(&snapshot).unwrap();
        fs::write(snapshot.join("snapshot.json"), b"{}\n").unwrap();
        let scratch = paths.backup_txn_dir("demo", "old-txn").unwrap();
        fs::create_dir_all(&scratch).unwrap();
        fs::write(scratch.join("file"), b"scratch").unwrap();
        receipt.migration = Some(crate::state::MigrationRecord {
            id: "demo".into(),
            legacy_id: "demo.legacy".into(),
            set_id: "s2-demo".into(),
            catalog_sha256: "a".repeat(64),
            snapshot: snapshot.to_string_lossy().to_string(),
            host_qml: Vec::new(),
            service_probe: None,
        });
        let mut legacy = installed_receipt(
            "demo.legacy",
            "s2-demo",
            "scourge.legacy.demo",
            &[],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        legacy.provenance = "legacy-adopted".into();
        legacy.legacy_id = "demo.legacy".into();
        legacy.adoption_backup = Some(snapshot.to_string_lossy().to_string());
        receipt.replaced_receipts = vec![legacy];
        receipt.save(&paths).unwrap();

        prune_package_backups(&paths, "demo", "current-txn", &[]).unwrap();

        assert!(
            snapshot.is_dir(),
            "the referenced migration snapshot was pruned"
        );
        assert!(!scratch.exists(), "an unreferenced transaction backup survived");
    }

    /// A receipt that cannot be read is not a receipt with no references. An
    /// empty keep set would delete the migration snapshot the live receipt still
    /// names, so the prune is skipped and the caller says why.
    #[test]
    fn pruning_is_skipped_when_the_receipt_cannot_be_read() {
        let root = unique("prune-unreadable-receipt");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let mut receipt = installed_receipt(
            "demo",
            "1.0.0",
            "scourge.demo",
            &[],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let snapshot = paths
            .backup_txn_dir("demo", "migrate-txn")
            .unwrap()
            .join("migration");
        fs::create_dir_all(&snapshot).unwrap();
        fs::write(snapshot.join("snapshot.json"), b"{}\n").unwrap();
        receipt.migration = Some(crate::state::MigrationRecord {
            id: "demo".into(),
            legacy_id: "demo.legacy".into(),
            set_id: "s2-demo".into(),
            catalog_sha256: "a".repeat(64),
            snapshot: snapshot.to_string_lossy().to_string(),
            host_qml: Vec::new(),
            service_probe: None,
        });
        receipt.save(&paths).unwrap();

        // A directory where the receipt document belongs: the path exists, the
        // receipt does not read.
        let path = paths.installed_path("demo").unwrap();
        fs::remove_file(&path).unwrap();
        fs::create_dir_all(path.join("not-a-receipt")).unwrap();

        let error = prune_package_backups(&paths, "demo", "current-txn", &[])
            .expect_err("an unreadable receipt is not an empty one");
        assert!(format!("{error:#}").contains("were not pruned"), "{error:#}");
        assert!(
            snapshot.is_dir(),
            "the snapshot a live receipt names was pruned by a fallback"
        );
    }

    /// The removal helper prunes the removed package's own backup tree against
    /// the receipts it restored. A migration snapshot is the only copy of the
    /// patched host QML, so it survives while any receipt still names it —
    /// including the removed package's own record.
    #[test]
    fn pruning_after_removal_keeps_a_snapshot_a_receipt_names() {
        let root = unique("prune-removed-migration");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let mut receipt = installed_receipt(
            "demo",
            "1.0.0",
            "scourge.demo",
            &[],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let snapshot = paths
            .backup_txn_dir("demo", "migrate-txn")
            .unwrap()
            .join("migration");
        fs::create_dir_all(&snapshot).unwrap();
        fs::write(snapshot.join("snapshot.json"), b"{}\n").unwrap();
        let scratch = paths.backup_txn_dir("demo", "old-txn").unwrap();
        fs::create_dir_all(&scratch).unwrap();
        fs::write(scratch.join("file"), b"scratch").unwrap();
        receipt.migration = Some(crate::state::MigrationRecord {
            id: "demo".into(),
            legacy_id: "demo.legacy".into(),
            set_id: "s2-demo".into(),
            catalog_sha256: "a".repeat(64),
            snapshot: snapshot.to_string_lossy().to_string(),
            host_qml: Vec::new(),
            service_probe: None,
        });
        receipt.save(&paths).unwrap();

        prune_removed_backups(&paths, "demo", &[receipt.clone()]);

        assert!(
            snapshot.is_dir(),
            "the migration snapshot a receipt named was pruned"
        );
        assert!(!scratch.exists(), "an unreferenced transaction backup survived");
        assert!(
            receipt.backup_references().iter().any(|path| Path::new(path) == snapshot),
            "the migration snapshot is not a backup reference"
        );
    }

    #[test]
    fn removing_a_replacement_restores_the_old_service_state() {
        let _env = crate::test_env::Env::no_systemd();
        let root = unique("replace-service");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let old_file = "/app/share/scourge/packages/old/bin/old";
        write_rel(&root, old_file, b"old");
        let mut old = installed_receipt(
            "old",
            "1.0.0",
            "scourge.old",
            &[(old_file, b"old")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        old.services = vec!["old.service".into()];
        old.micom = vec!["battery.preheat".into()];
        old.save(&paths).unwrap();
        let mut policy = crate::micom::PolicyFile::default();
        policy.operations.insert(
            "battery.preheat".into(),
            crate::micom::Operation {
                argv: vec!["/bin/true".into()],
                max_args: 0,
                requires: vec!["park".into()],
                description: "test".into(),
            },
        );
        crate::micom::save(&paths, &policy).unwrap();

        let bundle_dir = make_schema2_bundle(&root, "new", &[], |m| {
            m["relations"] = json!({"replaces": [{"id": "old", "range": ">=1.0.0"}]});
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let script = root.join("stateful-systemctl");
        let active = root.join("old-active");
        let token = paths.root.join("micom/tokens/old.token");
        fs::write(&active, b"active\n").unwrap();
        // A restored service must not start before its grant token exists; the
        // fake records and rejects that ordering.
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$@\" >> \"{}\"\ncase \"$1\" in\n  start|restart) if [ \"$2\" = \"old.service\" ] && [ ! -f \"{}\" ]; then echo \"start-without-grant $2\" >> \"{}\"; exit 1; fi; touch \"{}\"; exit 0 ;;\n  stop) rm -f \"{}\"; exit 0 ;;\n  is-active) [ -f \"{}\" ] && exit 0 || exit 1 ;;\n  is-enabled) exit 0 ;;\n  *) exit 0 ;;\nesac\n",
                root.join("systemctl.log").display(),
                token.display(),
                root.join("systemctl.log").display(),
                active.display(),
                active.display(),
                active.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let engine = Engine {
            paths: &paths,
            no_systemd: false,
            systemctl: script.clone(),
            remove_confirm: Duration::from_millis(300),
            guard: None,
        };
        engine.apply_consented(&plan, &accept_all_hard(&plan)).unwrap();
        let new = Installed::load(&paths, "new").unwrap().unwrap();
        assert_eq!(new.replaced_receipts.len(), 1);
        assert_eq!(new.replaced_service_states.len(), 1);
        assert_eq!(new.replaced_service_states[0].unit, "old.service");
        let after_install = fs::read_to_string(root.join("systemctl.log")).unwrap();
        assert!(after_install.contains("stop old.service"), "{after_install}");
        assert!(after_install.contains("disable old.service"), "{after_install}");

        fs::remove_file(root.join("systemctl.log")).unwrap();
        engine.remove("new").unwrap();
        assert!(Installed::load(&paths, "old").unwrap().is_some());
        let after_remove = fs::read_to_string(root.join("systemctl.log")).unwrap();
        assert!(after_remove.contains("enable old.service"), "{after_remove}");
        assert!(after_remove.contains("start old.service"), "{after_remove}");
        let policy = crate::micom::load(&paths).unwrap();
        let restored = policy.grants.get("old").expect("restored MICOM grant");
        assert_eq!(restored.operations, vec!["battery.preheat"]);
        assert!(paths.root.join("micom/tokens/old.token").exists());
        assert!(policy.grants.get("new").is_none(), "removed package kept a grant");
    }

    #[test]
    fn partial_replaced_service_restore_keeps_pending_and_retires_on_recovery() {
        let _env = crate::test_env::Env::no_systemd();
        let root = unique("replace-partial");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let old_file = "/app/share/scourge/packages/old/bin/old";
        write_rel(&root, old_file, b"old");
        let mut old = installed_receipt(
            "old",
            "1.0.0",
            "scourge.old",
            &[(old_file, b"old")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        old.services = vec!["old.service".into(), "old2.service".into()];
        old.save(&paths).unwrap();
        for unit in ["old.service", "old2.service"] {
            fs::write(root.join(format!("active-{unit}")), b"").unwrap();
            fs::write(root.join(format!("enabled-{unit}")), b"").unwrap();
        }
        let log = root.join("systemctl.log");
        let script = root.join("two-service-systemctl");
        let fail_second = root.join("fail-second-restore");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$@\" >> \"{log}\"\ncase \"$1\" in\n  start|restart) touch \"{root}/active-$2\"; exit 0 ;;\n  stop) rm -f \"{root}/active-$2\"; exit 0 ;;\n  is-active) [ -f \"{root}/active-$3\" ] && exit 0 || exit 1 ;;\n  enable) if [ -f \"{fail}\" ] && [ \"$2\" = \"old2.service\" ]; then exit 1; fi; touch \"{root}/enabled-$2\"; exit 0 ;;\n  disable) rm -f \"{root}/enabled-$2\"; exit 0 ;;\n  is-enabled) [ -f \"{root}/enabled-$3\" ] && exit 0 || exit 1 ;;\n  *) exit 0 ;;\nesac\n",
                log = log.display(),
                root = root.display(),
                fail = fail_second.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let engine = Engine {
            paths: &paths,
            no_systemd: false,
            systemctl: script.clone(),
            remove_confirm: Duration::from_millis(300),
            guard: None,
        };
        let bundle_dir = make_schema2_bundle(&root, "new", &[], |m| {
            m["relations"] = json!({"replaces": [{"id": "old", "range": ">=1.0.0"}]});
        });
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        engine.apply_consented(&plan, &accept_all_hard(&plan)).unwrap();
        let new = Installed::load(&paths, "new").unwrap().unwrap();
        assert_eq!(
            new.replaced_service_states.len(),
            2,
            "{:?}",
            new.replaced_service_states
        );
        assert!(!root.join("active-old.service").exists());
        assert!(!root.join("enabled-old2.service").exists());

        // The owner re-enabled and started one replaced unit before removing
        // the replacement: a rollback must return it to exactly that state.
        fs::write(root.join("enabled-old2.service"), b"").unwrap();
        fs::write(root.join("active-old2.service"), b"").unwrap();

        fs::write(&fail_second, b"fail\n").unwrap();
        let err = match engine.remove("new") {
            Ok(receipt) => panic!("remove unexpectedly succeeded: {receipt:?}"),
            Err(err) => err,
        };
        let text = format!("{err:#}");
        assert!(text.contains("rollback incomplete"), "{text}");
        let pending = pending_transaction(&paths)
            .unwrap()
            .expect("a failed replaced-service restore must keep the marker");
        assert!(
            !root.join("active-old.service").exists(),
            "a half-restored replaced service was left active"
        );
        assert!(
            !root.join("enabled-old.service").exists(),
            "a half-restored replaced service was left enabled"
        );
        assert!(
            root.join("active-old2.service").exists(),
            "the failed unit lost the owner's state"
        );

        // A recovery that cannot finish the restore must keep the marker.
        assert!(engine.recover().is_err());
        assert!(pending_transaction(&paths).unwrap().is_some());

        fs::remove_file(&fail_second).unwrap();
        let out = engine.recover().unwrap();
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(!Path::new(&pending).join("pending").exists());
        assert!(Installed::load(&paths, "new").unwrap().is_some());
        assert!(!root.join("active-old.service").exists());
        assert!(
            root.join("enabled-old2.service").exists(),
            "recovery did not return the unit to its pre-removal state"
        );
        assert!(root.join("active-old2.service").exists());
    }

    #[test]
    fn rollback_reloads_the_broker_after_restoring_grants() {
        let root = unique("reload-broker");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let log = root.join("systemctl.log");
        let script = root.join("reload-systemctl");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$@\" >> \"{}\"\ncase \"$1\" in\n  is-active) exit 1 ;;\n  *) exit 0 ;;\nesac\n",
                log.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        // The broker reload is only observable through the seam, and the guard
        // keeps this fake out of other modules' service handling.
        let _env = crate::test_env::Env::with_systemctl(&script);

        let mut policy = crate::micom::PolicyFile::default();
        policy.operations.insert(
            "battery.preheat".into(),
            crate::micom::Operation {
                argv: vec!["/bin/true".into()],
                max_args: 0,
                requires: vec!["park".into()],
                description: "test".into(),
            },
        );
        crate::micom::save(&paths, &policy).unwrap();
        let destination = "/app/share/scourge/packages/battery/a";
        let v1 = make_schema2_bundle(&root, "battery", &[(destination, b"v1")], |m| {
            m["permissions"] = json!({"micom": [{
                "binary": "/bin/true", "operations": ["battery.preheat"], "reason": "test"
            }]});
        });
        let bundle = Bundle::open(&v1).unwrap();
        let engine = Engine {
            paths: &paths,
            no_systemd: false,
            systemctl: script.clone(),
            remove_confirm: Duration::from_millis(300),
            guard: None,
        };
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        engine.apply_consented(&plan, &accept_all_hard(&plan)).unwrap();
        assert!(crate::micom::load(&paths)
            .unwrap()
            .grants
            .contains_key("battery"));

        // v2 drops the MICOM request and adds a service that never becomes
        // active. Activation fails before the drop-grant revoke runs, so the
        // grant is still in place; the rollback restores state-before and has
        // to reload the broker for the policy it put back.
        fs::remove_file(&log).unwrap();
        let v2 = make_schema2_bundle(
            &root,
            "battery-v2",
            &[
                (destination, b"v2"),
                ("/etc/systemd/system/battery.service", b"unit"),
            ],
            |m| {
                m["id"] = json!("battery");
                m["version"] = json!("1.1.0");
                m["lineage"] = json!("scourge.battery");
                m["files"][0]["prior"] =
                    json!({"kind": "sha256", "value": sha256_bytes(b"v1")});
                m["files"][1]["prior"] = json!({"kind": "absent"});
                m["services"] =
                    json!([{"unit": "battery.service", "enable": true, "start": "require"}]);
            },
        );
        let bundle = Bundle::open(&v2).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let err = engine
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap_err();
        assert!(
            format!("{err:#}").contains("did not become active"),
            "{err:#}"
        );
        let policy = crate::micom::load(&paths).unwrap();
        assert!(
            policy.grants.contains_key("battery"),
            "the failed apply dropped the grant"
        );
        assert!(paths.root.join("micom/tokens/battery.token").exists());
        let text = fs::read_to_string(&log).unwrap();
        let reloads = text.matches("try-restart scourge-micomd.service").count();
        assert_eq!(
            reloads, 1,
            "expected the rollback reload and nothing else, got {reloads}: {text}"
        );
    }

    /// The other half of the grant lifecycle: a package that drops its MICOM
    /// requests on a *successful* upgrade is revoked and the broker reloads.
    #[test]
    fn dropping_micom_requests_revokes_and_reloads_the_broker() {
        let root = unique("drop-grant");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let log = root.join("systemctl.log");
        let script = root.join("drop-systemctl");
        fs::write(
            &script,
            format!("#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n", log.display()),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let _env = crate::test_env::Env::with_systemctl(&script);

        let mut policy = crate::micom::PolicyFile::default();
        policy.operations.insert(
            "battery.preheat".into(),
            crate::micom::Operation {
                argv: vec!["/bin/true".into()],
                max_args: 0,
                requires: vec!["park".into()],
                description: "test".into(),
            },
        );
        crate::micom::save(&paths, &policy).unwrap();
        let destination = "/app/share/scourge/packages/battery/a";
        let v1 = make_schema2_bundle(&root, "battery", &[(destination, b"v1")], |m| {
            m["permissions"] = json!({"micom": [{
                "binary": "/bin/true", "operations": ["battery.preheat"], "reason": "test"
            }]});
        });
        let bundle = Bundle::open(&v1).unwrap();
        let engine = Engine {
            paths: &paths,
            no_systemd: false,
            systemctl: script.clone(),
            guard: None,
            remove_confirm: Duration::from_millis(300),
        };
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        engine.apply_consented(&plan, &accept_all_hard(&plan)).unwrap();
        assert!(crate::micom::load(&paths)
            .unwrap()
            .grants
            .contains_key("battery"));

        fs::remove_file(&log).unwrap();
        let v2 = make_schema2_bundle(&root, "battery-v2", &[(destination, b"v2")], |m| {
            m["id"] = json!("battery");
            m["version"] = json!("1.1.0");
            m["lineage"] = json!("scourge.battery");
            m["files"][0]["prior"] =
                json!({"kind": "sha256", "value": sha256_bytes(b"v1")});
        });
        let bundle = Bundle::open(&v2).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        engine.apply_consented(&plan, &accept_all_hard(&plan)).unwrap();
        assert!(
            !crate::micom::load(&paths)
                .unwrap()
                .grants
                .contains_key("battery"),
            "the dropped grant is still in the policy"
        );
        assert!(!paths.root.join("micom/tokens/battery.token").exists());
        let text = fs::read_to_string(&log).unwrap();
        assert_eq!(
            text.matches("try-restart scourge-micomd.service").count(),
            1,
            "the drop-grant revoke did not reload the broker: {text}"
        );
    }

    #[test]
    fn service_require_failure_rolls_back_and_restores_prior_state() {
        let _env = crate::test_env::Env::no_systemd();
        let root = unique("svc-require");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let script = fake_systemctl(&root, true);
        let bundle = service_bundle(&root, "require");
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let engine = Engine {
            paths: &paths,
            no_systemd: false,
            systemctl: script.clone(),
            remove_confirm: Duration::from_millis(300),
            guard: None,
        };
        let err = engine
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap_err();
        assert!(format!("{err:#}").contains("did not become active"), "{err:#}");
        assert!(!root.join("app/share/scourge/packages/demo/bin/demo").exists());
        let log = fs::read_to_string(root.join("systemctl.log")).unwrap();
        assert!(log.contains("restart demo.service"), "{log}");
        assert!(log.contains("start demo.service"), "{log}");
        assert!(log.contains("enable demo.service"), "{log}");
        let receipt = crate::state::Installed::load(&paths, "demo").unwrap();
        assert!(receipt.is_none());
        // The failed transaction still records the trust decision and the
        // paired acceptance; a failure never upgrades or hides either.
        let last: Receipt =
            serde_json::from_slice(&fs::read(paths.receipts().join("last.json")).unwrap()).unwrap();
        assert_eq!(last.status, "failed");
        assert_eq!(last.trust, "unsigned");
        assert!(last
            .accepted_warnings
            .iter()
            .any(|pair| pair.code == crate::warnings::BUNDLE_UNSIGNED));
    }

    #[test]
    fn incomplete_service_restore_keeps_the_pending_marker() {
        let _env = crate::test_env::Env::no_systemd();
        use std::os::unix::fs::PermissionsExt;
        let root = unique("svc-restore-fail");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let script = root.join("fake-systemctl-restore-fail");
        fs::write(
            &script,
            "#!/bin/sh\ncase \"$1\" in\n  is-enabled) exit 0 ;;\n  is-active) exit 0 ;;\n  enable) exit 1 ;;\n  *) exit 0 ;;\nesac\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let bundle = service_bundle(&root, "require");
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let engine = Engine {
            paths: &paths,
            no_systemd: false,
            systemctl: script,
            remove_confirm: Duration::from_millis(300),
            guard: None,
        };
        let err = engine
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap_err();
        assert!(format!("{err:#}").contains("rollback incomplete"), "{err:#}");
        assert!(
            pending_transaction(&paths).unwrap().is_some(),
            "pending marker must survive an incomplete restore"
        );
        assert!(Installed::load(&paths, "demo").unwrap().is_none());
    }

    #[test]
    fn service_try_failure_is_a_soft_warning_without_rollback() {
        let root = unique("svc-try");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        let script = fake_systemctl(&root, true);
        let bundle = service_bundle(&root, "try");
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let engine = Engine {
            paths: &paths,
            no_systemd: false,
            systemctl: script,
            remove_confirm: Duration::from_millis(300),
            guard: None,
        };
        let receipt = engine
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        assert_eq!(receipt.status, "ok");
        assert!(receipt
            .soft_warnings
            .iter()
            .any(|w| w.contains("demo.service did not become active")));
        assert!(root.join("app/share/scourge/packages/demo/bin/demo").exists());
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
    }
    /// A minimal manager-installed receipt whose only file is a unit at the
    /// canonical `/etc` base. `declared` adds a `services` entry (and an
    /// `enable:false` spec) without adding any file ownership.
    fn removal_fixture(
        root: &Path,
        paths: &Paths,
        id: &str,
        unit: &str,
        declared: bool,
    ) -> Installed {
        let destination = format!("/etc/systemd/system/{unit}");
        let body = b"[Unit]\nDescription=removal\n";
        write_rel(root, &destination, body);
        let mut receipt = installed_receipt(
            id,
            "1.0.0",
            &format!("scourge.{id}"),
            &[(destination.as_str(), body)],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        if declared {
            receipt.services = vec![unit.into()];
            receipt.service_specs = vec![ServiceSpec {
                unit: unit.into(),
                enable: false,
                start: None,
                runtime_control: false,
                listen: Vec::new(),
            }];
        }
        receipt.save(paths).unwrap();
        receipt
    }

    fn seed_wants_link_at(
        root: &Path,
        base: &str,
        wants: &str,
        unit: &str,
        target: &str,
    ) -> PathBuf {
        let dir = root.join(base.trim_start_matches('/')).join(wants);
        fs::create_dir_all(&dir).unwrap();
        let link = dir.join(unit);
        // Relative to the `.wants` directory, so `exists()` follows into the
        // fixture's own unit file (an absolute `/etc/...` target would dangle
        // outside the test root).
        std::os::unix::fs::symlink(target, &link).unwrap();
        link
    }

    fn seed_wants_link(root: &Path, unit: &str) -> PathBuf {
        seed_wants_link_at(
            root,
            "/etc/systemd/system",
            "multi-user.target.wants",
            unit,
            &format!("../{unit}"),
        )
    }

    #[test]
    fn removal_refuses_a_running_declared_unit_without_deleting() {
        let root = unique("remove-declared-running");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "demo.service";
        let destination = "/etc/systemd/system/demo.service";
        removal_fixture(&root, &paths, "demo", unit, true);
        seed_service_state(&paths, "demo");
        let engine = removal_engine(&paths, removal_systemctl(&root, true, true), 300);

        let error = engine.remove("demo").unwrap_err();
        let refusal = crate::service::refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 409);
        assert_eq!(refusal.code(), "unit_running");
        assert!(refusal.message().contains(unit), "{refusal}");
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
        assert!(root.join(destination.trim_start_matches('/')).exists());
        assert!(paths.service_state_dir().join("demo.json").exists());
        let log = fs::read_to_string(root.join("removal-systemctl.log")).unwrap_or_default();
        assert!(!log.contains("stop"), "a declared unit must not be stopped: {log}");
        assert!(pending_transaction(&paths).unwrap().is_none());
    }

    #[test]
    fn removal_refuses_driving_before_stopping_a_file_only_unit() {
        let root = unique("remove-driving");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "demo.service";
        removal_fixture(&root, &paths, "demo", unit, false);
        fs::write(
            crate::vehicle::vehicle_path(&paths),
            r#"{"gear":"D","known":true,"age_ms":0}"#,
        )
        .unwrap();
        let engine = removal_engine(&paths, removal_systemctl(&root, true, true), 300);

        let error = engine.remove("demo").unwrap_err();
        assert!(crate::vehicle::is_park_refusal(&error), "{error:#}");
        assert!(
            root.join("removal-active").exists(),
            "a driving refusal stopped the unit"
        );
        let log = fs::read_to_string(root.join("removal-systemctl.log")).unwrap_or_default();
        assert!(!log.contains("--no-block stop"), "{log}");
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
    }

    #[test]
    fn removal_drift_refusal_keeps_a_running_file_only_unit_up() {
        let root = unique("remove-drift-file-only");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "demo.service";
        let destination = "/etc/systemd/system/demo.service";
        removal_fixture(&root, &paths, "demo", unit, false);
        seed_service_state(&paths, "demo");
        let host = root.join(destination.trim_start_matches('/'));
        fs::write(&host, b"[Unit]\nDescription=drifted\n").unwrap();
        let engine = removal_engine(&paths, removal_systemctl(&root, true, true), 300);

        let error = engine.remove("demo").unwrap_err();
        assert!(format!("{error:#}").contains("has drifted"), "{error:#}");
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
        assert!(
            root.join("removal-active").exists(),
            "the drift refusal stopped the file-only unit"
        );
        let log = fs::read_to_string(root.join("removal-systemctl.log")).unwrap_or_default();
        assert!(!log.contains("stop"), "drift refusal stopped the unit: {log}");
        assert!(pending_transaction(&paths).unwrap().is_none());
    }

    #[test]
    fn removal_stops_and_removes_a_running_file_only_unit() {
        let root = unique("remove-file-only");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "demo.service";
        let destination = "/etc/systemd/system/demo.service";
        removal_fixture(&root, &paths, "demo", unit, false);
        seed_service_state(&paths, "demo");
        let engine = removal_engine(&paths, removal_systemctl(&root, true, true), 300);

        let receipt = engine.remove("demo").unwrap();
        assert_eq!(receipt.action, "remove");
        assert!(Installed::load(&paths, "demo").unwrap().is_none());
        assert!(!root.join(destination.trim_start_matches('/')).exists());
        assert!(!paths.service_state_dir().join("demo.json").exists());
        assert!(!root.join("removal-active").exists(), "the unit is still active");
        let log = fs::read_to_string(root.join("removal-systemctl.log")).unwrap();
        assert!(
            log.contains("--no-block stop -- demo.service"),
            "the bounded stop path was not used: {log}"
        );
        assert!(
            !log.lines()
                .any(|line| line.starts_with("enable ") || line.starts_with("disable ")),
            "removal must not enable/disable: {log}"
        );
    }

    #[test]
    fn removal_refuses_when_a_file_only_stop_is_unconfirmed() {
        let root = unique("remove-unconfirmed");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "demo.service";
        let destination = "/etc/systemd/system/demo.service";
        removal_fixture(&root, &paths, "demo", unit, false);
        seed_service_state(&paths, "demo");
        let engine = removal_engine(&paths, removal_systemctl(&root, true, false), 200);

        let began = Instant::now();
        let error = engine.remove("demo").unwrap_err();
        assert!(began.elapsed() < Duration::from_secs(2), "{:?}", began.elapsed());
        let refusal = crate::service::refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 409);
        assert_eq!(refusal.code(), "unit_running");
        assert!(refusal.message().contains(unit), "{refusal}");
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
        assert!(root.join(destination.trim_start_matches('/')).exists());
        assert!(paths.service_state_dir().join("demo.json").exists());
        assert!(pending_transaction(&paths).unwrap().is_none());
    }

    #[test]
    fn removal_proceeds_with_vendor_unknown_or_empty() {
        for mode in ["unknown", "empty"] {
            let root = unique(&format!("remove-vendor-{mode}"));
            let paths = Paths::for_test(&root);
            parked_for_test(&paths);
            paths.ensure_dirs().unwrap();
            let unit = "demo.service";
            let destination = "/etc/systemd/system/demo.service";
            removal_fixture(&root, &paths, "demo", unit, true);
            seed_service_state(&paths, "demo");
            let engine = removal_engine(&paths, removal_systemctl_mode(&root, mode), 300);

            let receipt = engine.remove("demo").unwrap();
            assert_eq!(receipt.action, "remove", "{mode}");
            assert!(Installed::load(&paths, "demo").unwrap().is_none(), "{mode}");
            assert!(!root.join(destination.trim_start_matches('/')).exists(), "{mode}");
            assert!(!paths.service_state_dir().join("demo.json").exists(), "{mode}");
            fs::remove_dir_all(&root).ok();
        }
    }

    #[test]
    fn removal_capture_probe_is_bounded() {
        let root = unique("remove-hanging-capture");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "demo.service";
        let destination = "/etc/systemd/system/demo.service";
        removal_fixture(&root, &paths, "demo", unit, false);
        seed_service_state(&paths, "demo");
        let engine = removal_engine(&paths, removal_systemctl_mode(&root, "hang-capture"), 150);

        let began = Instant::now();
        let error = engine.remove("demo").unwrap_err();
        assert!(began.elapsed() < Duration::from_secs(2), "{:?}", began.elapsed());
        let refusal = crate::service::refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 503);
        assert_eq!(refusal.code(), "systemd_unavailable");
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
        assert!(root.join(destination.trim_start_matches('/')).exists());
        let log = fs::read_to_string(root.join("removal-systemctl.log")).unwrap_or_default();
        assert!(!log.contains("--no-block stop"), "{log}");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn removal_restores_current_unit_when_post_stop_probe_fails() {
        let root = unique("remove-post-stop-probe-failure");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "demo.service";
        let destination = "/etc/systemd/system/demo.service";
        removal_fixture(&root, &paths, "demo", unit, false);
        seed_service_state(&paths, "demo");
        let engine = removal_engine(
            &paths,
            removal_systemctl_mode(&root, "stop-probe-hang"),
            150,
        );

        let error = engine.remove("demo").unwrap_err();
        let refusal = crate::service::refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 409);
        assert_eq!(refusal.code(), "unit_running");
        assert!(
            root.join("removal-active").exists(),
            "the current unit was not restored after its post-stop probe failed"
        );
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
        assert!(root.join(destination.trim_start_matches('/')).exists());
        let log = fs::read_to_string(root.join("removal-systemctl.log")).unwrap();
        assert!(
            log.lines().any(|line| line == "start demo.service"),
            "rollback did not restart the current unit: {log}"
        );
        assert!(pending_transaction(&paths).unwrap().is_none());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn removal_reports_systemd_unavailable_without_deleting() {
        let root = unique("remove-no-systemd");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "demo.service";
        let destination = "/etc/systemd/system/demo.service";
        removal_fixture(&root, &paths, "demo", unit, false);
        seed_service_state(&paths, "demo");
        let engine = removal_engine(&paths, root.join("missing-systemctl"), 300);

        let error = engine.remove("demo").unwrap_err();
        let refusal = crate::service::refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 503);
        assert_eq!(refusal.code(), "systemd_unavailable");
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
        assert!(root.join(destination.trim_start_matches('/')).exists());
        assert!(paths.service_state_dir().join("demo.json").exists());
        assert!(pending_transaction(&paths).unwrap().is_none());

        let mut disabled = removal_engine(&paths, removal_systemctl(&root, false, true), 300);
        disabled.no_systemd = true;
        let error = disabled.remove("demo").unwrap_err();
        let refusal = crate::service::refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 503);
        assert_eq!(refusal.code(), "systemd_unavailable");
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
    }

    #[test]
    fn removal_sweeps_wants_and_reinstall_stays_off() {
        let root = unique("remove-wants");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "demo.service";
        let unit_destination = "/etc/systemd/system/demo.service";
        let binary = "/app/share/scourge/packages/demo/bin/demo";
        let bundle_dir = make_schema2_bundle(
            &root,
            "demo",
            &[
                (unit_destination, b"[Unit]\nDescription=demo\n"),
                (binary, b"bin"),
            ],
            |m| {
                m["services"] = json!([{"unit": unit, "enable": false}]);
            },
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let engine = removal_engine(&paths, removal_systemctl(&root, false, true), 300);
        engine
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();

        let link = seed_wants_link(&root, unit);
        let lib_link = seed_wants_link_at(
            &root,
            "/usr/lib/systemd/system",
            "graphical.target.wants",
            unit,
            "../../../../../etc/systemd/system/demo.service",
        );
        assert!(link.exists(), "the seeded wants link does not resolve");
        assert!(lib_link.exists(), "the seeded /usr/lib link does not resolve");
        seed_service_state(&paths, "demo");
        engine.remove("demo").unwrap();
        assert!(Installed::load(&paths, "demo").unwrap().is_none());
        assert!(!root.join(unit_destination.trim_start_matches('/')).exists());
        assert!(
            fs::symlink_metadata(&link).is_err(),
            "the /etc wants link survived removal"
        );
        assert!(
            fs::symlink_metadata(&lib_link).is_err(),
            "the /usr/lib wants link survived removal"
        );
        assert!(!paths.service_state_dir().join("demo.json").exists());

        // Reinstalling the same default-Off bundle must not recreate the links
        // or issue enable.
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        engine
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        assert!(
            fs::symlink_metadata(&link).is_err(),
            "reinstall recreated the stale /etc wants link"
        );
        assert!(
            fs::symlink_metadata(&lib_link).is_err(),
            "reinstall recreated the stale /usr/lib wants link"
        );
        assert!(!root.join("removal-active").exists());
        let log = fs::read_to_string(root.join("removal-systemctl.log")).unwrap();
        assert!(
            !log.lines()
                .any(|line| line.starts_with("enable ") || line.starts_with("disable ")),
            "reinstall/removal issued enable/disable: {log}"
        );
    }

    #[test]
    fn removal_fails_closed_when_a_wants_link_cannot_be_swept() {
        use std::os::unix::fs::PermissionsExt;
        let root = unique("remove-wants-readonly");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "demo.service";
        let destination = "/etc/systemd/system/demo.service";
        removal_fixture(&root, &paths, "demo", unit, false);
        seed_service_state(&paths, "demo");
        let link = seed_wants_link(&root, unit);
        let wants = link.parent().unwrap().to_path_buf();
        // Root bypasses DAC; the read-only-directory case cannot be simulated.
        if unsafe { libc::geteuid() } == 0 {
            eprintln!("skipping: root bypasses directory permissions");
            return;
        }
        fs::set_permissions(&wants, fs::Permissions::from_mode(0o555)).unwrap();
        let engine = removal_engine(&paths, removal_systemctl(&root, false, true), 300);

        let error = engine.remove("demo").unwrap_err();
        let refusal = crate::service::refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 500);
        assert_eq!(refusal.code(), "internal_error");
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
        assert!(root.join(destination.trim_start_matches('/')).exists());
        assert!(link.exists(), "the unremovable link disappeared");
        assert!(paths.service_state_dir().join("demo.json").exists());
        assert!(pending_transaction(&paths).unwrap().is_none());

        fs::set_permissions(&wants, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn removal_rollback_restarts_a_file_only_unit_stopped_by_preflight() {
        let root = unique("remove-active-file-only-rollback");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "demo.service";
        let destination = "/etc/systemd/system/demo.service";
        removal_fixture(&root, &paths, "demo", unit, false);
        seed_service_state(&paths, "demo");

        // Force a refusal after the pre-flight stop: the unit destination
        // becomes an equal-bytes symlink, which the mutation loop rejects.
        let unit_host = root.join(destination.trim_start_matches('/'));
        let real = root.join("etc/demo-real.service");
        fs::write(&real, b"[Unit]\nDescription=removal\n").unwrap();
        fs::remove_file(&unit_host).unwrap();
        std::os::unix::fs::symlink("../../demo-real.service", &unit_host).unwrap();

        let engine = removal_engine(&paths, removal_systemctl(&root, true, true), 300);
        let error = engine.remove("demo").unwrap_err();
        assert!(format!("{error:#}").contains("symlink"), "{error:#}");
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
        assert!(
            root.join("removal-active").exists(),
            "rollback did not restart the file-only unit stopped by preflight"
        );
        let log = fs::read_to_string(root.join("removal-systemctl.log")).unwrap();
        assert!(
            log.contains("--no-block stop -- demo.service"),
            "the bounded pre-flight stop was not used: {log}"
        );
        assert!(
            log.lines().any(|line| line == "start demo.service"),
            "rollback did not start the stopped file-only unit: {log}"
        );
        assert!(paths.service_state_dir().join("demo.json").exists());
        assert!(pending_transaction(&paths).unwrap().is_none());
    }

    #[test]
    fn removal_restores_a_completed_wants_sweep_on_rollback() {
        let root = unique("remove-wants-rollback");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "demo.service";
        let destination = "/etc/systemd/system/demo.service";
        removal_fixture(&root, &paths, "demo", unit, false);
        seed_service_state(&paths, "demo");
        let link = seed_wants_link(&root, unit);
        let lib_target = "../../../../../etc/systemd/system/demo.service";
        let lib_link = seed_wants_link_at(
            &root,
            "/usr/lib/systemd/system",
            "graphical.target.wants",
            unit,
            lib_target,
        );

        // Force a refusal after the sweep: the unit destination becomes an
        // equal-bytes symlink, which the mutation loop rejects.
        let unit_host = root.join(destination.trim_start_matches('/'));
        let real = root.join("etc/demo-real.service");
        fs::write(&real, b"[Unit]\nDescription=removal\n").unwrap();
        fs::remove_file(&unit_host).unwrap();
        std::os::unix::fs::symlink("../../demo-real.service", &unit_host).unwrap();

        let engine = removal_engine(&paths, removal_systemctl(&root, false, true), 300);
        let error = engine.remove("demo").unwrap_err();
        assert!(format!("{error:#}").contains("symlink"), "{error:#}");
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
        assert!(
            fs::symlink_metadata(&unit_host).unwrap().file_type().is_symlink(),
            "the rollback deleted the unit symlink"
        );
        for (label, path, target) in [
            ("etc", &link, "../demo.service"),
            ("usr/lib", &lib_link, lib_target),
        ] {
            let meta = fs::symlink_metadata(path)
                .unwrap_or_else(|_| panic!("{label}: the wants link was not restored"));
            assert!(meta.file_type().is_symlink(), "{label}: not a symlink");
            assert_eq!(
                fs::read_link(path).unwrap(),
                PathBuf::from(target),
                "{label}: wrong target"
            );
        }
        assert!(paths.service_state_dir().join("demo.json").exists());
        assert!(pending_transaction(&paths).unwrap().is_none());
    }

    #[test]
    fn a_pending_removal_before_the_sweep_recovers_to_the_pre_state() {
        let root = unique("remove-pre-sweep");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let unit = "demo.service";
        let destination = "/etc/systemd/system/demo.service";
        removal_fixture(&root, &paths, "demo", unit, false);
        seed_service_state(&paths, "demo");
        let link = seed_wants_link(&root, unit);

        let txn = new_transaction_id("demo");
        let txn_dir = paths.transactions().join(&txn);
        fs::create_dir_all(&txn_dir).unwrap();
        crate::guard::mark_pending(&paths, &txn_dir, &txn, "").unwrap();

        let recovered = Engine::for_test(&paths).recover().unwrap();
        assert_eq!(recovered.len(), 1, "{recovered:?}");
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
        assert!(root.join(destination.trim_start_matches('/')).exists());
        assert!(link.exists(), "a crash before the sweep lost the link");
        assert!(paths.service_state_dir().join("demo.json").exists());
        assert!(pending_transaction(&paths).unwrap().is_none());

        let engine = removal_engine(&paths, removal_systemctl(&root, false, true), 300);
        engine.remove("demo").unwrap();
        assert!(
            fs::symlink_metadata(&link).is_err(),
            "the retry did not sweep the link"
        );
        assert!(Installed::load(&paths, "demo").unwrap().is_none());
    }

    fn write_rel(root: &Path, rel: &str, data: &[u8]) -> PathBuf {
        let path = root.join(rel.trim_start_matches('/'));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, data).unwrap();
        path
    }

    fn wifi_legacy(root: &Path, paths: &Paths) -> Installed {
        let old = root.join("rw_data/wifi1b");
        let ledger_dir = old.join("backup/latest/transaction");
        fs::create_dir_all(&ledger_dir).unwrap();
        write_rel(root, "/rw_data/wifi1b/config.conf", b"ssid=OwnerNetwork\n");
        write_rel(root, "/rw_data/wifi1b/ssh/authorized_keys", b"ssh-ed25519 AAA\n");
        fs::create_dir_all(root.join("rw_data/wifi1b/home")).unwrap();
        let daemon = write_rel(root, "/rw_data/wifi1b/wifi1b_daemon", b"legacy-daemon");
        let qmlpatch = write_rel(root, "/rw_data/wifi1b/bin/wifi1b_qmlpatch", b"legacy-patch");
        let dropbear = write_rel(root, "/rw_data/wifi1b/bin/dropbearmulti", b"legacy-dropbear");
        let unit = write_rel(
            root,
            "/etc/systemd/system/wifi1b-daemon.service",
            b"[Unit]\nDescription=Wifi1b\n",
        );
        let mdns = write_rel(
            root,
            "/etc/systemd/system/carplay_mdnsd.service.d/60-wifi1b-foreground.conf",
            b"[Service]\n",
        );
        let connman = write_rel(
            root,
            "/etc/systemd/system/connman.service.d/60-scourge-nodevice.conf",
            b"[Service]\n",
        );
        write_rel(
            root,
            "/etc/passwd",
            b"root:x:0:0:root:/root:/bin/sh\nwifi1b:x:0:0:WiFi2:/rw_data/wifi1b/home:/bin/sh\n",
        );
        write_rel(root, "/etc/passwd.legacy", b"wifi1b:x:0:0:WiFi2:/rw_data/wifi1b/home:/bin/sh\n");
        write_rel(root, "/etc/passwd.secure", b"wifi1b:x:0:0:WiFi2:/rw_data/wifi1b/home:/bin/sh\n");
        write_rel(root, "/etc/shadow", b"wifi1b:!:19000:0:99999:7:::\n");
        write_rel(root, "/etc/shadow.Global", b"wifi1b:!:19000:0:99999:7:::\n");
        let mut managed = Vec::new();
        for (dest, path) in [
            ("/rw_data/wifi1b/wifi1b_daemon", daemon),
            ("/rw_data/wifi1b/bin/wifi1b_qmlpatch", qmlpatch),
            ("/rw_data/wifi1b/bin/dropbearmulti", dropbear),
            ("/etc/systemd/system/wifi1b-daemon.service", unit),
            ("/etc/systemd/system/carplay_mdnsd.service.d/60-wifi1b-foreground.conf", mdns),
            ("/etc/systemd/system/connman.service.d/60-scourge-nodevice.conf", connman),
        ] {
            let data = fs::read(&path).unwrap();
            managed.push(FileRecord {
                destination: dest.into(),
                sha256: sha256_bytes(&data),
                operation: "adopt".into(),
                prior_sha256: Some(sha256_bytes(&data)),
                backup: None,
            });
        }
        for rel in [
            "HomeScreen/Wifi1bPage.qml",
            "component/Wifi1bTile.qml",
            "component/Wifi1bSwitch.qml",
            "component/Wifi1bButton.qml",
        ] {
            let dest = format!("/app/share/AppHomeScreen/qml_eco3.0/{rel}");
            let path = write_rel(root, &dest, b"// WIFI1B_PAYLOAD_260128\nItem {}\n");
            let data = fs::read(&path).unwrap();
            managed.push(FileRecord {
                destination: dest,
                sha256: sha256_bytes(&data),
                operation: "adopt".into(),
                prior_sha256: Some(sha256_bytes(&data)),
                backup: None,
            });
        }
        write_rel(root, "/app/share/AppHomeScreen/wifi1b/wifi1b_icon_n.png", b"png");
        write_rel(root, "/app/share/AppHomeScreen/wifi1b/wifi1b_icon_d.png", b"png");
        let mut ledger = String::new();
        for (index, rel) in WIFI_SHARED_QML.iter().enumerate() {
            let dest = format!("/app/share/AppHomeScreen/qml_eco3.0/{rel}");
            write_rel(root, &dest, b"// WIFI1B_PAYLOAD_260128\nItem {}\n");
            let base = format!("// clean base {rel}\nItem {{}}\n");
            fs::write(ledger_dir.join(format!("item{index}")), base.as_bytes()).unwrap();
            ledger.push_str(&format!("item{index}|1|{dest}\n"));
        }
        fs::write(ledger_dir.join("files"), ledger).unwrap();
        let adoption_backup = paths.backups().join("wifi1b/adopt-test");
        fs::create_dir_all(&adoption_backup).unwrap();
        let receipt = Installed {
            id: "wifi1b".into(),
            version: "1.0.0".into(),
            display_name: "Wifi1b".into(),
            manifest_sha256: String::new(),
            provenance: "legacy-adopted".into(),
            trust: crate::state::TRUST_MANAGER.into(),
            protected: false,
            removable: true,
            requires_reboot: false,
            installed_at: 0,
            files: managed,
            operations: Vec::new(),
            services: Vec::new(),
            service_specs: Vec::new(),
            data: vec!["/rw_data/wifi1b".into()],
            micom: Vec::new(),
            lineage: "scourge.wifi1b".into(),
            class: "app".into(),
            scope: "system".into(),
            provides: Vec::new(),
            requires: Vec::new(),
            conflicts: Vec::new(),
            replaces: Vec::new(),
            ui_tiles: Vec::new(),
            ui_contributions: Vec::new(),
            legacy_id: "wifi1b".into(),
            adoption_backup: Some(adoption_backup.to_string_lossy().to_string()),
            replaced_receipts: Vec::new(),
            replaced_service_states: Vec::new(),
            owner_links: Vec::new(),
            legacy_service: Some("wifi1b-daemon.service".into()),
            legacy_service_active: false,
            legacy_service_enabled: None,
            migration: None,
            source: None,
        };
        receipt.save(paths).unwrap();
        receipt
    }

    fn wifi_bundle(root: &Path, fresh: bool) -> Bundle {
        let files: &[(&str, &[u8])] = &[
            ("/rw_data/wifi/wifi_daemon", b"new-daemon"),
            ("/rw_data/wifi/bin/dropbearmulti", b"new-dropbear"),
            ("/etc/systemd/system/wifi-daemon.service", b"[Unit]\nDescription=WiFi\n"),
            ("/app/share/scourge/packages/wifi/systemd/60-wifi-foreground.conf", b"mdns foreground\n"),
            ("/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/wifi/Tile.qml", b"Item {}\n"),
            ("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/wifi/Page.qml", b"Item {}\n"),
            ("/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/wifi/assets/wifi_icon_n.png", b"png"),
        ];
        let bundle_dir = make_schema2_bundle(root, "wifi", files, |m| {
            m["class"] = json!("app");
            m["scope"] = json!("system");
            m["lineage"] = json!("scourge.wifi");
            m["display_name"] = json!("WiFi");
            m["services"] = json!([{ "unit": "wifi-daemon.service", "enable": false, "start": "try" }]);
            m["ui"] = json!({"tiles": [{
                "tile_id": "wifi",
                "order": 30,
                "display_name": "WiFi",
                "tile_qml": "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/wifi/Tile.qml",
                "page_qml": "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/wifi/Page.qml",
                "icon": "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/wifi/assets/wifi_icon_n.png"
            }]});
            let preserve = json!({
                "kind": "preserve-and-replace",
                "source": "/app/share/scourge/packages/wifi/systemd/60-wifi-foreground.conf",
                "destination": "/etc/systemd/system/carplay_mdnsd.service.d/60-wifi-foreground.conf",
                "sha256": sha256_bytes(b"mdns foreground\n")
            });
            if fresh {
                m["system_changes"] = json!([{"kind": "home-ui-refresh"}, preserve]);
            } else {
                m["adopt"] = json!({"legacy_id": "wifi1b", "inventory_path": "/rw_data/wifi1b"});
                m["relations"] = json!({"replaces": [{"id": "wifi1b"}]});
                m["system_changes"] = json!([
                    {"kind": "wifi-namespace-migrate", "version": 1},
                    {"kind": "home-ui-refresh"},
                    preserve
                ]);
            }
        });
        Bundle::open(&bundle_dir).unwrap()
    }

    #[test]
    fn wifi_fresh_plan_applies_without_legacy_state() {
        let root = unique("wifi-fresh");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let bundle = wifi_bundle(&root, true);
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        assert!(plan.replaces.is_empty());
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        assert_eq!(fs::read_to_string(root.join("rw_data/wifi/wifi_daemon")).unwrap(), "new-daemon");
        assert_eq!(
            fs::read_to_string(root.join("etc/systemd/system/carplay_mdnsd.service.d/60-wifi-foreground.conf")).unwrap(),
            "mdns foreground\n"
        );
        assert!(!root.join("rw_data/wifi/.scourge-wifi-package").exists());
    }

    #[test]
    fn wifi_namespace_migrate_applies_replaces_and_reapplies() {
        let _env = crate::test_env::Env::no_systemd();
        let root = unique("wifi-migrate");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        wifi_legacy(&root, &paths);
        let bundle = wifi_bundle(&root, false);
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        assert!(plan.system_steps.iter().any(|step| step == "wifi-namespace-migrate"));
        assert!(plan.warnings.iter().any(|w| w.family == "wifi-namespace-migrate"));
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();

        assert_eq!(fs::read_to_string(root.join("rw_data/wifi/config.conf")).unwrap(), "ssid=OwnerNetwork\n");
        assert!(!root.join("rw_data/wifi1b").exists());
        assert!(!root.join("etc/systemd/system/wifi1b-daemon.service").exists());
        assert!(!root.join("app/share/AppHomeScreen/qml_eco3.0/HomeScreen/Wifi1bPage.qml").exists());
        assert_eq!(fs::read_to_string(root.join("rw_data/wifi/wifi_daemon")).unwrap(), "new-daemon");
        assert_eq!(fs::read_to_string(root.join("rw_data/wifi/bin/dropbearmulti")).unwrap(), "new-dropbear");
        assert!(root.join("rw_data/wifi/.scourge-wifi-package").exists());
        let passwd = fs::read_to_string(root.join("etc/passwd")).unwrap();
        assert!(passwd.contains("wifi:x:0:0:WiFi:/rw_data/wifi/home:/bin/sh"), "{passwd}");
        assert!(!passwd.contains("wifi1b:"));
        let shared = fs::read_to_string(
            root.join("app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"),
        )
        .unwrap();
        assert!(!shared.contains("WIFI1B_PAYLOAD_260128"));
        assert!(Installed::load(&paths, "wifi1b").unwrap().is_none());
        assert!(Installed::load(&paths, "wifi").unwrap().is_some());

        // A repeated plan is an idempotent no-op at the composite boundary.
        let before = Installed::load(&paths, "wifi").unwrap().unwrap();
        let before_files = serde_json::to_value(&before.files).unwrap();
        let again = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        assert!(again.system_steps.iter().any(|step| step == "wifi-namespace-migrate:already-applied"));
        Engine::for_test(&paths)
            .apply_consented(&again, &accept_all_hard(&again))
            .unwrap();
        let after = Installed::load(&paths, "wifi").unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(&after.files).unwrap(),
            before_files,
            "reapply must preserve the package file/backup inventory"
        );
        assert!(root.join("rw_data/wifi/.scourge-wifi-package").exists());

        // Removing the package removes the migration marker and restores the
        // replaced Wifi1b receipt/files. The unit is down, so removal proceeds.
        let engine = removal_engine(&paths, removal_systemctl(&root, false, true), 300);
        engine.remove("wifi").unwrap();
        assert!(Installed::load(&paths, "wifi").unwrap().is_none());
        assert!(Installed::load(&paths, "wifi1b").unwrap().is_some());
        assert!(!root.join("rw_data/wifi/.scourge-wifi-package").exists());
        assert!(!root.join("etc/systemd/system/wifi-daemon.service").exists());
        assert!(root.join("etc/systemd/system/wifi1b-daemon.service").exists());
        assert!(!root.join("rw_data/wifi/wifi_daemon").exists());
        assert!(root.join("rw_data/wifi1b/wifi1b_daemon").exists());
        assert!(!root.join("app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/wifi/Page.qml").exists());
        assert!(root.join("app/share/AppHomeScreen/qml_eco3.0/HomeScreen/Wifi1bPage.qml").exists());
        assert!(root.join("etc/systemd/system/carplay_mdnsd.service.d/60-wifi1b-foreground.conf").exists());
        assert!(!root.join("etc/systemd/system/carplay_mdnsd.service.d/60-wifi-foreground.conf").exists());
        assert!(root.join("etc/systemd/system/connman.service.d/60-scourge-nodevice.conf").exists());
    }

    #[test]
    fn wifi_namespace_migrate_rolls_back_on_late_failure() {
        let _env = crate::test_env::Env::no_systemd();
        let root = unique("wifi-rollback");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        wifi_legacy(&root, &paths);
        let bundle = wifi_bundle(&root, false);
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        // Create a symlink at the post-file drop-in destination after planning.
        let dropin = root.join("etc/systemd/system/carplay_mdnsd.service.d/60-wifi-foreground.conf");
        fs::create_dir_all(dropin.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", &dropin).unwrap();
        let err = Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap_err();
        assert!(format!("{err:#}").contains("symlink"), "{err:#}");
        assert_eq!(fs::read_to_string(root.join("rw_data/wifi1b/config.conf")).unwrap(), "ssid=OwnerNetwork\n");
        assert!(!root.join("rw_data/wifi/wifi_daemon").exists());
        assert!(!root.join("rw_data/wifi/.scourge-wifi-package").exists());
        assert!(root.join("etc/systemd/system/wifi1b-daemon.service").exists());
        assert!(root.join("app/share/AppHomeScreen/qml_eco3.0/HomeScreen/Wifi1bPage.qml").exists());
        let passwd = fs::read_to_string(root.join("etc/passwd")).unwrap();
        assert!(passwd.contains("wifi1b:x:0:0:WiFi2:/rw_data/wifi1b/home:/bin/sh"), "{passwd}");
        assert!(Installed::load(&paths, "wifi1b").unwrap().is_some());
        assert!(Installed::load(&paths, "wifi").unwrap().is_none());
    }

    #[test]
    fn wifi_migration_requires_the_adoption_snapshot() {
        let root = unique("wifi-snapshot");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let mut legacy = wifi_legacy(&root, &paths);
        legacy.adoption_backup = None;
        legacy.save(&paths).unwrap();
        let bundle = wifi_bundle(&root, false);
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("adoption snapshot"), "{err:#}");
    }

    #[test]
    fn wifi_migration_requires_exact_uid0_account_lines() {
        let root = unique("wifi-account");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        wifi_legacy(&root, &paths);
        let bundle = wifi_bundle(&root, false);
        let passwd = root.join("etc/passwd");
        let original = fs::read_to_string(&passwd).unwrap();
        fs::write(&passwd, original.replace("wifi1b:x:0:0:", "wifi1b:x:1000:0:")).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("UID/GID 0"), "{err:#}");
        fs::write(&passwd, original).unwrap();
        fs::remove_file(root.join("etc/shadow")).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("required account file"), "{err:#}");
        fs::write(root.join("etc/shadow"), b"wifi1b:!:19000:0:99999:7:::\n").unwrap();
        fs::remove_file(root.join("etc/passwd.legacy")).unwrap();
        let _ = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
    }

    #[test]
    fn wifi_migration_blocks_unknown_wifi1b_qml_and_units() {
        let root = unique("wifi-extra");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        wifi_legacy(&root, &paths);
        let bundle = wifi_bundle(&root, false);
        write_rel(&root, "/app/share/AppHomeScreen/qml_eco3.0/component/Wifi1bExtra.qml", b"Item {}\n");
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("unknown Wifi1b managed QML"), "{err:#}");
        fs::remove_file(root.join("app/share/AppHomeScreen/qml_eco3.0/component/Wifi1bExtra.qml")).unwrap();
        write_rel(&root, "/etc/systemd/system/wifi1b-extra.service", b"[Unit]\n");
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("unknown Wifi1b unit"), "{err:#}");
        fs::remove_file(root.join("etc/systemd/system/wifi1b-extra.service")).unwrap();
        write_rel(&root, "/app/share/AppHomeScreen/wifi1b/wifi1b_extra.png", b"png");
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("unknown Wifi1b asset"), "{err:#}");
    }

    #[test]
    fn wifi_migration_rejects_symlinked_legacy_root_and_outside_symlinks() {
        let root = unique("wifi-symlink-root");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        wifi_legacy(&root, &paths);
        let bundle = wifi_bundle(&root, false);
        let real = root.join("rw_data/wifi1b-real");
        fs::rename(root.join("rw_data/wifi1b"), &real).unwrap();
        std::os::unix::fs::symlink(&real, root.join("rw_data/wifi1b")).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("symlink"), "{err:#}");
        fs::remove_file(root.join("rw_data/wifi1b")).unwrap();
        fs::rename(&real, root.join("rw_data/wifi1b")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", root.join("rw_data/wifi1b/outside")).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("points outside"), "{err:#}");
        fs::remove_file(root.join("rw_data/wifi1b/outside")).unwrap();
        std::os::unix::fs::symlink(
            root.join("rw_data/wifi1b/backup"),
            root.join("rw_data/wifi1b/backup/link"),
        )
        .unwrap();
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        assert!(!root.join("rw_data/wifi1b").exists());
        assert!(root.join("rw_data/wifi/config.conf").exists());
    }

    #[test]
    fn wifi_migration_preserves_owner_directory_metadata() {
        use std::os::unix::fs::PermissionsExt;
        let root = unique("wifi-dirmeta");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        wifi_legacy(&root, &paths);
        let ssh = root.join("rw_data/wifi1b/ssh");
        fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).unwrap();
        let bundle = wifi_bundle(&root, false);
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        Engine::for_test(&paths)
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap();
        let meta = fs::metadata(root.join("rw_data/wifi/ssh")).unwrap();
        assert_eq!(meta.mode() & 0o7777, 0o700);
    }

    #[test]
    fn wifi_retired_service_stop_failure_blocks_apply() {
        let _env = crate::test_env::Env::no_systemd();
        use std::os::unix::fs::PermissionsExt;
        let root = unique("wifi-quiesce");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        wifi_legacy(&root, &paths);
        let bundle = wifi_bundle(&root, false);
        let plan = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap();
        let script = root.join("fake-systemctl-stop-fail");
        fs::write(
            &script,
            "#!/bin/sh\ncase \"$1\" in\n  is-enabled) exit 0 ;;\n  is-active) exit 0 ;;\n  stop) exit 1 ;;\n  *) exit 0 ;;\nesac\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let engine = Engine {
            paths: &paths,
            no_systemd: false,
            systemctl: script,
            remove_confirm: Duration::from_millis(300),
            guard: None,
        };
        let err = engine
            .apply_consented(&plan, &accept_all_hard(&plan))
            .unwrap_err();
        assert!(format!("{err:#}").contains("systemctl stop"), "{err:#}");
        assert!(root.join("rw_data/wifi1b/config.conf").exists());
    }

    #[test]
    fn wifi_migration_blocks_old_wifi_and_drifted_legacy() {
        let root = unique("wifi-block");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        wifi_legacy(&root, &paths);
        write_rel(&root, "/etc/systemd/system/wifi-daemon.service", b"[Unit]\n");
        let bundle = wifi_bundle(&root, false);
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("old WiFi"), "{err:#}");
        fs::remove_file(root.join("etc/systemd/system/wifi-daemon.service")).unwrap();
        write_rel(&root, "/rw_data/wifi1b/wifi1b_daemon", b"drifted");
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("drifted"), "{err:#}");
    }

    #[test]
    fn wifi_migration_rejects_tampered_ledger_items() {
        let root = unique("wifi-ledger");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        wifi_legacy(&root, &paths);
        let bundle = wifi_bundle(&root, false);
        let ledger = root.join("rw_data/wifi1b/backup/latest/transaction/files");
        let original = fs::read_to_string(&ledger).unwrap();
        for bad in ["../escape", "/etc/passwd", "bad%name", "a/b", "."] {
            let tampered = original.replacen("item0|1|", &format!("{bad}|1|"), 1);
            fs::write(&ledger, tampered).unwrap();
            let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
            assert!(
                format!("{err:#}").contains("ledger item"),
                "{bad}: {err:#}"
            );
        }
        fs::write(&ledger, &original).unwrap();
        let item = root.join("rw_data/wifi1b/backup/latest/transaction/item0");
        fs::write(&item, b"// WIFI_PAYLOAD_260128\nItem {}\n").unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("clean shared-QML base"), "{err:#}");
        fs::remove_file(&item).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", &item).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("ledger item"), "{err:#}");
    }

    #[test]
    fn wifi_migration_requires_adoption_and_ledger() {
        let root = unique("wifi-adopt");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        let legacy = wifi_legacy(&root, &paths);
        Installed::remove_file(&paths, "wifi1b").unwrap();
        let bundle = wifi_bundle(&root, false);
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("adopt"), "{err:#}");
        legacy.save(&paths).unwrap();
        fs::remove_file(root.join("rw_data/wifi1b/backup/latest/transaction/files")).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(format!("{err:#}").contains("ledger"), "{err:#}");
    }

}

#[cfg(test)]
mod micom_tests {
    use super::*;
    use crate::gates::Gates;
    use crate::manifest::Bundle;
    use crate::micom::{load as load_policy, Operation, PolicyFile};
    use crate::state::Paths;
    use serde_json::json;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn unique(prefix: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "scourge-micom-txn-{prefix}-{}-{}-{}",
            std::process::id(),
            util::now_epoch(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn bundle(root: &Path, with_request: bool, operation: &str) -> PathBuf {
        let dir = root.join("bundle");
        fs::create_dir_all(dir.join("payload")).unwrap();
        let data = b"v1";
        fs::write(dir.join("payload/f"), data).unwrap();
        let mut manifest = json!({
            "schema": 1, "id": "battery", "version": "1.0.0", "class": "app",
            "display_name": "Battery", "firmware": ["TEST"], "arch": ["x86_64"],
            "manager_min": "0.7.0", "removable": true,
            "payload": [{"path": "f", "sha256": util::sha256_bytes(data), "size": data.len()}],
            "files": [{"payload": "f", "destination": "/etc/micom-demo.conf",
                       "sha256": util::sha256_bytes(data), "size": data.len(),
                       "mode": 420, "prior": {"kind": "absent"}}],
        });
        if with_request {
            manifest["permissions"] = json!({
                "micom": [{
                    "binary": "/rw_data/battery/bin/battery_daemon",
                    "operations": [operation],
                    "reason": "test"
                }]
            });
        }
        fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
        dir
    }

    fn gates() -> Gates {
        Gates {
            schema: 1,
            firmware: "TEST".into(),
            generated_by: "test".into(),
            binary_order: vec![],
            binaries: vec![],
            limits: crate::gates::Limits {
                max_payload_file_bytes: 1024,
                max_total_backup_bytes: 4096,
                free_space_margin_bytes: 0,
            },
            smack_permissive: crate::gates::SmackGate {
                script: "/etc/smack_setup.sh".into(),
                flag: "/etc/smack_permissive".into(),
                flag_text: "flag\n".into(),
                stock_sha256: None,
                provisioned: false,
                replacements: vec![],
            },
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
        crate::micom::save(paths, &policy).unwrap();
    }

    #[test]
    fn apply_issues_and_remove_revokes() {
        let _env = crate::test_env::Env::no_systemd();
        let root = unique("grant");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        catalog(&paths);
        let b = Bundle::open(&bundle(&root, true, "battery.preheat")).unwrap();
        let plan = build_plan(&b, &gates(), &paths, None).unwrap();
        assert_eq!(plan.micom.len(), 1);
        Engine::for_test(&paths).apply(&plan).unwrap();
        let policy = load_policy(&paths).unwrap();
        let grant = policy.grants.get("battery").expect("grant");
        assert_eq!(grant.operations, vec!["battery.preheat"]);
        assert!(paths.root.join("micom/tokens/battery.token").exists());
        let installed = Installed::load(&paths, "battery").unwrap().unwrap();
        assert_eq!(installed.micom, vec!["battery.preheat"]);
        Engine::for_test(&paths).remove("battery").unwrap();
        assert!(load_policy(&paths).unwrap().grants.get("battery").is_none());
        assert!(!paths.root.join("micom/tokens/battery.token").exists());
    }

    #[test]
    fn missing_catalog_operation_rolls_back_files_and_grant() {
        let _env = crate::test_env::Env::no_systemd();
        let root = unique("missing");
        let paths = Paths::for_test(&root);
        parked_for_test(&paths);
        paths.ensure_dirs().unwrap();
        catalog(&paths);
        let b = Bundle::open(&bundle(&root, true, "battery.open_door")).unwrap();
        let plan = build_plan(&b, &gates(), &paths, None).unwrap();
        let err = Engine::for_test(&paths)
            .apply(&plan)
            .unwrap_err();
        assert!(err.to_string().contains("not in the broker catalog"), "{err:#}");
        assert!(!root.join("etc/micom-demo.conf").exists());
        assert!(load_policy(&paths).unwrap().grants.get("battery").is_none());
    }


}
