// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! `.scpkg` manifest parsing, validation and signature verification.

use crate::util::{self, sha256_bytes, validate_destination};
use anyhow::{bail, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const SCHEMA_1: u32 = 1;
pub const SCHEMA_2: u32 = 2;
/// Highest manifest schema this manager understands. Schema 1 stays accepted;
/// schema 2 is additive (see `Manifest::from_json` for the compatibility
/// rule: a schema-1 document may not carry schema-2 keys).
pub const SCHEMA: u32 = SCHEMA_2;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct PayloadFile {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PriorState {
    Absent,
    Sha256 {
        value: String,
    },
    /// Schema 2: the complete set of accepted known prior hashes for this
    /// file. `values` must be non-empty, unique and all 64-hex; a manifest
    /// must not mix inventory states in one `any_of`.
    AnyOf {
        values: Vec<String>,
    },
    Installed,
}

impl Default for PriorState {
    fn default() -> Self {
        PriorState::Absent
    }
}

fn default_mode() -> u32 {
    0o644
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileSpec {
    pub payload: String,
    pub destination: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default = "default_mode")]
    pub mode: u32,
    #[serde(default)]
    pub uid: u32,
    #[serde(default)]
    pub gid: u32,
    #[serde(default)]
    pub prior: PriorState,
    #[serde(default)]
    pub preserve_xattrs: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationSpec {
    pub name: String,
    #[serde(default = "default_op_version")]
    pub version: u32,
}

fn default_op_version() -> u32 {
    1
}

/// Canonical service start policy. `try` starts the unit but does not roll
/// back when it fails to become active; `require` makes that rollback part of
/// the transaction. Absence of `start` means "install without starting".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceStart {
    Try,
    Require,
}

fn deserialize_start<'de, D>(deserializer: D) -> std::result::Result<Option<ServiceStart>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StartValue {
        Mode(ServiceStart),
        Legacy(bool),
    }
    let value = Option::<StartValue>::deserialize(deserializer)?;
    Ok(match value {
        Some(StartValue::Mode(mode)) => Some(mode),
        Some(StartValue::Legacy(true)) => Some(ServiceStart::Require),
        Some(StartValue::Legacy(false)) | None => None,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceSpec {
    pub unit: String,
    /// Enable the unit at boot. `enabled` is the schema-1 spelling and stays
    /// accepted as an alias; serialization uses `enable`. Schema 1 accepts
    /// both spellings; schema 2 requires `enable`.
    #[serde(default, rename = "enable", alias = "enabled")]
    pub enable: bool,
    /// `try` or `require`. `active` (bool) is the schema-1 alias: true maps
    /// to `require` (the legacy restart-failure rollback behavior), false
    /// maps to absent. Schema 2 requires the string spelling.
    #[serde(
        default,
        rename = "start",
        alias = "active",
        deserialize_with = "deserialize_start",
        skip_serializing_if = "Option::is_none"
    )]
    pub start: Option<ServiceStart>,
    /// The package may ask the manager to start/stop this unit at runtime.
    /// Schema 2 only.
    #[serde(default, skip_serializing_if = "is_false")]
    pub runtime_control: bool,
    /// Schema 2: declared listeners. A declaration is a request, not
    /// enforcement: docs/28 keeps everything on loopback unless the planner
    /// matches a pinned AirPlay/CarPlay media grant.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listen: Vec<crate::netpolicy::ListenSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MicomRequest {
    pub binary: String,
    pub operations: Vec<String>,
    #[serde(default)]
    pub reason: String,
}

/// MICOM requests are declarative. Grants are issued and enforced by the
/// broker (`scourge-micomd`); this is a guardrail, not a sandbox.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    #[serde(default)]
    pub micom: Vec<MicomRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataDir {
    pub path: String,
    #[serde(default)]
    pub purge_on_remove: bool,
}

/// A HomeScreen tile and the page it opens. Paths are either a destination the
/// package installs (`files[].destination`) or a path in the platform-owned
/// adapter namespace `scourge-packages/<package-id>/`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiTile {
    pub tile_id: String,
    #[serde(default)]
    pub order: u32,
    #[serde(default)]
    pub display_name: String,
    pub tile_qml: String,
    pub page_qml: String,
    pub icon: String,
    /// The owner requires Tweaks and Reboot to remain usable while moving.
    /// Other packages keep the conservative default.
    #[serde(default)]
    pub allow_driving: bool,
    /// Bumped whenever the tile/page QML changes, so the adapter can tell a
    /// verified reload from a cached same-URL load. The tile and page declare
    /// a matching `qmlGeneration` marker; `1` is the initial generation.
    #[serde(default = "default_qml_generation")]
    pub qml_generation: u32,
}

pub(crate) fn default_qml_generation() -> u32 {
    1
}

fn default_contribution_schema() -> u32 {
    1
}

/// Control kinds from `ui.contributions@1` (docs/26 §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlKind {
    Toggle,
    Slider,
    Select,
    Timezone,
    Action,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContributionApply {
    pub kind: String,
    pub service: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContributionOption {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContributionImport {
    pub path: String,
    pub sha256: String,
}

/// One control object from the Tweaks descriptor (docs/26 §4.1).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContributionControl {
    pub id: String,
    pub kind: ControlKind,
    pub title: String,
    pub order: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    #[serde(default)]
    pub allow_driving: bool,
    #[serde(rename = "default", default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<ContributionOption>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options_sha256: Option<String>,
    /// Action confirmation message (docs/26 §5), shown before running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub danger: Option<bool>,
    pub apply: ContributionApply,
}

/// One page object from the Network descriptor (docs/26 §4.2).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContributionPage {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub order: u32,
    pub path: String,
    pub sha256: String,
    pub generation: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imports: Vec<ContributionImport>,
}

/// The `ui.contributions@1` descriptor embedded in a signed manifest. A
/// package may contribute to one host in a descriptor; the planner refuses
/// every non-empty descriptor until the registry lane lands.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContributionDescriptor {
    pub contract: String,
    #[serde(default = "default_contribution_schema")]
    pub schema: u32,
    pub host: String,
    pub host_abi: String,
    pub package: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<ContributionControl>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contributions: Vec<ContributionPage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UiSpec {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tiles: Vec<UiTile>,
    /// `ui.contributions@1` descriptors. Planning is refused until the
    /// contribution registry (docs/26 TS0) lands; validation still accepts
    /// them so package manifests can be authored against the shared contract.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contributions: Vec<ContributionDescriptor>,
}

impl UiSpec {
    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty() && self.contributions.is_empty()
    }
}

fn default_capability_version() -> u32 {
    1
}

/// Versioned capability such as `ui.host.tweaks@1`. `version` is the integer
/// capability generation. `requires` may add a `range` expression; providers
/// never carry one (that would be a silent schema widening).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    pub name: String,
    #[serde(default = "default_capability_version")]
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConflictSeverity {
    Hard,
    Soft,
}

impl Default for ConflictSeverity {
    fn default() -> Self {
        ConflictSeverity::Hard
    }
}

/// What a `conflicts.name` identifies. `capability` matches a provided
/// capability generation; `package` matches an installed package id. The kind
/// is explicit so a package-name conflict can never be silently treated as a
/// capability conflict (or vice versa).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConflictKind {
    Capability,
    Package,
}

impl Default for ConflictKind {
    fn default() -> Self {
        ConflictKind::Capability
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Conflict {
    pub name: String,
    #[serde(default = "default_capability_version")]
    pub version: u32,
    #[serde(default)]
    pub kind: ConflictKind,
    #[serde(default)]
    pub severity: ConflictSeverity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
}

/// `replaces` accepts the compact `"id"` spelling and the explicit
/// `{"id": "...", "range": ">=1.2.0"}` spelling. The compact form is an
/// unbounded identity takeover; a range is checked against the installed
/// package version, never dropped.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum ReplaceSpec {
    Id(String),
    Detailed(ReplaceDetail),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReplaceDetail {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
}

impl ReplaceSpec {
    pub fn id(&self) -> &str {
        match self {
            ReplaceSpec::Id(id) => id,
            ReplaceSpec::Detailed(detail) => &detail.id,
        }
    }

    pub fn range(&self) -> Option<&str> {
        match self {
            ReplaceSpec::Id(_) => None,
            ReplaceSpec::Detailed(detail) => detail.range.as_deref(),
        }
    }
}

/// Declarative relations. `provides`, `requires` and `conflicts` are
/// capability generations; `replaces` is a list of package ids/ranges this
/// package supersedes. The planner turns these into dependency / duplicate-
/// package checks; this module rejects internally contradictory or
/// unparseable declarations.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Relations {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<Capability>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<Capability>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<Conflict>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<ReplaceSpec>,
}

impl Relations {
    pub fn is_empty(&self) -> bool {
        self.provides.is_empty()
            && self.requires.is_empty()
            && self.conflicts.is_empty()
            && self.replaces.is_empty()
    }
}

fn default_true() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn default_change_version() -> u32 {
    1
}

/// Privileged, journaled operations the planner implements as ordered
/// primitives. Unknown JSON `kind` values are rejected by serde before this
/// type reaches validation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum SystemChange {
    AccountEnsure {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uid: Option<u32>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        home: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        shell: String,
    },
    AccountRename {
        from: String,
        to: String,
        #[serde(default = "default_true")]
        preserve_uid: bool,
    },
    DataMove {
        from: String,
        to: String,
        #[serde(default = "default_true")]
        preserve_owner: bool,
    },
    UnitReplace {
        unit: String,
        source: String,
        #[serde(default)]
        enable: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<ServiceStart>,
    },
    VendorCopy {
        source: String,
        destination: String,
        sha256: String,
        #[serde(default = "default_mode")]
        mode: u32,
    },
    PreserveAndReplace {
        source: String,
        destination: String,
        sha256: String,
        #[serde(default)]
        preserve_xattrs: bool,
    },
    QmlReplace {
        source: String,
        destination: String,
        /// Exact pinned hash of the vendor destination being replaced.
        /// Required by the planner; it is never inferred from current bytes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
    },
    FileRetire {
        path: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        reason: String,
        /// Exact pinned hash of the known legacy file. Required by the planner.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
    },
    HomeUiRefresh,
    WifiNamespaceMigrate {
        #[serde(default = "default_change_version")]
        version: u32,
    },
}

/// Adoption descriptor: the legacy package id whose verified inventory this
/// package imports, and the absolute inventory root to verify.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdoptSpec {
    pub legacy_id: String,
    pub inventory_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ValidationLevel {
    Unvalidated,
    #[serde(alias = "offline-only", alias = "offline")]
    OfflineValidated,
    #[serde(alias = "VM-validated", alias = "vm")]
    VmValidated,
    #[serde(alias = "car")]
    CarValidated,
    #[serde(alias = "WIP")]
    Wip,
}

impl Default for ValidationLevel {
    fn default() -> Self {
        ValidationLevel::Unvalidated
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationFacet {
    pub name: String,
    #[serde(default)]
    pub level: ValidationLevel,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// docs/25's example allows facets as plain strings; the richer object form
/// adds a per-facet level and note. Both normalize to the same struct so a
/// string facet is never dropped.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum ValidationFacetValue {
    Name(String),
    Detailed {
        name: String,
        #[serde(default)]
        level: ValidationLevel,
        #[serde(default)]
        note: String,
    },
}

fn deserialize_validation_facets<'de, D>(
    deserializer: D,
) -> std::result::Result<Vec<ValidationFacet>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let values = Vec::<ValidationFacetValue>::deserialize(deserializer)?;
    Ok(values
        .into_iter()
        .map(|value| match value {
            ValidationFacetValue::Name(name) => ValidationFacet {
                name,
                level: ValidationLevel::Unvalidated,
                note: String::new(),
            },
            ValidationFacetValue::Detailed { name, level, note } => {
                ValidationFacet { name, level, note }
            }
        })
        .collect())
}

/// Evidence labels are per-facet; there is deliberately no single trusted
/// boolean. The UI presents the level next to its facet.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ValidationSpec {
    #[serde(default)]
    pub level: ValidationLevel,
    #[serde(
        default,
        deserialize_with = "deserialize_validation_facets",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub facets: Vec<ValidationFacet>,
}

impl ValidationSpec {
    pub fn is_default(&self) -> bool {
        self.level == ValidationLevel::Unvalidated && self.facets.is_empty()
    }
}

/// Parsed schema-1/schema-2 manifest. Use [`Manifest::from_json`] for bundle
/// bytes so the schema-1 key-presence and mixed-prior checks run; the derived
/// deserializer is for trusted round-trips of an already-parsed value.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub id: String,
    pub version: String,
    #[serde(default = "default_class")]
    pub class: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub firmware: Vec<String>,
    #[serde(default = "default_arch")]
    pub arch: Vec<String>,
    #[serde(default)]
    pub manager_min: String,
    #[serde(default)]
    pub protected: bool,
    #[serde(default)]
    pub removable: bool,
    #[serde(default)]
    pub requires_reboot: bool,
    #[serde(default)]
    pub default_install: bool,
    #[serde(default)]
    pub payload: Vec<PayloadFile>,
    #[serde(default)]
    pub files: Vec<FileSpec>,
    #[serde(default)]
    pub operations: Vec<OperationSpec>,
    #[serde(default)]
    pub services: Vec<ServiceSpec>,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub data: Vec<DataDir>,
    /// Schema 2: maintained identity family, e.g. `scourge.wifi`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub lineage: String,
    /// Schema 2: `package` or `system`. Empty on schema 1, where it is
    /// inferred from `class` by `effective_scope()`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scope: String,
    /// Schema 2: HomeScreen tiles. Empty is valid (no UI).
    #[serde(default, skip_serializing_if = "UiSpec::is_empty")]
    pub ui: UiSpec,
    /// Schema 2: capability / package relations.
    #[serde(default, skip_serializing_if = "Relations::is_empty")]
    pub relations: Relations,
    /// Schema 2: ordered privileged operations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub system_changes: Vec<SystemChange>,
    /// Schema 2: optional legacy adoption descriptor. docs/25's example uses
    /// `"adopt": []`; the canonical descriptor is one object. Both spellings
    /// normalize to a zero-or-one-element list so no separate shape reaches
    /// the planner. An empty array means "no adoption".
    #[serde(default, deserialize_with = "deserialize_adopt", skip_serializing_if = "Vec::is_empty")]
    pub adopt: Vec<AdoptSpec>,
    /// Schema 2: per-facet evidence labels.
    #[serde(default, skip_serializing_if = "ValidationSpec::is_default")]
    pub validation: ValidationSpec,
}

fn deserialize_adopt<'de, D>(deserializer: D) -> std::result::Result<Vec<AdoptSpec>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum AdoptValue {
        One(AdoptSpec),
        Many(Vec<AdoptSpec>),
    }
    match Option::<AdoptValue>::deserialize(deserializer)? {
        None => Ok(Vec::new()),
        Some(AdoptValue::One(spec)) => Ok(vec![spec]),
        Some(AdoptValue::Many(specs)) => Ok(specs),
    }
}

fn default_class() -> String {
    "app".to_string()
}

fn default_arch() -> Vec<String> {
    vec!["x86_64".to_string()]
}

impl Manifest {
    /// Parse and validate a manifest document. This is the entry point that
    /// enforces the schema-1 compatibility rule: schema-2-only keys may not
    /// appear in a schema-1 document, even when their value would be the
    /// default. `Bundle::open` uses this path.
    ///
    /// Schema 1 stays valid and keeps working unchanged. Schema 2 is
    /// additive: the new fields default to empty on schema 1, and the new
    /// service spellings are canonical in schema 2 (schema 1 also accepts
    /// them, while its `enabled`/`active` spellings remain aliases;
    /// `active: true` maps to `start: "require"` to preserve schema-1 rollback.
    /// `start: "require"`, `runtime_control`, the `any_of` prior kind and the
    /// top-level
    /// schema-2 fields are rejected in a schema-1 document.
    pub fn from_json(bytes: &[u8]) -> Result<Manifest> {
        let value: serde_json::Value =
            serde_json::from_slice(bytes).context("manifest is not valid JSON")?;
        reject_mixed_prior_inventory(&value)?;
        reject_system_change_unit_extras(&value)?;
        reject_schema1_schema2_keys(&value)?;
        reject_schema2_legacy_services(&value)?;
        let manifest: Manifest = serde_json::from_value(value)
            .context("manifest does not match the package schema")?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// The effective scope: schema 2 states it explicitly, schema 1 infers it
    /// from the package class (platform/mod packages are system modifications,
    /// everything else is a package).
    pub fn effective_scope(&self) -> &str {
        if !self.scope.is_empty() {
            return &self.scope;
        }
        match self.class.as_str() {
            "mod" | "platform" => "system",
            _ => "package",
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.schema != SCHEMA_1 && self.schema != SCHEMA_2 {
            bail!(
                "unsupported manifest schema {} (want {} or {})",
                self.schema,
                SCHEMA_1,
                SCHEMA_2
            );
        }
        if !valid_id(&self.id) {
            bail!("invalid package id: {}", self.id);
        }
        validate_package_version(&self.version)?;
        if !matches!(
            self.class.as_str(),
            "app" | "mod" | "runtime" | "task" | "platform"
        ) {
            bail!("unknown package class: {}", self.class);
        }
        if self.protected && self.removable {
            bail!("a protected package cannot be removable");
        }
        if self.schema == SCHEMA_1 {
            self.reject_schema2_values()?;
        } else {
            self.require_schema2_fields()?;
        }
        self.validate_scope()?;
        if self.firmware.is_empty() {
            bail!("manifest lists no compatible firmware");
        }
        if self.arch.is_empty() {
            bail!("manifest lists no architecture");
        }
        let mut payload_paths = HashSet::new();
        for p in &self.payload {
            validate_payload_path(&p.path)?;
            if !payload_paths.insert(p.path.clone()) {
                bail!("duplicate payload member: {}", p.path);
            }
            if p.sha256.len() != 64 || !p.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                bail!("invalid sha256 for payload member {}", p.path);
            }
            if p.size > 64 * 1024 * 1024 {
                bail!("payload member is larger than the 64 MiB v1 limit: {}", p.path);
            }
        }
        let mut destinations = HashSet::new();
        for f in &self.files {
            validate_destination(&f.destination)?;
            if util::is_protected_system_path(&f.destination) {
                bail!(
                    "{} is platform-owned and may only be changed by a built-in operation",
                    f.destination
                );
            }
            if !destinations.insert(f.destination.clone()) {
                bail!("duplicate destination: {}", f.destination);
            }
            if !payload_paths.contains(&f.payload) {
                bail!("file spec references unknown payload member: {}", f.payload);
            }
            if f.sha256.len() != 64 || !f.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                bail!("invalid sha256 for destination {}", f.destination);
            }
            if f.mode & !0o7777 != 0 {
                bail!("invalid mode on {}: {:o}", f.destination, f.mode);
            }
            match &f.prior {
                PriorState::Sha256 { value } => {
                    validate_sha256("prior", value)?;
                }
                PriorState::AnyOf { values } => {
                    if values.is_empty() {
                        bail!("prior any_of on {} has no hashes", f.destination);
                    }
                    let mut prior_hashes = HashSet::new();
                    for hash in values {
                        validate_sha256("prior any_of", hash)?;
                        if !prior_hashes.insert(hash.as_str()) {
                            bail!("duplicate prior hash on {}", f.destination);
                        }
                    }
                }
                PriorState::Absent | PriorState::Installed => {}
            }
        }
        let mut op_names = HashSet::new();
        for op in &self.operations {
            if op.name.trim().is_empty() {
                bail!("empty operation name");
            }
            if !op_names.insert((op.name.clone(), op.version)) {
                bail!("duplicate operation {}@{}", op.name, op.version);
            }
        }
        self.validate_services()?;
        for request in &self.permissions.micom {
            if request.binary.trim().is_empty() || request.operations.is_empty() {
                bail!("MICOM request has an empty binary or operation list");
            }
        }
        self.validate_data()?;
        self.validate_adopt()?;
        self.validate_ui()?;
        self.validate_relations()?;
        self.validate_system_changes()?;
        self.validate_validation_facets()?;
        crate::netpolicy::validate_declarations(&self.id, &self.services)?;
        Ok(())
    }

    fn reject_schema2_values(&self) -> Result<()> {
        if !self.lineage.is_empty() {
            bail!("schema 1 manifest may not declare lineage");
        }
        if !self.scope.is_empty() {
            bail!("schema 1 manifest may not declare scope");
        }
        if !self.ui.is_empty() {
            bail!("schema 1 manifest may not declare ui");
        }
        if !self.relations.is_empty() {
            bail!("schema 1 manifest may not declare relations");
        }
        if !self.system_changes.is_empty() {
            bail!("schema 1 manifest may not declare system_changes");
        }
        if !self.adopt.is_empty() {
            bail!("schema 1 manifest may not declare adopt");
        }
        if !self.validation.is_default() {
            bail!("schema 1 manifest may not declare validation");
        }
        for service in &self.services {
            if service.runtime_control {
                bail!(
                    "schema 1 service {} may not declare runtime_control",
                    service.unit
                );
            }
            if !service.listen.is_empty() {
                bail!(
                    "schema 1 service {} may not declare listen",
                    service.unit
                );
            }
            // `start: "require"` is the canonical serialization of the
            // schema-1 `active: true` alias, so it is allowed and interpreted.
            // The schema-2-only `runtime_control` remains rejected above.
        }
        for file in &self.files {
            if matches!(file.prior, PriorState::AnyOf { .. }) {
                bail!(
                    "schema 1 file {} may not declare prior kind any_of",
                    file.destination
                );
            }
        }
        Ok(())
    }

    fn require_schema2_fields(&self) -> Result<()> {
        if self.lineage.trim().is_empty() {
            bail!("schema 2 manifest requires a lineage");
        }
        if !valid_lineage(&self.lineage) {
            bail!("invalid package lineage: {}", self.lineage);
        }
        if self.scope.trim().is_empty() {
            bail!("schema 2 manifest requires a scope");
        }
        Ok(())
    }

    fn validate_scope(&self) -> Result<()> {
        let scope = self.effective_scope();
        if !matches!(scope, "package" | "system") {
            bail!("unknown package scope: {}", scope);
        }
        let allowed = match self.class.as_str() {
            "app" => matches!(scope, "package" | "system"),
            "mod" | "platform" => scope == "system",
            "runtime" | "task" => scope == "package",
            _ => false,
        };
        if !allowed {
            bail!("class {} cannot use scope {}", self.class, scope);
        }
        Ok(())
    }

    fn validate_services(&self) -> Result<()> {
        for s in &self.services {
            if s.unit.trim().is_empty()
                || !s.unit.ends_with(".service")
                || s.unit.contains('/')
                || s.unit.chars().any(|c| c.is_whitespace())
            {
                bail!("invalid service unit: {}", s.unit);
            }
            // v1 may only enable/restart a unit the package itself installs.
            // Toggling an arbitrary vendor unit is a privileged action we do
            // not express in a data-only manifest.
            if !self
                .files
                .iter()
                .any(|f| f.destination.ends_with(&format!("/{}", s.unit)))
            {
                bail!(
                    "service {} is not installed by this package's file list",
                    s.unit
                );
            }
            // Enable/restart is a manager action on a unit the package
            // installs. It must never reach a manager unit, even one a
            // manifest claims to install: the file gate rejects that too.
            if util::is_reserved_unit(&s.unit) {
                bail!("service {} is a reserved manager unit", s.unit);
            }
        }
        Ok(())
    }

    fn validate_data(&self) -> Result<()> {
        let mut paths = HashSet::new();
        for d in &self.data {
            validate_data_path(&d.path)?;
            if !paths.insert(d.path.clone()) {
                bail!("duplicate data path: {}", d.path);
            }
        }
        Ok(())
    }

    fn validate_adopt(&self) -> Result<()> {
        if self.adopt.len() > 1 {
            bail!("schema 2 accepts at most one adoption descriptor");
        }
        let Some(adopt) = self.adopt.first() else {
            return Ok(());
        };
        if !valid_id(&adopt.legacy_id) {
            bail!("invalid adoption legacy id: {}", adopt.legacy_id);
        }
        if adopt.legacy_id == self.id {
            bail!("adoption legacy id must differ from the package id");
        }
        validate_destination(&adopt.inventory_path)?;
        if util::is_protected_system_path(&adopt.inventory_path) {
            bail!(
                "adoption inventory path is platform-owned: {}",
                adopt.inventory_path
            );
        }
        Ok(())
    }

    fn validate_ui(&self) -> Result<()> {
        if self.ui.is_empty() {
            return Ok(());
        }
        if matches!(self.class.as_str(), "mod" | "runtime" | "task") && !self.ui.tiles.is_empty()
        {
            bail!("class {} packages cannot declare UI tiles", self.class);
        }
        let mut ids = HashSet::new();
        for tile in &self.ui.tiles {
            if !valid_id(&tile.tile_id) {
                bail!("invalid tile id: {}", tile.tile_id);
            }
            if !ids.insert(tile.tile_id.clone()) {
                bail!("duplicate tile id: {}", tile.tile_id);
            }
            if tile.display_name.trim().is_empty() {
                bail!("tile {} has an empty display_name", tile.tile_id);
            }
            if tile.qml_generation < 1 {
                bail!(
                    "tile {} has qml_generation {} (minimum 1)",
                    tile.tile_id,
                    tile.qml_generation
                );
            }
            self.validate_tile_path(&tile.tile_id, "tile_qml", &tile.tile_qml)?;
            self.validate_tile_path(&tile.tile_id, "page_qml", &tile.page_qml)?;
            self.validate_tile_path(&tile.tile_id, "icon", &tile.icon)?;
        }
        let mut controls = HashSet::new();
        for descriptor in &self.ui.contributions {
            validate_contribution_descriptor(&self.id, descriptor)?;
            let host = descriptor.host.clone();
            for control in &descriptor.controls {
                if !controls.insert((host.clone(), control.id.clone())) {
                    bail!("duplicate control ({}, {})", host, control.id);
                }
            }
            for page in &descriptor.contributions {
                if !controls.insert((host.clone(), page.id.clone())) {
                    bail!("duplicate control ({}, {})", host, page.id);
                }
            }
        }
        Ok(())
    }

    fn validate_tile_path(&self, tile_id: &str, kind: &str, path: &str) -> Result<()> {
        if path.is_empty() {
            bail!("tile {} has an empty {kind}", tile_id);
        }
        if path.starts_with('/') {
            validate_destination(path)?;
            if !self.files.iter().any(|f| f.destination == path) {
                bail!(
                    "tile {} {kind} is not a package-owned destination: {}",
                    tile_id,
                    path
                );
            }
            return Ok(());
        }
        let prefix = format!("scourge-packages/{}/", self.id);
        if !path.starts_with(&prefix) {
            bail!(
                "tile {} {kind} must be package-owned or under {}: {}",
                tile_id,
                prefix,
                path
            );
        }
        validate_payload_path(path)?;
        if path.len() <= prefix.len() {
            bail!("tile {} {kind} has no file name: {}", tile_id, path);
        }
        Ok(())
    }

    fn validate_relations(&self) -> Result<()> {
        let mut provides = HashSet::new();
        for capability in &self.relations.provides {
            validate_capability(capability)?;
            if capability.range.is_some() {
                bail!(
                    "provided capability {} may not declare a range; provide an exact version",
                    capability.name
                );
            }
            if !provides.insert((capability.name.clone(), capability.version)) {
                bail!(
                    "duplicate provided capability {}@{}",
                    capability.name,
                    capability.version
                );
            }
        }
        let mut requires = HashSet::new();
        for capability in &self.relations.requires {
            validate_capability(capability)?;
            if let Some(range) = &capability.range {
                validate_version_range(range)?;
            }
            let key = (
                capability.name.clone(),
                capability.version,
                capability.range.clone(),
            );
            if !requires.insert(key) {
                bail!(
                    "duplicate required capability {}@{}",
                    capability.name,
                    capability.version
                );
            }
        }
        let mut conflicts = HashSet::new();
        for conflict in &self.relations.conflicts {
            match conflict.kind {
                ConflictKind::Capability => {
                    if !valid_capability_name(&conflict.name) {
                        bail!("invalid capability name: {}", conflict.name);
                    }
                }
                ConflictKind::Package => {
                    if !valid_id(&conflict.name) {
                        bail!("invalid conflicted package id: {}", conflict.name);
                    }
                    if conflict.range.is_none() {
                        bail!(
                            "package conflict {} must declare an explicit version range; refusing to ignore its version",
                            conflict.name
                        );
                    }
                }
            }
            if conflict.version == 0 {
                bail!("capability {} has version 0", conflict.name);
            }
            if let Some(range) = &conflict.range {
                validate_version_range(range)?;
            }
            let key = (
                conflict.name.clone(),
                conflict.version,
                conflict.kind,
                conflict.range.clone(),
            );
            if !conflicts.insert(key) {
                bail!(
                    "duplicate conflict capability {}@{}",
                    conflict.name,
                    conflict.version
                );
            }
            if conflict.kind == ConflictKind::Capability {
                let overlaps_provide = provides.iter().any(|(name, version)| {
                    name == &conflict.name
                        && match &conflict.range {
                            Some(range) => version_matches_capability(range, *version)
                                .unwrap_or(false),
                            None => *version == conflict.version,
                        }
                });
                if overlaps_provide {
                    bail!(
                        "package conflicts with a capability it provides: {}@{}",
                        conflict.name,
                        conflict.version
                    );
                }
                let overlaps_require = requires.iter().any(|(name, version, range)| {
                    name == &conflict.name
                        && match &conflict.range {
                            Some(conflict_range) => match range {
                                Some(require_range) => ranges_overlap(
                                    conflict_range,
                                    require_range,
                                )
                                .unwrap_or(false),
                                None => version_matches_capability(
                                    conflict_range,
                                    *version,
                                )
                                .unwrap_or(false),
                            },
                            None => match range {
                                Some(require_range) => version_matches_capability(
                                    require_range,
                                    conflict.version,
                                )
                                .unwrap_or(false),
                                None => *version == conflict.version,
                            },
                        }
                });
                if overlaps_require {
                    bail!(
                        "package requires and conflicts with the same capability: {}@{}",
                        conflict.name,
                        conflict.version
                    );
                }
            }
        }
        let mut replaces = HashSet::new();
        for replace in &self.relations.replaces {
            let id = replace.id();
            if !valid_id(id) {
                bail!("invalid replaced package id: {id}");
            }
            if id == self.id {
                bail!("package cannot replace itself");
            }
            if let Some(range) = replace.range() {
                validate_version_range(range)?;
            }
            if !replaces.insert(id.to_string()) {
                bail!("duplicate replaced package id: {id}");
            }
        }
        Ok(())
    }

    fn validate_system_changes(&self) -> Result<()> {
        for (index, change) in self.system_changes.iter().enumerate() {
            match change {
                SystemChange::AccountEnsure {
                    name,
                    uid: _,
                    home,
                    shell,
                } => {
                    validate_account_name(name)?;
                    if !home.is_empty() {
                        validate_data_path(home)?;
                    }
                    if !shell.is_empty() {
                        validate_absolute_path(shell)?;
                    }
                }
                SystemChange::AccountRename {
                    from,
                    to,
                    preserve_uid: _,
                } => {
                    validate_account_name(from)?;
                    validate_account_name(to)?;
                    if from == to {
                        bail!("account-rename {index} has identical source and destination");
                    }
                }
                SystemChange::DataMove {
                    from,
                    to,
                    preserve_owner: _,
                } => {
                    validate_data_path(from)?;
                    validate_data_path(to)?;
                    if from == to {
                        bail!("data-move {index} has identical source and destination");
                    }
                }
                SystemChange::UnitReplace { unit, source, .. } => {
                    validate_unit_name(unit)?;
                    self.validate_owned_file("unit-replace source", source)?;
                    if !source.ends_with(&format!("/{unit}")) {
                        bail!(
                            "unit-replace source {} does not name {}",
                            source,
                            unit
                        );
                    }
                    // Unit-replace installs to /etc/systemd/system/<unit>, so
                    // the unit name decides the destination it reaches.
                    if util::is_reserved_manager_path(&format!("/etc/systemd/system/{unit}")) {
                        bail!("unit-replace may not replace reserved manager unit {unit}");
                    }
                }
                SystemChange::VendorCopy {
                    source,
                    destination,
                    sha256,
                    mode,
                } => {
                    validate_vendor_source(source)?;
                    validate_package_owned_system_destination(&self.id, destination)?;
                    if source == destination {
                        bail!("vendor-copy source and destination are identical: {source}");
                    }
                    validate_sha256("vendor-copy", sha256)?;
                    validate_mode("vendor-copy", *mode)?;
                }
                SystemChange::PreserveAndReplace {
                    source,
                    destination,
                    sha256,
                    preserve_xattrs: _,
                } => {
                    self.validate_owned_file("preserve-and-replace source", source)?;
                    validate_system_destination(destination)?;
                    validate_sha256("preserve-and-replace", sha256)?;
                }
                SystemChange::QmlReplace {
                    source,
                    destination,
                    sha256,
                } => {
                    self.validate_owned_file("qml-replace source", source)?;
                    validate_system_destination(destination)?;
                    if let Some(sha256) = sha256 {
                        validate_sha256("qml-replace prior", sha256)?;
                    }
                }
                SystemChange::FileRetire {
                    path,
                    reason: _,
                    sha256,
                } => {
                    validate_system_destination(path)?;
                    if let Some(sha256) = sha256 {
                        validate_sha256("file-retire prior", sha256)?;
                    }
                }
                SystemChange::HomeUiRefresh => {}
                SystemChange::WifiNamespaceMigrate { version } => {
                    if *version != 1 {
                        bail!("unsupported wifi-namespace-migrate version {version}");
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_owned_file(&self, label: &str, path: &str) -> Result<()> {
        validate_destination(path)?;
        if !self.files.iter().any(|f| f.destination == path) {
            bail!("{label} {path} is not installed by this package");
        }
        Ok(())
    }

    fn validate_validation_facets(&self) -> Result<()> {
        let mut names = HashSet::new();
        for facet in &self.validation.facets {
            if facet.name.trim().is_empty() || facet.name.len() > 128 {
                bail!("invalid validation facet name: {}", facet.name);
            }
            if !names.insert(facet.name.clone()) {
                bail!("duplicate validation facet: {}", facet.name);
            }
        }
        Ok(())
    }

    pub fn is_compatible(&self, firmware: &str) -> bool {
        self.firmware.iter().any(|f| f == firmware)
    }
}

/// Validate one `ui.contributions@1` descriptor against the TS0 contract
/// (docs/26). The planner still refuses every descriptor, but a manifest
/// authoring tool must not be able to embed a shape the hosts will reject.
fn validate_contribution_descriptor(
    manifest_id: &str,
    descriptor: &ContributionDescriptor,
) -> Result<()> {
    if descriptor.contract != "ui.contributions@1" {
        bail!(
            "unsupported ui contribution contract: {}",
            descriptor.contract
        );
    }
    if descriptor.schema != default_contribution_schema() {
        bail!(
            "unsupported ui contribution schema: {}",
            descriptor.schema
        );
    }
    if descriptor.package != manifest_id {
        bail!(
            "contribution descriptor claims package {} but the manifest id is {}",
            descriptor.package,
            manifest_id
        );
    }
    match (
        descriptor.host.as_str(),
        descriptor.host_abi.as_str(),
        descriptor.kind.as_str(),
    ) {
        ("tweaks", "ui.host.tweaks@1", "control") => {
            if descriptor.controls.is_empty() {
                bail!("tweaks control descriptor has no controls");
            }
            if !descriptor.contributions.is_empty() {
                bail!("tweaks control descriptor may not carry pages");
            }
            for control in &descriptor.controls {
                validate_contribution_control(control)?;
            }
        }
        ("network", "ui.host.network@1", "page") => {
            if descriptor.contributions.is_empty() {
                bail!("network page descriptor has no pages");
            }
            if !descriptor.controls.is_empty() {
                bail!("network page descriptor may not carry controls");
            }
            for page in &descriptor.contributions {
                validate_contribution_page(manifest_id, page)?;
            }
        }
        _ => bail!(
            "unsupported ui contribution host/abi/type combination: {}/{}/{}",
            descriptor.host,
            descriptor.host_abi,
            descriptor.kind
        ),
    }
    Ok(())
}

fn contribution_order(order: u32, id: &str) -> Result<()> {
    if order > 10_000 {
        bail!("contribution {id} order {order} is outside 0..10000");
    }
    Ok(())
}

fn valid_contribution_id(id: &str) -> bool {
    valid_id(id) && !id.contains("..")
}

fn valid_lower_sha256(value: &str, label: &str) -> Result<()> {
    if value.len() != 64
        || !value
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    {
        bail!("{label} is not a lowercase SHA-256: {value}");
    }
    Ok(())
}

fn valid_contribution_path(path: &str, package: &str, kind: &str) -> Result<()> {
    if path.contains('%') || path.contains('?') || path.contains('#') || path.contains("..") {
        bail!("contribution {kind} path contains a URL escape or traversal: {path}");
    }
    util::reject_raw_path_components(path, &format!("contribution {kind} path"), false)?;
    let prefix = format!("scourge-packages/{package}/");
    if !path.starts_with(&prefix) {
        bail!("contribution {kind} path must be under {prefix}: {path}");
    }
    Ok(())
}

fn validate_contribution_control(control: &ContributionControl) -> Result<()> {
    if !valid_contribution_id(&control.id) {
        bail!("invalid control id: {}", control.id);
    }
    if control.title.trim().is_empty() || control.title.len() > 120 {
        bail!("control {} has an invalid title", control.id);
    }
    if control.description.len() > 500 {
        bail!("control {} description is too long", control.id);
    }
    if control.group.len() > 80 {
        bail!("control {} group is too long", control.id);
    }
    contribution_order(control.order, &control.id)?;
    if control.apply.kind != "http" {
        bail!(
            "control {} apply kind must be http (descriptors never carry URLs)",
            control.id
        );
    }
    if !valid_id(&control.apply.service) {
        bail!(
            "control {} names an invalid apply service: {}",
            control.id,
            control.apply.service
        );
    }
    let numeric = control.min.is_some()
        || control.max.is_some()
        || control.step.is_some()
        || control.base.is_some()
        || control.unit.is_some();
    match control.kind {
        ControlKind::Toggle => {
            if !matches!(control.default_value, Some(serde_json::Value::Bool(_))) {
                bail!("toggle control {} requires a boolean default", control.id);
            }
            if numeric || control.options.is_some() || control.confirm.is_some() {
                bail!("toggle control {} carries a value shape", control.id);
            }
        }
        ControlKind::Slider => {
            let (min, max, step, base, unit, default) = match (
                control.min,
                control.max,
                control.step,
                control.base,
                control.unit.as_deref(),
                control.default_value.as_ref().and_then(|v| v.as_i64()),
            ) {
                (Some(min), Some(max), Some(step), Some(base), Some(unit), Some(default)) => {
                    (min, max, step, base, unit, default)
                }
                _ => bail!(
                    "slider control {} requires integer min, max, step, base, unit and default",
                    control.id
                ),
            };
            if step <= 0 {
                bail!("slider control {} has a non-positive step", control.id);
            }
            if min > max || default < min || default > max {
                bail!("slider control {} default is outside min..max", control.id);
            }
            if (default - base) % step != 0 {
                bail!(
                    "slider control {} default is not base + n*step",
                    control.id
                );
            }
            if unit.trim().is_empty() || unit.len() > 16 {
                bail!("slider control {} has an invalid unit", control.id);
            }
            if control.options.is_some() || control.confirm.is_some() {
                bail!("slider control {} carries a select/action shape", control.id);
            }
        }
        ControlKind::Select => {
            let options = control
                .options
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("select control {} requires options", control.id))?;
            if options.is_empty() || options.len() > 256 {
                bail!("select control {} has an invalid option count", control.id);
            }
            let mut option_ids = HashSet::new();
            for option in options {
                if !valid_name(&option.id, 64) || option.label.trim().is_empty() {
                    bail!(
                        "select control {} has an invalid option {}",
                        control.id,
                        option.id
                    );
                }
                if !option_ids.insert(option.id.clone()) {
                    bail!(
                        "duplicate option id on control {}: {}",
                        control.id,
                        option.id
                    );
                }
            }
            let default = control
                .default_value
                .as_ref()
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    anyhow::anyhow!("select control {} requires a string default", control.id)
                })?;
            if !option_ids.contains(default) {
                bail!(
                    "select control {} default {} is not one of its options",
                    control.id,
                    default
                );
            }
            if numeric || control.confirm.is_some() {
                bail!("select control {} carries a numeric/action shape", control.id);
            }
        }
        ControlKind::Timezone => {
            if !matches!(control.default_value, Some(serde_json::Value::String(_))) {
                bail!(
                    "timezone control {} requires a string default",
                    control.id
                );
            }
            let file = control.options_file.as_deref().ok_or_else(|| {
                anyhow::anyhow!("timezone control {} requires options_file", control.id)
            })?;
            if file.starts_with('/')
                || file.contains("..")
                || file.contains('%')
                || file.contains('?')
                || file.contains('#')
                || !file.ends_with(".json")
            {
                bail!("timezone control {} has an invalid options_file", control.id);
            }
            let hash = control.options_sha256.as_deref().ok_or_else(|| {
                anyhow::anyhow!("timezone control {} requires options_sha256", control.id)
            })?;
            valid_lower_sha256(hash, "timezone options_sha256")?;
            if numeric || control.options.is_some() || control.confirm.is_some() {
                bail!("timezone control {} carries a value shape", control.id);
            }
        }
        ControlKind::Action => {
            let confirm = control.confirm.as_deref().ok_or_else(|| {
                anyhow::anyhow!(
                    "action control {} requires an explicit confirm message",
                    control.id
                )
            })?;
            if confirm.trim().is_empty() || confirm.len() > 240 {
                bail!("action control {} has an invalid confirm message", control.id);
            }
            if control.default_value.is_some() || numeric || control.options.is_some() {
                bail!("action control {} carries a value shape", control.id);
            }
            if control.options_file.is_some() || control.options_sha256.is_some() {
                bail!("action control {} carries a timezone shape", control.id);
            }
        }
    }
    if control.kind != ControlKind::Action && control.danger.is_some() {
        bail!("only action controls may declare danger: {}", control.id);
    }
    Ok(())
}

fn validate_contribution_page(manifest_id: &str, page: &ContributionPage) -> Result<()> {
    if !valid_contribution_id(&page.id) {
        bail!("invalid page id: {}", page.id);
    }
    if page.kind != "page" {
        bail!("network contribution {} is not type=page", page.id);
    }
    if page.title.trim().is_empty() || page.title.len() > 120 {
        bail!("page {} has an invalid title", page.id);
    }
    contribution_order(page.order, &page.id)?;
    let expected = format!("scourge-packages/{manifest_id}/Page.qml");
    if page.path != expected {
        bail!("page {} path must be {expected}", page.id);
    }
    valid_lower_sha256(&page.sha256, "page sha256")?;
    if page.generation.is_empty()
        || page.generation.len() > 64
        || !page
            .generation
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
    {
        bail!("page {} has an invalid generation", page.id);
    }
    let mut imports = HashSet::new();
    for import in &page.imports {
        valid_contribution_path(&import.path, manifest_id, "import")?;
        if !(import.path.ends_with(".qml") || import.path.ends_with(".js")) {
            bail!("page {} import is not QML/JS: {}", page.id, import.path);
        }
        if import.path == page.path {
            bail!("page {} may not import itself", page.id);
        }
        if !imports.insert(import.path.clone()) {
            bail!("page {} has a duplicate import: {}", page.id, import.path);
        }
        valid_lower_sha256(&import.sha256, "page import sha256")?;
    }
    Ok(())
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
        && id
            .chars()
            .next()
            .map(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            .unwrap_or(false)
}

fn valid_name(name: &str, max_len: usize) -> bool {
    !name.is_empty()
        && name.len() <= max_len
        && name
            .chars()
            .all(|c| {
                c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || matches!(c, '-' | '.' | '_')
            })
        && name
            .chars()
            .next()
            .map(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            .unwrap_or(false)
}

fn valid_lineage(lineage: &str) -> bool {
    valid_name(lineage, 128) && !lineage.split('.').any(|segment| segment.is_empty())
}

fn valid_capability_name(name: &str) -> bool {
    valid_name(name, 128) && !name.split('.').any(|segment| segment.is_empty())
}

/// The two settings hosts named by docs/25 §6. Accept the bare capability
/// name or the `name@1` spelling used in prose, but nothing else: a
/// contribution for an unknown host is rejected instead of being forwarded.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RangeOp {
    Eq,
    Gt,
    Ge,
    Lt,
    Le,
    Caret,
    Tilde,
}

#[derive(Debug, Clone)]
struct Comparator {
    op: RangeOp,
    version: Vec<u64>,
}

/// A package version: numeric core plus an optional pre-release and optional
/// build metadata.
///
/// Grammar: `\d+\.\d+\.\d+((-?)dev|(-?)rc\d+)?(\+[0-9a-f]{7,40})?`. The
/// pre-release may be written with or without the separating dash
/// (`1.2.1rc1` and `1.2.1-rc1` are the same version), and `+` metadata carries
/// a short or full commit. Anything else — `1.2.1-alpha`, `1.2.1+build`,
/// `1.2.1+ABC1234`, `1.2.1+bad` — is rejected rather than silently treated as
/// the bare numeric core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageVersion {
    /// Exactly three numeric components. Range comparison uses only these.
    pub core: [u64; 3],
    /// `dev` or `rc<n>`, if present.
    pub pre: Option<String>,
    /// Lowercase hex build metadata, if present.
    pub build: Option<String>,
}

impl PackageVersion {
    pub fn parse(value: &str) -> Result<PackageVersion> {
        if value.is_empty() {
            bail!("package version is empty");
        }
        if value.trim() != value {
            bail!("package version `{value}` has surrounding whitespace");
        }
        if value.matches('+').count() > 1 {
            bail!("package version `{value}` has more than one `+`");
        }
        let (head, build) = match value.split_once('+') {
            Some((head, meta)) => {
                if !(7..=40).contains(&meta.len())
                    || !meta.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
                {
                    bail!(
                        "package version `{value}` has an unknown build suffix `{meta}` \
                         (want 7-40 lowercase hex commit characters)"
                    );
                }
                (head, Some(meta.to_string()))
            }
            None => (value, None),
        };
        let (core_text, pre_text) = split_version_core(head)
            .with_context(|| format!("package version `{value}`"))?;
        let mut parts = core_text.split('.');
        let mut core = [0u64; 3];
        let mut count = 0;
        for part in parts.by_ref() {
            if count == 3 {
                bail!("package version `{value}` has more than three numeric components");
            }
            core[count] = parse_version_number(part)
                .with_context(|| format!("package version `{value}`"))?;
            count += 1;
        }
        if count != 3 {
            bail!("package version `{value}` needs three numeric components (x.y.z)");
        }
        let pre = match pre_text {
            None => None,
            Some(pre) => {
                let pre = pre.strip_prefix('-').unwrap_or(pre);
                if pre == "dev" {
                    Some("dev".to_string())
                } else if let Some(number) = pre.strip_prefix("rc") {
                    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
                        bail!("package version `{value}` has an unknown suffix `{pre}`");
                    }
                    Some(format!("rc{number}"))
                } else {
                    bail!("package version `{value}` has an unknown suffix `{pre}`");
                }
            }
        };
        Ok(PackageVersion { core, pre, build })
    }

    pub fn core(&self) -> Vec<u64> {
        self.core.to_vec()
    }
}

/// Split a version head into its numeric core text and its optional
/// pre-release suffix, without validating either part.
fn split_version_core(text: &str) -> Result<(&str, Option<&str>)> {
    let bytes = text.as_bytes();
    let mut i = 0;
    for part in 0..3 {
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            bail!("`{text}` does not start with a numeric version core");
        }
        if part < 2 {
            if bytes.get(i) != Some(&b'.') {
                bail!("`{text}` needs three dot-separated numeric components");
            }
            i += 1;
        }
    }
    let (core, rest) = text.split_at(i);
    Ok((core, if rest.is_empty() { None } else { Some(rest) }))
}

fn parse_version_number(part: &str) -> Result<u64> {
    if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
        bail!("invalid version component `{part}`");
    }
    part.parse::<u64>()
        .map_err(|_| anyhow::anyhow!("version component `{part}` is too large"))
}

/// Numeric core of a package version. This is the range-comparison key; build
/// metadata and the pre-release label never change ordering.
pub fn package_version_core(value: &str) -> Result<Vec<u64>> {
    Ok(PackageVersion::parse(value)?.core())
}

pub fn validate_package_version(value: &str) -> Result<()> {
    PackageVersion::parse(value).map(|_| ())
}

/// Range operands stay lenient about component count so capability ranges such
/// as `>=2` keep parsing; a pre-release or build suffix is accepted and
/// ignored, exactly as for package versions.
fn parse_version(value: &str) -> Result<Vec<u64>> {
    let value = value.trim();
    if value.is_empty() {
        bail!("empty version in range expression");
    }
    if value.matches('+').count() > 1 {
        bail!("version `{value}` has more than one `+`");
    }
    let head = value.split_once('+').map(|(head, _)| head).unwrap_or(value);
    let core_end = head
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(head.len());
    let (core, pre) = head.split_at(core_end);
    if core.is_empty() {
        bail!("empty version in range expression");
    }
    let mut parts = Vec::new();
    for part in core.split('.') {
        parts.push(
            parse_version_number(part)
                .with_context(|| format!("version `{value}` in range expression"))?,
        );
    }
    if !pre.is_empty() {
        let pre = pre.strip_prefix('-').unwrap_or(pre);
        let is_rc = pre
            .strip_prefix("rc")
            .map(|number| !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or(false);
        if pre != "dev" && !is_rc {
            bail!("unknown version suffix `{pre}` in range expression `{value}`");
        }
    }
    Ok(parts)
}

/// Parse a deliberately small, explicit range grammar. Unsupported syntax is
/// an error: relations must never silently lose their range.
fn parse_range(range: &str) -> Result<Vec<Comparator>> {
    let range = range.trim();
    if range.is_empty() {
        bail!("empty version range");
    }
    let mut out = Vec::new();
    for token in range.split([',', ' ']).filter(|t| !t.is_empty()) {
        let (op, version) = if let Some(v) = token.strip_prefix(">=") {
            (RangeOp::Ge, v)
        } else if let Some(v) = token.strip_prefix("<=") {
            (RangeOp::Le, v)
        } else if let Some(v) = token.strip_prefix("==") {
            (RangeOp::Eq, v)
        } else if let Some(v) = token.strip_prefix('>') {
            (RangeOp::Gt, v)
        } else if let Some(v) = token.strip_prefix('<') {
            (RangeOp::Lt, v)
        } else if let Some(v) = token.strip_prefix('=') {
            (RangeOp::Eq, v)
        } else if let Some(v) = token.strip_prefix('^') {
            (RangeOp::Caret, v)
        } else if let Some(v) = token.strip_prefix('~') {
            (RangeOp::Tilde, v)
        } else if token.starts_with('*') || token.contains("||") || token.contains('-') {
            bail!("unsupported version range syntax: {range}");
        } else {
            (RangeOp::Eq, token)
        };
        out.push(Comparator {
            op,
            version: parse_version(version)?,
        });
    }
    if out.is_empty() {
        bail!("empty version range");
    }
    Ok(out)
}

pub fn validate_version_range(range: &str) -> Result<()> {
    parse_range(range).map(|_| ())
}

fn cmp_version(left: &[u64], right: &[u64]) -> std::cmp::Ordering {
    let len = left.len().max(right.len());
    for i in 0..len {
        let a = left.get(i).copied().unwrap_or(0);
        let b = right.get(i).copied().unwrap_or(0);
        match a.cmp(&b) {
            std::cmp::Ordering::Equal => {}
            other => return other,
        }
    }
    std::cmp::Ordering::Equal
}

fn bump_upper(version: &[u64], index: usize) -> Vec<u64> {
    let mut upper = vec![0; index + 1];
    upper[..index.min(version.len())]
        .copy_from_slice(&version[..index.min(version.len())]);
    upper[index] = upper[index].saturating_add(1);
    upper
}

fn comparator_matches(comparator: &Comparator, version: &[u64]) -> bool {
    let cmp = cmp_version(version, &comparator.version);
    match comparator.op {
        RangeOp::Eq => cmp == std::cmp::Ordering::Equal,
        RangeOp::Gt => cmp == std::cmp::Ordering::Greater,
        RangeOp::Ge => cmp != std::cmp::Ordering::Less,
        RangeOp::Lt => cmp == std::cmp::Ordering::Less,
        RangeOp::Le => cmp != std::cmp::Ordering::Greater,
        RangeOp::Caret => {
            if cmp == std::cmp::Ordering::Less {
                return false;
            }
            let first_nonzero = comparator
                .version
                .iter()
                .position(|part| *part != 0)
                .unwrap_or(0);
            cmp_version(version, &bump_upper(&comparator.version, first_nonzero))
                == std::cmp::Ordering::Less
        }
        RangeOp::Tilde => {
            if cmp == std::cmp::Ordering::Less {
                return false;
            }
            let index = if comparator.version.len() > 1 { 1 } else { 0 };
            cmp_version(version, &bump_upper(&comparator.version, index))
                == std::cmp::Ordering::Less
        }
    }
}

fn version_matches(range: &str, version: &str) -> Result<bool> {
    let comparators = parse_range(range)?;
    let version = parse_version(version)?;
    Ok(comparators
        .iter()
        .all(|comparator| comparator_matches(comparator, &version)))
}

pub fn version_matches_capability(range: &str, version: u32) -> Result<bool> {
    version_matches(range, &version.to_string())
}

pub fn version_matches_package(range: &str, version: &str) -> Result<bool> {
    version_matches(range, version)
}

/// Conservative overlap check used only to reject a manifest that both
/// requires and conflicts with one capability. It samples comparator
/// boundaries; a false negative only delays a planner-time conflict, never
/// weakens a block.
fn ranges_overlap(left: &str, right: &str) -> Result<bool> {
    let mut candidates = vec![vec![0u64]];
    for range in [left, right] {
        for comparator in parse_range(range)? {
            candidates.push(comparator.version.clone());
            candidates.push(bump_upper(&comparator.version, comparator.version.len().saturating_sub(1)));
            candidates.push(bump_upper(&comparator.version, 0));
        }
    }
    for candidate in candidates {
        let text = candidate
            .iter()
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .join(".");
        if version_matches(left, &text)? && version_matches(right, &text)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn validate_capability(capability: &Capability) -> Result<()> {
    if !valid_capability_name(&capability.name) {
        bail!("invalid capability name: {}", capability.name);
    }
    if capability.version == 0 {
        bail!("capability {} has version 0", capability.name);
    }
    Ok(())
}

fn validate_account_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 32
        || name.starts_with('-')
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    {
        bail!("invalid account name: {name}");
    }
    Ok(())
}

fn validate_unit_name(unit: &str) -> Result<()> {
    if unit.trim().is_empty()
        || !unit.ends_with(".service")
        || unit.contains('/')
        || unit.chars().any(|c| c.is_whitespace())
    {
        bail!("invalid service unit: {unit}");
    }
    Ok(())
}

fn validate_sha256(label: &str, value: &str) -> Result<()> {
    if value.len() != 64 || !value.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("invalid sha256 in {label}");
    }
    Ok(())
}

fn validate_mode(label: &str, mode: u32) -> Result<()> {
    if mode & !0o7777 != 0 {
        bail!("invalid mode in {label}: {mode:o}");
    }
    Ok(())
}

fn validate_data_path(path: &str) -> Result<()> {
    validate_destination(path)?;
    if !path.starts_with("/rw_data/") && !path.starts_with("/home/") {
        bail!("package data must live under /rw_data or /home: {path}");
    }
    if util::is_reserved_manager_path(path) {
        bail!("{path} is manager-owned and cannot be package data");
    }
    Ok(())
}

fn validate_system_destination(path: &str) -> Result<()> {
    validate_destination(path)?;
    if util::is_protected_system_path(path) {
        bail!("{path} is platform-owned and cannot be a package system change");
    }
    Ok(())
}

/// A vendor-copy source is read-only vendor state (for example
/// `/usr/bin/dbus-send`), not a package payload or owner data. The roots are
/// deliberately narrow; the manifest's `sha256` gate pins the exact bytes the
/// planner will read.
fn validate_vendor_source(path: &str) -> Result<()> {
    validate_destination(path)?;
    if util::is_protected_system_path(path) {
        bail!("{path} is platform-owned and cannot be a vendor-copy source");
    }
    for forbidden in [
        "/rw_data/",
        "/home/",
        "/etc/",
        "/var/",
        "/opt/",
        "/app/share/scourge/",
    ] {
        if path.starts_with(forbidden) {
            bail!("vendor-copy source {path} is owner/package data, not a vendor root");
        }
    }
    if path.contains("/scourge-packages/") {
        bail!("vendor-copy source {path} is an adapter package path, not a vendor root");
    }
    const VENDOR_ROOTS: &[&str] = &[
        "/usr/", "/bin/", "/sbin/", "/lib/", "/lib64/", "/app/bin/", "/app/share/",
    ];
    if !VENDOR_ROOTS.iter().any(|root| path.starts_with(root)) {
        bail!("vendor-copy source {path} is outside the vendor roots");
    }
    Ok(())
}

pub(crate) fn system_change_name(change: &SystemChange) -> &'static str {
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

fn is_package_namespace_path(id: &str, path: &str) -> bool {
    [
        format!("/app/share/scourge/packages/{id}/"),
        format!("/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/{id}/"),
        format!("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/{id}/"),
        format!("/rw_data/{id}/"),
    ]
    .iter()
    .any(|prefix| path.starts_with(prefix))
}

/// Vendor-copy may only write into a package-owned namespace. Copying a
/// vendor file back over a vendor path is a different, future operation.
fn validate_package_owned_system_destination(id: &str, path: &str) -> Result<()> {
    validate_system_destination(path)?;
    if !is_package_namespace_path(id, path) {
        bail!(
            "vendor-copy destination {path} must be inside the package-owned namespaces for {id}"
        );
    }
    Ok(())
}

/// Absolute-path syntax check for values that are not managed destinations
/// (for example an account shell under `/bin`).
fn validate_absolute_path(path: &str) -> Result<()> {
    if path.is_empty() || path.contains('\0') || !path.starts_with('/') {
        bail!("not an absolute path: {path}");
    }
    for component in Path::new(path).components() {
        match component {
            Component::RootDir | Component::Normal(_) => {}
            Component::CurDir => bail!("path contains '.': {path}"),
            Component::ParentDir => bail!("path contains '..': {path}"),
            Component::Prefix(_) => bail!("path has a non-Unix prefix: {path}"),
        }
    }
    Ok(())
}

/// A prior declaration names exactly one inventory shape. Reject a document
/// that mixes `sha256` with `any_of`/`values` (or uses the legacy `any_of`
/// field) before serde can drop the extra key. `PriorState` is an internally
/// tagged enum, and serde does not apply `deny_unknown_fields` to its unit
/// variants, so this pre-scan is the strict field allowlist.
fn reject_mixed_prior_inventory(value: &serde_json::Value) -> Result<()> {
    let Some(files) = value.get("files").and_then(|v| v.as_array()) else {
        return Ok(());
    };
    for (index, file) in files.iter().enumerate() {
        let Some(prior) = file.get("prior").and_then(|v| v.as_object()) else {
            continue;
        };
        if prior.contains_key("any_of") {
            bail!("file {index} prior uses legacy any_of; use kind=any_of with values");
        }
        let kind = prior.get("kind").and_then(|v| v.as_str());
        let allowed: &[&str] = match kind {
            Some("absent") | Some("installed") => &["kind"],
            Some("sha256") => &["kind", "value"],
            Some("any_of") => &["kind", "values"],
            Some(_) => &[],
            None => bail!("file {index} prior has no kind"),
        };
        for key in prior.keys() {
            if !allowed.contains(&key.as_str()) {
                bail!("file {index} prior kind {kind:?} does not allow `{key}`");
            }
        }
        if kind == Some("any_of") && !prior.get("values").is_some_and(|v| v.is_array()) {
            bail!("file {index} prior kind=any_of requires a values array");
        }
        if kind == Some("sha256") && !prior.get("value").is_some_and(|v| v.is_string()) {
            bail!("file {index} prior kind=sha256 requires a value string");
        }
    }
    Ok(())
}

/// `SystemChange` is an internally tagged enum. Serde enforces
/// `deny_unknown_fields` on struct variants but not on unit variants, so
/// `home-ui-refresh` would accept arbitrary keys. Reject those explicitly.
fn reject_system_change_unit_extras(value: &serde_json::Value) -> Result<()> {
    let Some(changes) = value.get("system_changes").and_then(|v| v.as_array()) else {
        return Ok(());
    };
    for (index, change) in changes.iter().enumerate() {
        let Some(object) = change.as_object() else {
            bail!("system change {index} must be an object");
        };
        let kind = object.get("kind").and_then(|v| v.as_str());
        let allowed: &[&str] = match kind {
            Some("home-ui-refresh") => &["kind"],
            Some("wifi-namespace-migrate") => &["kind", "version"],
            _ => continue,
        };
        for key in object.keys() {
            if !allowed.contains(&key.as_str()) {
                bail!("system change {index} kind {kind:?} does not allow `{key}`");
            }
        }
    }
    Ok(())
}

/// Schema 2 uses the canonical service spellings. The schema-1 aliases are
/// still accepted in schema-1 documents (and serialized canonically), but a
/// schema-2 document must say `enable` and `start: "try" | "require"`.
fn reject_schema2_legacy_services(value: &serde_json::Value) -> Result<()> {
    let Some(object) = value.as_object() else {
        return Ok(());
    };
    if object.get("schema").and_then(|v| v.as_u64()) != Some(SCHEMA_2 as u64) {
        return Ok(());
    }
    let Some(services) = object.get("services").and_then(|v| v.as_array()) else {
        return Ok(());
    };
    for (index, service) in services.iter().enumerate() {
        for key in ["enabled", "active"] {
            if service.get(key).is_some() {
                bail!("schema 2 service {index} may not use legacy `{key}`; use enable/start");
            }
        }
        if matches!(service.get("start"), Some(serde_json::Value::Bool(_))) {
            bail!("schema 2 service {index} start must be \"try\" or \"require\"");
        }
    }
    Ok(())
}

/// Schema-1 documents predate the additive schema-2 fields. Reject the keys
/// rather than silently ignoring them: a schema-1 manifest that says `scope`
/// or `system_changes` is ambiguous, not forward-compatible.
fn reject_schema1_schema2_keys(value: &serde_json::Value) -> Result<()> {
    let Some(object) = value.as_object() else {
        bail!("manifest must be a JSON object");
    };
    let schema = object.get("schema").and_then(|v| v.as_u64());
    if schema != Some(SCHEMA_1 as u64) {
        return Ok(());
    }
    for key in [
        "lineage",
        "scope",
        "ui",
        "relations",
        "system_changes",
        "adopt",
        "validation",
    ] {
        if object.contains_key(key) {
            bail!("schema 1 manifest may not declare the schema-2 field `{key}`");
        }
    }
    if let Some(services) = object.get("services").and_then(|v| v.as_array()) {
        for (index, service) in services.iter().enumerate() {
            for key in ["require_active", "runtime_control", "listen"] {
                if service.get(key).is_some() {
                    bail!("schema 1 service {index} may not declare `{key}`");
                }
            }
            // `start: "require"` is the canonical serialization of the
            // schema-1 `active: true` alias; it is interpreted, never ignored.
        }
    }
    if let Some(files) = object.get("files").and_then(|v| v.as_array()) {
        for (index, file) in files.iter().enumerate() {
            if let Some(prior) = file.get("prior") {
                if prior.get("kind").and_then(|v| v.as_str()) == Some("any_of") {
                    bail!("schema 1 file {index} may not declare prior kind any_of");
                }
                for key in ["any_of", "values"] {
                    if prior.get(key).is_some() {
                        bail!("schema 1 file {index} may not declare prior.{key}");
                    }
                }
            }
        }
    }
    Ok(())
}

fn validate_payload_path(path: &str) -> Result<()> {
    if path.is_empty() || path.starts_with('/') {
        bail!("payload path must be relative: {path}");
    }
    util::reject_raw_path_components(path, "payload path", false)?;
    if path.contains('%') || path.contains('?') || path.contains('#') {
        bail!("payload path contains a URL escape/query/fragment: {path}");
    }
    let p = Path::new(path);
    for c in p.components() {
        match c {
            Component::Normal(_) => {}
            _ => bail!("payload path may not contain '.' or '..': {path}"),
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignatureEnvelope {
    pub alg: String,
    pub key_id: String,
    pub signature: String,
}

#[derive(Debug, Clone)]
pub struct Bundle {
    pub root: PathBuf,
    pub manifest: Manifest,
    pub manifest_bytes: Vec<u8>,
    pub manifest_sha256: String,
    /// Digest of the bundle's own bytes: the manifest, its signature envelope
    /// when present, and every declared payload member. Computed here from
    /// what was read and verified, never supplied by a caller, so an install
    /// can be compared with a source pin's artifact digest.
    pub artifact_sha256: String,
}

/// Append one framed member to a digest stream: `tag NUL length`. Framing
/// keeps a concatenation from aliasing two different member sets.
fn frame_digest(h: &mut Sha256, tag: &str, len: u64) {
    h.update(tag.as_bytes());
    h.update([0u8]);
    h.update(len.to_le_bytes());
}

impl Bundle {
    pub fn open(root: &Path) -> Result<Bundle> {
        let root = root
            .canonicalize()
            .with_context(|| format!("cannot open bundle {}", root.display()))?;
        let manifest_path = root.join("manifest.json");
        let manifest_bytes = fs::read(&manifest_path)
            .with_context(|| format!("cannot read {}", manifest_path.display()))?;
        let manifest = Manifest::from_json(&manifest_bytes)
            .with_context(|| format!("invalid manifest in {}", root.display()))?;
        let manifest_sha256 = sha256_bytes(&manifest_bytes);
        let mut bundle = Bundle {
            root,
            manifest,
            manifest_bytes,
            manifest_sha256,
            artifact_sha256: String::new(),
        };
        bundle.verify_payload()?;
        bundle.artifact_sha256 = bundle.compute_artifact_sha256()?;
        Ok(bundle)
    }

    /// Digest of the bytes this bundle is made of. The manifest and its
    /// signature are hashed verbatim; each payload member contributes its
    /// declared digest after [`Bundle::verify_payload`] proved the file
    /// matches it. The signature is optional, so an unsigned bundle and the
    /// same bundle signed are different artifacts.
    fn compute_artifact_sha256(&self) -> Result<String> {
        let mut h = Sha256::new();
        h.update(b"scourge-bundle-artifact@1\0");
        frame_digest(&mut h, "manifest.json", self.manifest_bytes.len() as u64);
        h.update(&self.manifest_bytes);
        let sig_path = self.root.join("manifest.sig");
        match fs::read(&sig_path) {
            Ok(bytes) => {
                frame_digest(&mut h, "manifest.sig", bytes.len() as u64);
                h.update(&bytes);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("cannot read {}", sig_path.display()))
            }
        }
        for p in &self.manifest.payload {
            frame_digest(&mut h, &format!("payload/{}", p.path), p.size);
            h.update(p.sha256.as_bytes());
        }
        Ok(hex::encode(h.finalize()))
    }

    pub fn verify_payload(&self) -> Result<()> {
        for p in &self.manifest.payload {
            let path = self.root.join("payload").join(&p.path);
            let meta = fs::symlink_metadata(&path)
                .with_context(|| format!("missing payload member {}", p.path))?;
            if !meta.file_type().is_file() {
                bail!("payload member is not a regular file: {}", p.path);
            }
            if meta.len() != p.size {
                bail!(
                    "payload size mismatch for {}: got {}, want {}",
                    p.path,
                    meta.len(),
                    p.size
                );
            }
            let got = util::sha256_file(&path)?;
            if got != p.sha256 {
                bail!(
                    "payload hash mismatch for {}: got {}, want {}",
                    p.path,
                    got,
                    p.sha256
                );
            }
        }
        Ok(())
    }

    pub fn payload(&self, member: &str) -> Result<Vec<u8>> {
        let path = self.root.join("payload").join(member);
        util::read_bytes(&path)
    }

    pub fn verify_signature(&self, trust_dir: &Path, allow_unsigned: bool) -> Result<String> {
        let sig_path = self.root.join("manifest.sig");
        if !sig_path.exists() {
            if allow_unsigned {
                return Ok("unsigned".to_string());
            }
            bail!(
                "bundle is unsigned; pass --allow-unsigned only for a bundle you built locally"
            );
        }
        let raw = util::read_bytes(&sig_path)?;
        let env: SignatureEnvelope =
            serde_json::from_slice(&raw).context("invalid manifest.sig")?;
        if env.alg != "ed25519" {
            bail!("unsupported signature algorithm: {}", env.alg);
        }
        let public = load_trust_key(trust_dir, &env.key_id)?;
        let key_bytes: [u8; 32] = hex::decode(&public)
            .context("trust key is not hex")?
            .try_into()
            .map_err(|_| anyhow::anyhow!("trust key must be 32 bytes"))?;
        let key = VerifyingKey::from_bytes(&key_bytes).context("invalid trust key")?;
        let sig_bytes = hex::decode(&env.signature).context("signature is not hex")?;
        let signature = Signature::from_slice(&sig_bytes).context("invalid Ed25519 signature")?;
        key.verify_strict(&self.manifest_bytes, &signature)
            .context("bundle signature does not match manifest.json")?;
        Ok(env.key_id)
    }
}

fn load_trust_key(trust_dir: &Path, key_id: &str) -> Result<String> {
    let direct = trust_dir.join(format!("{key_id}.pub"));
    if direct.exists() {
        return Ok(fs::read_to_string(&direct)
            .with_context(|| format!("cannot read {}", direct.display()))?
            .trim()
            .to_string());
    }
    let entries = fs::read_dir(trust_dir)
        .with_context(|| format!("cannot read trust store {}", trust_dir.display()))?;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let text = fs::read_to_string(&path)?;
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
            if value.get("key_id").and_then(|v| v.as_str()) == Some(key_id) {
                if let Some(pubkey) = value.get("public_key").and_then(|v| v.as_str()) {
                    return Ok(pubkey.to_string());
                }
            }
        }
    }
    bail!("no trust key named {key_id} in {}", trust_dir.display())
}

/// Builder-side helper used by tests and the release tooling. The seed is a
/// 32-byte hex Ed25519 secret; it must never be committed.
pub fn sign_bundle(bundle_dir: &Path, key_id: &str, seed_hex: &str) -> Result<String> {
    let seed: [u8; 32] = hex::decode(seed_hex)
        .context("signing seed is not hex")?
        .try_into()
        .map_err(|_| anyhow::anyhow!("signing seed must be 32 bytes"))?;
    let key = SigningKey::from_bytes(&seed);
    let manifest = fs::read(bundle_dir.join("manifest.json"))?;
    let sig = key.sign(&manifest);
    let env = SignatureEnvelope {
        alg: "ed25519".to_string(),
        key_id: key_id.to_string(),
        signature: hex::encode(sig.to_bytes()),
    };
    fs::write(
        bundle_dir.join("manifest.sig"),
        serde_json::to_vec_pretty(&env)?,
    )?;
    Ok(hex::encode(key.verifying_key().to_bytes()))
}

pub fn generate_signing_key() -> (String, String) {
    // No rand dependency: derive from the OS entropy source through
    // /dev/urandom. This is a builder-side helper, never unit code.
    use std::io::Read;
    let mut seed = [0u8; 32];
    let mut f = fs::File::open("/dev/urandom").expect("open /dev/urandom");
    f.read_exact(&mut seed).expect("read /dev/urandom");
    let key = SigningKey::from_bytes(&seed);
    (
        hex::encode(seed),
        hex::encode(key.verifying_key().to_bytes()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal() -> Manifest {
        Manifest {
            schema: 1,
            id: "demo".into(),
            version: "1.0.0".into(),
            class: "app".into(),
            display_name: "Demo".into(),
            description: String::new(),
            firmware: vec!["FW".into()],
            arch: vec!["x86_64".into()],
            manager_min: "0.7.0".into(),
            protected: false,
            removable: true,
            requires_reboot: false,
            default_install: false,
            payload: vec![],
            files: vec![],
            operations: vec![],
            services: vec![],
            permissions: Permissions::default(),
            data: vec![],
            lineage: String::new(),
            scope: String::new(),
            ui: UiSpec::default(),
            relations: Relations::default(),
            system_changes: vec![],
            adopt: Vec::new(),
            validation: ValidationSpec::default(),
        }
    }

    #[test]
    fn rejects_path_traversal() {
        let mut m = minimal();
        m.files.push(FileSpec {
            payload: "x".into(),
            destination: "/etc/../etc/passwd".into(),
            sha256: "0".repeat(64),
            size: 1,
            mode: 0o644,
            uid: 0,
            gid: 0,
            prior: PriorState::Absent,
            preserve_xattrs: false,
        });
        assert!(m.validate().is_err());
    }

    #[test]
    fn rejects_payload_write_to_platform_binary() {
        let mut m = minimal();
        m.payload.push(PayloadFile {
            path: "x".into(),
            sha256: "0".repeat(64),
            size: 1,
        });
        m.files.push(FileSpec {
            payload: "x".into(),
            destination: "/app/bin/AppLauncher".into(),
            sha256: "0".repeat(64),
            size: 1,
            mode: 0o755,
            uid: 0,
            gid: 0,
            prior: PriorState::Absent,
            preserve_xattrs: false,
        });
        assert!(m.validate().is_err());
    }

    #[test]
    fn rejects_protected_removable() {
        let mut m = minimal();
        m.protected = true;
        m.removable = true;
        assert!(m.validate().is_err());
    }

    fn file_spec(destination: &str) -> FileSpec {
        FileSpec {
            payload: "x".into(),
            destination: destination.into(),
            sha256: "0".repeat(64),
            size: 1,
            mode: 0o644,
            uid: 0,
            gid: 0,
            prior: PriorState::Absent,
            preserve_xattrs: false,
        }
    }

    fn reject(text: &str) {
        let mut m = minimal();
        m.payload.push(PayloadFile {
            path: "x".into(),
            sha256: "0".repeat(64),
            size: 1,
        });
        m.files.push(file_spec(text));
        let error = format!("{:#}", m.validate().unwrap_err());
        assert!(error.contains(text), "{error}");
    }

    #[test]
    fn schema1_rejects_descendants_of_platform_and_manager_paths() {
        // The exact-match check passed all of these: files below the manager
        // binary tree and the durable state the manager reads back.
        reject("/app/share/scourge/bin/scourged");
        reject("/app/share/scourge/update_gates.json");
        reject("/rw_data/scourge/state/installed/demo.json");
        reject("/rw_data/scourge/micom/tokens.json");
    }

    #[test]
    fn schema1_rejects_manager_units_under_every_unit_root() {
        reject("/etc/systemd/system/scourged.service");
        reject("/etc/systemd/system/scourged.service.d/10-override.conf");
        reject("/etc/systemd/system/scourge-manager-ctl.service");
        reject("/etc/systemd/system/scourge-recover.service");
        // systemd 225 also searches these roots, and they are allowlisted.
        reject("/usr/lib/systemd/system/scourged.service.d/10-override.conf");
        reject("/usr/local/lib/systemd/system/scourge-recover.service");
        reject("/lib/systemd/system/scourged.service");
    }

    #[test]
    fn schema1_accepts_vendor_and_package_payload_paths() {
        let mut m = minimal();
        m.payload.push(PayloadFile {
            path: "x".into(),
            sha256: "0".repeat(64),
            size: 1,
        });
        m.files.push(file_spec("/usr/bin/demo-helper"));
        m.files.push(file_spec("/app/share/scourge/packages/demo/bin/demo"));
        m.files.push(file_spec("/etc/systemd/system/demo.service"));
        m.validate().unwrap();
    }

    #[test]
    fn schema2_rejects_reserved_system_change_targets() {
        // A unit-replace installs to /etc/systemd/system/<unit>, so the unit
        // name alone decides that it would replace the daemon.
        let mut value = schema2_value();
        value["files"].as_array_mut().unwrap().push(serde_json::json!({
            "payload": "unit", "destination": "/rw_data/wifi/scourged.service",
            "sha256": "a".repeat(64), "size": 1, "prior": {"kind": "absent"}
        }));
        value["system_changes"] = serde_json::json!([
            {"kind": "unit-replace", "unit": "scourged.service",
             "source": "/rw_data/wifi/scourged.service", "enable": true}
        ]);
        let unit_refusal = error(&value);
        assert!(unit_refusal.contains("reserved manager unit"), "{unit_refusal}");

        // An allowlisted /usr/lib drop-in overrides the same unit.
        let mut value = schema2_value();
        let drop_in = "/usr/lib/systemd/system/scourged.service.d/10-override.conf";
        value["files"].as_array_mut().unwrap().push(serde_json::json!({
            "payload": "unit", "destination": drop_in,
            "sha256": "a".repeat(64), "size": 1, "prior": {"kind": "absent"}
        }));
        let refusal = error(&value);
        assert!(refusal.contains(drop_in), "{refusal}");
    }

    #[test]
    fn schema2_rejects_manager_data_paths_and_accepts_package_payloads() {
        let mut value = schema2_value();
        value["data"] = serde_json::json!([{"path": "/rw_data/scourge/micom"}]);
        let error = error(&value);
        assert!(error.contains("manager-owned"), "{error}");

        let mut value = schema2_value();
        value["files"].as_array_mut().unwrap().push(serde_json::json!({
            "payload": "unit",
            "destination": "/app/share/scourge/packages/wifi/bin/wifi-daemon",
            "sha256": "a".repeat(64), "size": 1, "prior": {"kind": "absent"}
        }));
        parse(&value).unwrap();
    }

    #[test]
    fn signature_roundtrip() {
        let dir = tempfile_dir();
        fs::write(dir.join("manifest.json"), br#"{"schema":1}"#).unwrap();
        let (seed, public) = generate_signing_key();
        let key_id = "test";
        sign_bundle(&dir, key_id, &seed).unwrap();
        let trust = dir.join("trust");
        fs::create_dir_all(&trust).unwrap();
        fs::write(trust.join("test.pub"), public).unwrap();
        let raw = fs::read(dir.join("manifest.json")).unwrap();
        let env: SignatureEnvelope =
            serde_json::from_slice(&fs::read(dir.join("manifest.sig")).unwrap()).unwrap();
        let key_bytes: [u8; 32] = hex::decode(
            fs::read_to_string(trust.join("test.pub")).unwrap().trim(),
        )
        .unwrap()
        .try_into()
        .unwrap();
        let key = VerifyingKey::from_bytes(&key_bytes).unwrap();
        let sig = Signature::from_slice(&hex::decode(env.signature).unwrap()).unwrap();
        key.verify_strict(&raw, &sig).unwrap();
    }

    fn schema2_value() -> serde_json::Value {
        use serde_json::json;
        let hash = "a".repeat(64);
        let other = "b".repeat(64);
        json!({
            "schema": 2,
            "id": "wifi",
            "version": "1.0.0",
            "class": "app",
            "scope": "system",
            "lineage": "scourge.wifi",
            "display_name": "WiFi",
            "description": "schema-2 test package",
            "firmware": ["FW"],
            "arch": ["x86_64"],
            "manager_min": "0.8.0",
            "protected": false,
            "removable": true,
            "requires_reboot": true,
            "payload": [
                {"path": "tile", "sha256": hash.clone(), "size": 1},
                {"path": "page", "sha256": hash.clone(), "size": 1},
                {"path": "icon", "sha256": hash.clone(), "size": 1},
                {"path": "unit", "sha256": hash.clone(), "size": 1},
                {"path": "legacy", "sha256": hash.clone(), "size": 1}
            ],
            "files": [
                {"payload": "tile", "destination": "/rw_data/wifi/Tile.qml", "sha256": hash.clone(), "size": 1, "prior": {"kind": "absent"}},
                {"payload": "page", "destination": "/rw_data/wifi/Page.qml", "sha256": hash.clone(), "size": 1, "prior": {"kind": "absent"}},
                {"payload": "icon", "destination": "/rw_data/wifi/icon.svg", "sha256": hash.clone(), "size": 1, "prior": {"kind": "absent"}},
                {"payload": "unit", "destination": "/etc/systemd/system/wifi-daemon.service", "sha256": hash.clone(), "size": 1, "prior": {"kind": "absent"}},
                {"payload": "legacy", "destination": "/rw_data/wifi/legacy.bin", "sha256": hash.clone(), "size": 1, "prior": {"kind": "any_of", "values": [hash.clone(), other.clone()]}}
            ],
            "services": [{
                "unit": "wifi-daemon.service",
                "enable": true,
                "start": "require",
                "runtime_control": true
            }],
            "permissions": {"micom": [{
                "binary": "/rw_data/wifi/bin/wifi_daemon",
                "operations": ["wifi.radio"],
                "reason": "test"
            }]},
            "ui": {"tiles": [{
                "tile_id": "wifi",
                "order": 10,
                "display_name": "WiFi",
                "tile_qml": "/rw_data/wifi/Tile.qml",
                "page_qml": "scourge-packages/wifi/Page.qml",
                "icon": "scourge-packages/wifi/icon.svg"
            }]},
            "relations": {
                "provides": [{"name": "scourge.wifi", "version": 1}],
                "requires": [{"name": "scourge.core", "version": 1}],
                "conflicts": [{"name": "scourge.legacy.wifi", "version": 1, "severity": "hard"}],
                "replaces": ["wifi1b"]
            },
            "system_changes": [
                {"kind": "account-ensure", "name": "wifi", "uid": 0, "home": "/rw_data/wifi", "shell": "/bin/sh"},
                {"kind": "account-rename", "from": "wifi1b", "to": "wifi"},
                {"kind": "data-move", "from": "/rw_data/wifi1b", "to": "/rw_data/wifi"},
                {"kind": "unit-replace", "unit": "wifi-daemon.service", "source": "/etc/systemd/system/wifi-daemon.service", "enable": true, "start": "try"},
                {"kind": "vendor-copy", "source": "/usr/bin/dbus-send", "destination": "/app/share/scourge/packages/wifi/legacy.bin", "sha256": other.clone(), "mode": 420},
                {"kind": "preserve-and-replace", "source": "/rw_data/wifi/legacy.bin", "destination": "/app/bin/WifiVendor", "sha256": other.clone()},
                {"kind": "qml-replace", "source": "/rw_data/wifi/Page.qml", "destination": "/app/share/wifi/Page.qml", "sha256": other.clone()},
                {"kind": "file-retire", "path": "/app/share/wifi/old.qml", "reason": "superseded", "sha256": other.clone()},
                {"kind": "home-ui-refresh"},
                {"kind": "wifi-namespace-migrate", "version": 1}
            ],
            "adopt": {"legacy_id": "wifi1b", "inventory_path": "/rw_data/wifi1b"},
            "data": [{"path": "/rw_data/wifi", "purge_on_remove": false}],
            "validation": {
                "level": "vm-validated",
                "facets": [
                    {"name": "daemon", "level": "vm-validated", "note": "test"},
                    {"name": "ui", "level": "unvalidated"}
                ]
            }
        })
    }

    fn parse(value: &serde_json::Value) -> Result<Manifest> {
        Manifest::from_json(&serde_json::to_vec(value).unwrap())
    }

    fn error(value: &serde_json::Value) -> String {
        format!("{:#}", parse(value).unwrap_err())
    }

    #[test]
    fn schema1_minimal_roundtrip_and_builtin_sigfree() {
        use serde_json::json;
        let value = json!({
            "schema": 1,
            "id": "demo",
            "version": "1.0.0",
            "class": "app",
            "firmware": ["FW"],
            "arch": ["x86_64"]
        });
        let manifest = parse(&value).unwrap();
        assert_eq!(manifest.schema, 1);
        assert_eq!(manifest.effective_scope(), "package");
        let encoded = serde_json::to_vec(&manifest).unwrap();
        let again = Manifest::from_json(&encoded).unwrap();
        assert_eq!(again.id, "demo");

        let sigfree = include_str!("../../../../../packages/sigfree/manifest.json");
        let manifest = Manifest::from_json(sigfree.as_bytes()).unwrap();
        assert_eq!(manifest.id, "sigfree");
        assert_eq!(manifest.class, "platform");
        assert_eq!(manifest.effective_scope(), "system");
    }

    #[test]
    fn schema1_rejects_schema2_fields() {
        use serde_json::json;
        let base = json!({
            "schema": 1,
            "id": "demo",
            "version": "1.0.0",
            "class": "app",
            "firmware": ["FW"],
            "arch": ["x86_64"]
        });
        let fields = [
            ("lineage", json!("scourge.demo")),
            ("scope", json!("package")),
            ("ui", json!({"tiles": []})),
            ("relations", json!({})),
            ("system_changes", json!([])),
            ("adopt", json!({"legacy_id": "legacy", "inventory_path": "/rw_data/legacy"})),
            ("validation", json!({})),
        ];
        for (key, value) in fields {
            let mut document = base.clone();
            document[key] = value;
            assert!(
                parse(&document).is_err(),
                "schema 1 should reject schema-2 field {key}"
            );
        }

        let mut document = base.clone();
        document["services"] = json!([{"unit": "demo.service", "require_active": true}]);
        assert!(parse(&document).is_err());

        let mut document = base;
        document["files"] = json!([{
            "payload": "x",
            "destination": "/etc/demo.conf",
            "sha256": "0".repeat(64),
            "size": 1,
            "prior": {"kind": "any_of", "values": ["0".repeat(64)]}
        }]);
        assert!(parse(&document).is_err());
    }

    #[test]
    fn schema2_full_roundtrip() {
        let value = schema2_value();
        let manifest = parse(&value).unwrap();
        assert_eq!(manifest.schema, 2);
        assert_eq!(manifest.lineage, "scourge.wifi");
        assert_eq!(manifest.scope, "system");
        assert_eq!(manifest.ui.tiles.len(), 1);
        assert_eq!(manifest.relations.provides[0].name, "scourge.wifi");
        assert_eq!(manifest.system_changes.len(), 10);
        assert_eq!(manifest.adopt.first().unwrap().legacy_id, "wifi1b");
        assert_eq!(manifest.validation.facets.len(), 2);
        assert_eq!(manifest.services[0].start, Some(ServiceStart::Require));
        assert!(manifest.services[0].runtime_control);
        assert_eq!(manifest.permissions.micom.len(), 1);
        match &manifest.files[4].prior {
            PriorState::AnyOf { values } => assert_eq!(values.len(), 2),
            other => panic!("unexpected prior state: {other:?}"),
        }

        let encoded = serde_json::to_vec(&manifest).unwrap();
        let again = Manifest::from_json(&encoded).unwrap();
        assert_eq!(
            serde_json::to_value(&manifest).unwrap(),
            serde_json::to_value(&again).unwrap()
        );
    }

    #[test]
    fn per_file_prior_any_of_roundtrips() {
        let value = schema2_value();
        let manifest = parse(&value).unwrap();
        match &manifest.files[4].prior {
            PriorState::AnyOf { values } => assert_eq!(values.len(), 2),
            other => panic!("unexpected prior state: {other:?}"),
        }
        let encoded = serde_json::to_vec(&manifest).unwrap();
        let again = Manifest::from_json(&encoded).unwrap();
        match &again.files[4].prior {
            PriorState::AnyOf { values } => assert_eq!(values.len(), 2),
            other => panic!("unexpected prior state: {other:?}"),
        }
    }

    #[test]
    fn duplicate_tile_id_is_rejected() {
        let mut value = schema2_value();
        let tile = value["ui"]["tiles"][0].clone();
        value["ui"]["tiles"].as_array_mut().unwrap().push(tile);
        assert!(error(&value).contains("duplicate tile id"));
    }

    #[test]
    fn tile_order_must_be_numeric() {
        let mut value = schema2_value();
        value["ui"]["tiles"][0]["order"] = serde_json::json!("first");
        assert!(parse(&value).is_err());
    }

    #[test]
    fn tile_qml_generation_defaults_to_one_and_rejects_zero() {
        let value = schema2_value();
        let manifest = parse(&value).unwrap();
        assert_eq!(manifest.ui.tiles[0].qml_generation, 1);

        let mut explicit = value.clone();
        explicit["ui"]["tiles"][0]["qml_generation"] = serde_json::json!(3);
        assert_eq!(parse(&explicit).unwrap().ui.tiles[0].qml_generation, 3);

        let mut zero = value;
        zero["ui"]["tiles"][0]["qml_generation"] = serde_json::json!(0);
        assert!(error(&zero).contains("qml_generation 0 (minimum 1)"));
    }

    #[test]
    fn unknown_system_change_blocks() {
        let mut value = schema2_value();
        value["system_changes"] = serde_json::json!([{"kind": "not-a-real-change"}]);
        assert!(error(&value).contains("unknown variant"));
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let mut value = schema2_value();
        value["unknown_field"] = serde_json::json!(true);
        assert!(error(&value).contains("unknown field"));

        let mut value = schema2_value();
        value["services"][0]["require_active"] = serde_json::json!(true);
        assert!(error(&value).contains("unknown field"));

        let mut value = schema2_value();
        value["ui"]["tiles"][0]["extra"] = serde_json::json!(true);
        assert!(error(&value).contains("unknown field"));

        let mut value = schema2_value();
        value["prior"] = serde_json::json!({
            "kind": "sha256",
            "value": "a".repeat(64)
        });
        assert!(error(&value).contains("unknown field"));

        let mut value = schema2_value();
        value["system_changes"][0]["extra"] = serde_json::json!(true);
        assert!(error(&value).contains("unknown field"));
    }

    #[test]
    fn mixed_prior_inventory_is_rejected() {
        let mut value = schema2_value();
        let hash = "a".repeat(64);
        value["files"][0]["prior"] = serde_json::json!({
            "kind": "sha256",
            "value": hash.clone(),
            "any_of": [hash.clone()]
        });
        assert!(error(&value).contains("legacy any_of"));

        let mut value = schema2_value();
        value["files"][0]["prior"] = serde_json::json!({
            "kind": "any_of",
            "values": ["a".repeat(64)],
            "value": "b".repeat(64)
        });
        assert!(error(&value).contains("does not allow `value`"));

        let mut value = schema2_value();
        value["files"][0]["prior"] =
            serde_json::json!({"kind": "absent", "value": "a".repeat(64)});
        assert!(error(&value).contains("does not allow `value`"));

        let mut value = schema2_value();
        value["files"][0]["prior"] =
            serde_json::json!({"kind": "installed", "values": []});
        assert!(error(&value).contains("does not allow `values`"));
    }

    #[test]
    fn invalid_scope_and_class_scope_combinations_are_rejected() {
        let mut value = schema2_value();
        value["scope"] = serde_json::json!("global");
        assert!(error(&value).contains("unknown package scope"));

        let mut value = schema2_value();
        value.as_object_mut().unwrap().remove("scope");
        assert!(error(&value).contains("requires a scope"));

        let mut value = schema2_value();
        value["class"] = serde_json::json!("mod");
        value["scope"] = serde_json::json!("package");
        assert!(error(&value).contains("cannot use scope"));
    }

    #[test]
    fn schema2_requires_lineage() {
        let mut value = schema2_value();
        value.as_object_mut().unwrap().remove("lineage");
        assert!(error(&value).contains("requires a lineage"));
    }

    #[test]
    fn bad_prior_hashes_are_rejected() {
        let mut value = schema2_value();
        value["files"][0]["prior"] =
            serde_json::json!({"kind": "any_of", "values": ["abc"]});
        assert!(error(&value).contains("invalid sha256 in prior any_of"));

        let mut value = schema2_value();
        value["files"][3]["prior"] = serde_json::json!({"kind": "any_of", "values": []});
        assert!(error(&value).contains("has no hashes"));

        let mut value = schema2_value();
        let hash = "a".repeat(64);
        value["files"][0]["prior"] = serde_json::json!({
            "kind": "sha256",
            "value": hash.clone(),
            "any_of": [hash.clone()]
        });
        assert!(error(&value).contains("legacy any_of"));

        let mut value = schema2_value();
        value["files"][0]["prior"] = serde_json::json!({
            "kind": "any_of",
            "values": ["a".repeat(64)],
            "value": "b".repeat(64)
        });
        assert!(error(&value).contains("does not allow `value`"));
    }

    #[test]
    fn non_package_owned_unit_is_rejected() {
        let mut value = schema2_value();
        value["services"][0]["unit"] = serde_json::json!("vendor-daemon.service");
        assert!(error(&value).contains("is not installed by this package"));
    }

    #[test]
    fn canonical_service_fields_are_enforced() {
        let mut value = schema2_value();
        value["services"][0]["start"] = serde_json::json!("maybe");
        assert!(parse(&value).is_err());

        let mut value = schema2_value();
        value["services"][0]["require_active"] = serde_json::json!(true);
        assert!(parse(&value).is_err());

        let mut value = schema2_value();
        value["services"][0]["enabled"] = serde_json::json!(true);
        assert!(error(&value).contains("legacy `enabled`"));

        let mut value = schema2_value();
        value["services"][0]["active"] = serde_json::json!(true);
        assert!(error(&value).contains("legacy `active`"));

        let mut value = schema2_value();
        value["services"][0]["start"] = serde_json::json!(true);
        assert!(error(&value).contains("must be \"try\" or \"require\""));

        let mut value = schema2_value();
        value["services"][0]["start"] = serde_json::json!("try");
        value["services"][0].as_object_mut().unwrap().remove("runtime_control");
        let manifest = parse(&value).unwrap();
        assert_eq!(manifest.services[0].start, Some(ServiceStart::Try));
    }

    #[test]
    fn service_activation_accepts_schema1_names() {
        use serde_json::json;
        let value = json!({
            "schema": 1,
            "id": "demo",
            "version": "1.0.0",
            "class": "app",
            "firmware": ["FW"],
            "arch": ["x86_64"],
            "payload": [{"path": "unit", "sha256": "0".repeat(64), "size": 1}],
            "files": [{
                "payload": "unit",
                "destination": "/etc/systemd/system/demo.service",
                "sha256": "0".repeat(64),
                "size": 1,
                "prior": {"kind": "sha256", "value": "0".repeat(64)}
            }],
            "services": [{"unit": "demo.service", "enabled": true, "active": true}]
        });
        let manifest = parse(&value).unwrap();
        assert!(manifest.services[0].enable);
        assert_eq!(manifest.services[0].start, Some(ServiceStart::Require));
        assert!(!manifest.services[0].runtime_control);
        let encoded = serde_json::to_vec(&manifest).unwrap();
        let again = Manifest::from_json(&encoded).unwrap();
        assert!(again.services[0].enable);
        assert_eq!(again.services[0].start, Some(ServiceStart::Require));
    }

    #[test]
    fn prior_unit_variants_reject_extra_keys() {
        let mut value = schema2_value();
        value["files"][0]["prior"] = serde_json::json!({"kind": "absent", "value": "0".repeat(64)});
        assert!(error(&value).contains("does not allow `value`"));

        let mut value = schema2_value();
        value["files"][0]["prior"] = serde_json::json!({"kind": "installed", "values": []});
        assert!(error(&value).contains("does not allow `values`"));

        let mut value = schema2_value();
        value["files"][0]["prior"] = serde_json::json!({"kind": "sha256", "value": "0".repeat(64), "values": []});
        assert!(error(&value).contains("does not allow `values`"));

        let mut value = schema2_value();
        value["files"][0]["prior"] = serde_json::json!({"kind": "any_of", "values": ["0".repeat(64)], "value": "0".repeat(64)});
        assert!(error(&value).contains("does not allow `value`"));
    }

    #[test]
    fn unit_system_change_variants_reject_extra_keys() {
        let mut value = schema2_value();
        value["system_changes"] = serde_json::json!([{"kind": "home-ui-refresh", "reason": "x"}]);
        assert!(error(&value).contains("does not allow `reason`"));

        let mut value = schema2_value();
        value["system_changes"] = serde_json::json!([{"kind": "wifi-namespace-migrate", "version": 1, "junk": true}]);
        assert!(error(&value).contains("does not allow `junk`"));
    }

    #[test]
    fn adoption_descriptor_is_validated() {
        let value = schema2_value();
        let manifest = parse(&value).unwrap();
        assert_eq!(manifest.adopt.first().unwrap().legacy_id, "wifi1b");

        let mut bad = value.clone();
        bad["adopt"]["inventory_path"] = serde_json::json!("/rw_data/../etc/passwd");
        assert!(error(&bad).contains("'..' path component"), "{}", error(&bad));

        let mut bad = value;
        bad["adopt"]["legacy_id"] = serde_json::json!("Bad ID");
        assert!(error(&bad).contains("invalid adoption legacy id"));
    }

    #[test]
    fn adopt_accepts_empty_array_object_and_single_item_array() {
        let mut absent = schema2_value();
        absent.as_object_mut().unwrap().remove("adopt");
        assert!(parse(&absent).unwrap().adopt.is_empty());

        let mut empty = schema2_value();
        empty["adopt"] = serde_json::json!([]);
        assert!(parse(&empty).unwrap().adopt.is_empty());

        let mut object = schema2_value();
        object["adopt"] = serde_json::json!({
            "legacy_id": "wifi1b",
            "inventory_path": "/rw_data/wifi1b"
        });
        assert_eq!(parse(&object).unwrap().adopt.len(), 1);

        let mut array = schema2_value();
        array["adopt"] = serde_json::json!([{
            "legacy_id": "wifi1b",
            "inventory_path": "/rw_data/wifi1b"
        }]);
        assert_eq!(parse(&array).unwrap().adopt.len(), 1);

        let mut too_many = schema2_value();
        too_many["adopt"] = serde_json::json!([
            {"legacy_id": "wifi1b", "inventory_path": "/rw_data/wifi1b"},
            {"legacy_id": "wifi", "inventory_path": "/rw_data/wifi"}
        ]);
        assert!(error(&too_many).contains("at most one adoption descriptor"));
    }

    fn tweaks_descriptor() -> serde_json::Value {
        serde_json::json!({
            "contract": "ui.contributions@1",
            "schema": 1,
            "host": "tweaks",
            "host_abi": "ui.host.tweaks@1",
            "package": "wifi",
            "type": "control",
            "controls": [{
                "id": "night-mode",
                "kind": "toggle",
                "title": "Night mode",
                "order": 20,
                "default": true,
                "apply": {"kind": "http", "service": "wifi"}
            }]
        })
    }

    #[test]
    fn mod_packages_may_contribute_controls_but_not_tiles() {
        let mut value = schema2_value();
        value["class"] = serde_json::json!("mod");
        value["scope"] = serde_json::json!("system");
        value["ui"] = serde_json::json!({"contributions": [tweaks_descriptor()]});
        assert!(parse(&value).is_ok());
        value["ui"]["tiles"] = serde_json::json!([{
            "tile_id": "demo",
            "order": 1,
            "display_name": "Demo",
            "tile_qml": "/app/share/demo/Tile.qml",
            "page_qml": "/app/share/demo/Page.qml",
            "icon": "/app/share/demo/icon.png"
        }]);
        assert!(error(&value).contains("cannot declare UI tiles"));
    }

    #[test]
    fn ui_contributions_match_ts0_descriptor_shape() {
        let mut value = schema2_value();
        value["ui"]["contributions"] = serde_json::json!([tweaks_descriptor()]);
        let manifest = parse(&value).unwrap();
        assert_eq!(manifest.ui.contributions.len(), 1);
        assert_eq!(
            manifest.ui.contributions[0].controls[0].kind,
            ControlKind::Toggle
        );

        let mut duplicate = value.clone();
        let mut descriptor = tweaks_descriptor();
        let first_control = descriptor["controls"][0].clone();
        descriptor["controls"]
            .as_array_mut()
            .unwrap()
            .push(first_control);
        duplicate["ui"]["contributions"] = serde_json::json!([descriptor]);
        assert!(error(&duplicate).contains("duplicate control"));

        let mut host = value.clone();
        host["ui"]["contributions"][0]["host"] = serde_json::json!("unknown");
        assert!(error(&host).contains("unsupported ui contribution host/abi/type"));

        let mut schema = value.clone();
        schema["ui"]["contributions"][0]["schema"] = serde_json::json!(2);
        assert!(error(&schema).contains("unsupported ui contribution schema"));

        let mut package = value.clone();
        package["ui"]["contributions"][0]["package"] = serde_json::json!("other");
        assert!(error(&package).contains("claims package"));

        let mut unknown = value;
        unknown["ui"]["contributions"][0]["extra"] = serde_json::json!(true);
        assert!(error(&unknown).contains("unknown field"));

        let mut slider = tweaks_descriptor();
        slider["controls"][0] = serde_json::json!({
            "id": "brightness", "kind": "slider", "title": "Brightness",
            "order": 30, "min": 0, "max": 10, "step": 1, "base": 0,
            "unit": "steps", "default": 5,
            "apply": {"kind": "http", "service": "wifi"}
        });
        let mut value = schema2_value();
        value["ui"]["contributions"] = serde_json::json!([slider.clone()]);
        assert!(parse(&value).is_ok());
        slider["controls"][0]["default"] = serde_json::json!(11);
        value["ui"]["contributions"] = serde_json::json!([slider]);
        assert!(error(&value).contains("outside min..max"));

        let mut action = tweaks_descriptor();
        action["controls"][0] = serde_json::json!({
            "id": "apply-now", "kind": "action", "title": "Apply",
            "order": 40, "apply": {"kind": "http", "service": "wifi"}
        });
        let mut value = schema2_value();
        value["ui"]["contributions"] = serde_json::json!([action.clone()]);
        assert!(error(&value).contains("requires an explicit confirm message"));

        action["controls"][0]["confirm"] = serde_json::json!("Apply now?");
        let mut value = schema2_value();
        value["ui"]["contributions"] = serde_json::json!([action.clone()]);
        assert!(parse(&value).is_ok());
        action["controls"][0]["confirm"] = serde_json::json!("   ");
        let mut value = schema2_value();
        value["ui"]["contributions"] = serde_json::json!([action]);
        assert!(error(&value).contains("invalid confirm message"));

        let page = serde_json::json!({
            "contract": "ui.contributions@1",
            "schema": 1,
            "host": "network",
            "host_abi": "ui.host.network@1",
            "package": "wifi",
            "type": "page",
            "contributions": [{
                "id": "wifi", "type": "page", "title": "WiFi", "order": 10,
                "path": "scourge-packages/wifi/Page.qml",
                "sha256": "a".repeat(64),
                "generation": "2026-12-09T00:00:00Z"
            }]
        });
        let mut value = schema2_value();
        value["ui"]["contributions"] = serde_json::json!([page]);
        assert!(parse(&value).is_ok());
    }

    // H3: the contract schemas follow the parser. `account-ensure` has no
    // preserve_uid, and only a requirement may carry a version range.
    #[test]
    fn account_ensure_and_capability_ranges_follow_the_parser() {
        let mut value = schema2_value();
        value["system_changes"][0]["preserve_uid"] = serde_json::json!(true);
        assert!(error(&value).contains("unknown field"), "{}", error(&value));

        // account-rename keeps preserve_uid.
        let mut value = schema2_value();
        value["system_changes"][1]["preserve_uid"] = serde_json::json!(false);
        assert!(parse(&value).is_ok());

        // A provider is an exact version; only `requires` may add a range.
        let mut value = schema2_value();
        value["relations"]["provides"][0]["range"] = serde_json::json!(">=1.0.0");
        assert!(
            error(&value).contains("may not declare a range"),
            "{}",
            error(&value)
        );

        let mut value = schema2_value();
        value["relations"]["requires"][0]["range"] = serde_json::json!(">=1.0.0");
        assert!(parse(&value).is_ok());
    }

    // Base compatibility: prior pins are 64 hex digits in either case, exactly
    // as schema 1 always accepted them.
    #[test]
    fn prior_hashes_are_hex_in_either_case() {
        let mut value = schema2_value();
        value["files"][0]["prior"] =
            serde_json::json!({"kind": "sha256", "value": "A".repeat(64)});
        assert!(parse(&value).is_ok());

        let mut value = schema2_value();
        value["files"][4]["prior"] =
            serde_json::json!({"kind": "any_of", "values": ["B".repeat(64)]});
        assert!(parse(&value).is_ok());

        let mut value = schema2_value();
        value["files"][0]["prior"] =
            serde_json::json!({"kind": "sha256", "value": "g".repeat(64)});
        assert!(
            error(&value).contains("invalid sha256 in prior"),
            "{}",
            error(&value)
        );

        let mut value = schema2_value();
        value["files"][4]["prior"] =
            serde_json::json!({"kind": "any_of", "values": ["g".repeat(64)]});
        assert!(
            error(&value).contains("invalid sha256 in prior any_of"),
            "{}",
            error(&value)
        );
    }

    #[test]
    fn relation_conflicts_are_rejected() {
        let mut value = schema2_value();
        let capability = value["relations"]["provides"][0].clone();
        value["relations"]["provides"]
            .as_array_mut()
            .unwrap()
            .push(capability);
        assert!(error(&value).contains("duplicate provided capability"));

        let mut value = schema2_value();
        value["relations"]["conflicts"] = serde_json::json!([
            {"name": "scourge.wifi", "version": 1, "severity": "soft"}
        ]);
        assert!(error(&value).contains("conflicts with a capability it provides"));

        let mut value = schema2_value();
        value["relations"]["conflicts"] = serde_json::json!([
            {"name": "scourge.core", "version": 1, "severity": "hard"}
        ]);
        assert!(error(&value).contains("requires and conflicts"));

        let mut value = schema2_value();
        value["relations"]["replaces"] = serde_json::json!(["wifi1b", "wifi1b"]);
        assert!(error(&value).contains("duplicate replaced package id"));
    }

    #[test]
    fn ui_and_data_paths_are_owned_and_allowlisted() {
        let mut value = schema2_value();
        value["ui"]["tiles"][0]["page_qml"] =
            serde_json::json!("/app/share/other/Page.qml");
        assert!(error(&value).contains("not a package-owned destination"));

        let mut value = schema2_value();
        value["ui"]["tiles"][0]["page_qml"] =
            serde_json::json!("scourge-packages/other/Page.qml");
        assert!(error(&value).contains("must be package-owned or under"));

        let mut value = schema2_value();
        value["data"][0]["path"] = serde_json::json!("/etc/wifi");
        assert!(error(&value).contains("package data must live under"));

        let mut value = schema2_value();
        value["ui"]["tiles"][0]["tile_qml"] = serde_json::json!(
            "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/wifi/%2e%2e/%2e%2e/secret/Tile.qml"
        );
        assert!(error(&value).contains("URL escape/query/fragment"));

        let mut value = schema2_value();
        value["ui"]["tiles"][0]["page_qml"] = serde_json::json!(
            "scourge-packages/wifi/%2e%2e/Page.qml"
        );
        assert!(error(&value).contains("URL escape/query/fragment"));
    }

    fn tempfile_dir() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "scourge-manifest-test-{}-{}",
            std::process::id(),
            crate::util::now_epoch()
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn package_version_grammar_accepts_release_pre_release_and_build() {
        for accepted in [
            "1.2.1",
            "0.1.0",
            "1.2.1dev",
            "1.2.1-dev",
            "1.2.1dev+abc1234",
            "1.2.1-rc1",
            "1.2.1rc1",
            "1.2.1-rc12+0123456789abcdef0123456789abcdef01234567",
        ] {
            validate_package_version(accepted)
                .unwrap_or_else(|error| panic!("{accepted} must parse: {error}"));
        }
        for rejected in [
            "",
            "1.2",
            "1.2.1.0",
            "v1.2.1",
            "1.2.1-alpha",
            "1.2.1rc",
            "1.2.1rc-1",
            "1.2.1+build",
            "1.2.1+abc",
            "1.2.1+ABC1234",
            "1.2.1+abc1234+def5678",
            " 1.2.1",
            "1.2.1 ",
            "1.2.x",
        ] {
            assert!(
                validate_package_version(rejected).is_err(),
                "{rejected} must be rejected"
            );
        }
    }

    #[test]
    fn package_version_range_comparison_uses_the_numeric_core() {
        assert!(version_matches_package(">=1.2.0", "1.2.1dev+abc1234").unwrap());
        assert!(version_matches_package(">=1.2.0", "1.2.1-rc1").unwrap());
        assert!(version_matches_package("=1.2.1", "1.2.1+abc1234").unwrap());
        assert!(!version_matches_package(">=1.3.0", "1.2.1dev").unwrap());
        assert!(package_version_core("1.2.1dev+abc1234").unwrap() == vec![1, 2, 1]);
        assert!(package_version_core("1.2.1-rc1").unwrap() == vec![1, 2, 1]);
        // Capability ranges keep their short operands.
        assert!(version_matches_capability(">=2", 2).unwrap());
        assert!(!version_matches_capability(">=3", 2).unwrap());
        // Unknown suffixes stay errors in ranges too.
        assert!(version_matches_package(">=1.2.0", "1.2.1-alpha").is_err());
    }

    #[test]
    fn manifest_rejects_unknown_version_suffix() {
        let mut m = minimal();
        m.version = "1.2.1-alpha".into();
        let error = m.validate().unwrap_err().to_string();
        assert!(error.contains("unknown suffix"), "{error}");
        m.version = "1.2.1dev+abc1234".into();
        m.validate().unwrap();
    }
}