// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Exact legacy adoption: verify one complete catalogued set, snapshot it and
//! write a `legacy-adopted` receipt without changing managed bytes.
//!
//! Catalog schema 2 replaces per-file `any_of` hash lists with complete
//! captured sets. Every file declared by exactly one set must exist with the
//! exact sha256/size/mode, `external_files` are adopted by exact path outside
//! the inventory, and `owner_links` are captured/restored as symlinks. Mixed
//! sets, unknown inventory files and partial matches stop before any write.

use crate::state::{FileRecord, Installed, OwnerLinkRecord, Paths};
use crate::util::{
    atomic_write, copy_file_with_metadata, copy_smack_xattrs_strict, ensure_parent, free_space,
    fsync_dir, is_reserved_manager_path, is_reserved_unit, now_epoch, read_xattr,
    reject_raw_path_components, reject_symlink_destination, sha256_file, validate_destination,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// The one catalog generation this manager understands. Schema 1 expressed
/// adoption as per-file `any_of` hashes; that shape is rejected, not upgraded.
pub const CATALOG_SCHEMA: u32 = 2;

/// Inodes reserved on top of the measured snapshot need: the receipt, the
/// backup directory chain, the journal and the audit/log files.
const INODE_RESERVE: u64 = 16;

/// The durable record of an in-flight adoption. It is written before the
/// legacy unit is stopped, so recovery can either finish the adoption or put
/// the captured service state back. The snapshot path is part of the record
/// because a rollback deletes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct AdoptionPending {
    package: String,
    legacy_id: String,
    snapshot: String,
    service: String,
    active: bool,
    /// Prior boot-time enablement, captured for the same restore. Absent on
    /// records written before adoption captured it (or when the service seams
    /// are off), and an unknown state is never replayed as a disable.
    #[serde(default)]
    enabled: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyCatalog {
    pub schema: u32,
    pub packages: Vec<LegacyPackage>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyPackage {
    pub legacy_id: String,
    pub package: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub lineage: String,
    #[serde(default)]
    pub display_name: String,
    pub inventory_path: String,
    #[serde(default)]
    pub service: String,
    /// Quiesce probe. Required key; `null` means "nothing declared". The
    /// field is `Option` for the value, not for presence: `deserialize_with`
    /// keeps serde from accepting a catalog that simply omits the key, which
    /// is what the schema and docs/25 §4 promise.
    #[serde(deserialize_with = "deserialize_service_probe")]
    pub service_probe: Option<ServiceProbe>,
    pub sets: Vec<LegacySet>,
    pub host_variants: Vec<HostVariant>,
    /// Restore source for the patched host file (A2 migration contract).
    pub restore_source: String,
    /// A2 migration contract. Required key; `{}` when unused. This manager
    /// parses and validates shape only and invents no behavior from it.
    pub migration: serde_json::Map<String, serde_json::Value>,
    /// Capability declarations for A2 conflict planning; unused by A1.
    pub provides: Vec<serde_json::Value>,
}

/// Deserialize a required `service_probe` key whose value may be `null`.
/// Serde's own `Option` handling would silently accept a missing key; going
/// through this function keeps the key mandatory.
fn deserialize_service_probe<'de, D>(deserializer: D) -> Result<Option<ServiceProbe>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<ServiceProbe>::deserialize(deserializer)
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ServiceProbe {
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub process: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LegacySet {
    pub set_id: String,
    pub set_source: String,
    /// `captured` sets participate in matching; `capture-pending` sets are
    /// recorded but never adopted.
    pub capture_status: String,
    pub files: Vec<LegacyFile>,
    pub external_files: Vec<LegacyFile>,
    pub owner_links: Vec<OwnerLink>,
    pub owner_data: Vec<String>,
    pub accounts: Vec<LegacyAccount>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyFile {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub mode: u32,
    /// Declared SMACK labels. A declared attribute that is missing, or a
    /// snapshot filesystem that refuses it, fails closed.
    #[serde(default)]
    pub xattrs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerLink {
    pub path: String,
    pub target: String,
    pub kind: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyAccount {
    pub path: String,
    pub line: String,
    #[serde(default)]
    pub optional: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HostVariant {
    pub patched_sha256: String,
    pub restore_sha256: String,
    pub restore_source: String,
    pub size: u64,
    pub mode: u32,
}

#[derive(Debug, Serialize)]
pub struct AdoptResult {
    pub status: String,
    pub verified: bool,
    pub legacy_id: String,
    pub package: String,
    pub inventory_path: String,
    pub set_id: String,
    pub managed: Vec<String>,
    pub external_files: Vec<String>,
    pub owner_data: Vec<String>,
    pub owner_links: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    pub service: String,
    pub service_active: bool,
    pub service_enabled: bool,
    pub service_stopped: bool,
    pub snapshot_bytes: u64,
    pub snapshot_inodes: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CapacityNeed {
    bytes: u64,
    inodes: u64,
}

impl CapacityNeed {
    pub(crate) fn add(&mut self, bytes: u64, inodes: u64) {
        self.bytes = self.bytes.saturating_add(bytes);
        self.inodes = self.inodes.saturating_add(inodes);
    }

    /// The bytes this need accounts for. A2 `migrate` asserts its preflight
    /// counts the patched host file it copies, not the restore variant.
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }
}

impl LegacyCatalog {
    /// Parse and validate a catalog document. The schema tag is checked before
    /// the rest of the document so a schema-1 catalog reports the schema error
    /// instead of an incidental field error.
    pub fn parse(bytes: &[u8]) -> Result<LegacyCatalog> {
        let value: serde_json::Value =
            serde_json::from_slice(bytes).context("legacy catalog is not valid JSON")?;
        let schema = value
            .get("schema")
            .and_then(|schema| schema.as_u64())
            .unwrap_or(0);
        if schema != CATALOG_SCHEMA as u64 {
            bail!(
                "unsupported legacy catalog schema {schema}; schema {CATALOG_SCHEMA} is required \
                 (schema 1 used per-file any_of adoption and is rejected, not upgraded)"
            );
        }
        let catalog: LegacyCatalog =
            serde_json::from_value(value).context("invalid legacy catalog")?;
        validate_catalog(&catalog)?;
        Ok(catalog)
    }
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn under(path: &str, prefix: &str) -> bool {
    path == prefix || path.starts_with(&format!("{prefix}/"))
}

/// Catalog ids become directory names under `backups/`, so the catalog rule is
/// stricter than the receipt rule in [`Paths::id_is_safe`]:
/// `^[a-z0-9][a-z0-9.-]{0,63}$`, no `..` substring, no trailing `.` or `-`,
/// and `.`/`..` are rejected explicitly. A legacy id such as `..` would
/// otherwise make the adoption snapshot and its removal escape the state root.
fn validate_catalog_id(value: &str, what: &str) -> Result<()> {
    let invalid = || {
        anyhow::anyhow!(
            "invalid {what} {value:?}: expected ^[a-z0-9][a-z0-9.-]{{0,63}}$, no '..' and no \
             leading or trailing '.' or '-'"
        )
    };
    if value == "." || value == ".." {
        return Err(invalid());
    }
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return Err(invalid());
    }
    let first = bytes[0];
    if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
        return Err(invalid());
    }
    if !bytes.iter().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'.' || *byte == b'-'
    }) {
        return Err(invalid());
    }
    if value.contains("..") {
        return Err(invalid());
    }
    let last = bytes[bytes.len() - 1];
    if last == b'.' || last == b'-' {
        return Err(invalid());
    }
    Ok(())
}

/// A legacy service is a systemd unit name: `^[A-Za-z0-9:_.@-]+\.service$`,
/// no leading `-`, no separator and no whitespace. Empty means "no unit".
///
/// Shared with A2 `migrate`, which stops the same unit and must apply the same
/// name gate before it probes anything.
pub(crate) fn validate_service_unit(unit: &str) -> Result<()> {
    if unit.is_empty() {
        return Ok(());
    }
    let body = unit.strip_suffix(".service").ok_or_else(|| {
        anyhow::anyhow!(
            "legacy service {unit:?} is not a systemd unit name; expected <name>.service"
        )
    })?;
    if body.is_empty()
        || body.starts_with('-')
        || !body
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '.' | '@' | '-'))
    {
        bail!(
            "legacy service {unit:?} is not a systemd unit name; expected \
             ^[A-Za-z0-9:_.@-]+\\.service$ with no leading '-'"
        );
    }
    Ok(())
}

/// A1 adoption only takes a legacy inventory under `/rw_data`. `/app` host QML
/// is A2 `migrate`, never A1 adoption.
const A1_INVENTORY_ROOT: &str = "/rw_data/";

fn reject_app_path(value: &str, what: &str) -> Result<()> {
    if under(value, "/app") {
        bail!("{what} {value} is host QML under /app; /app is A2 `migrate`, never A1 adoption");
    }
    Ok(())
}

/// Absolute contract path: no `.`/`..` components, no URL escapes, no NUL.
/// This deliberately skips the manager's package destination allowlist: it is
/// how `restore_source` (which may live under `/media`) is checked.
fn validate_contract_path(value: &str, what: &str) -> Result<()> {
    if value.is_empty() || value.contains('\0') {
        bail!("{what} is empty or contains NUL");
    }
    reject_raw_path_components(value, what, true)?;
    if value.contains('%') || value.contains('?') || value.contains('#') {
        bail!("{what} contains a URL escape/query/fragment: {value}");
    }
    let path = Path::new(value);
    if !path.is_absolute() {
        bail!("{what} is not absolute: {value}");
    }
    for component in path.components() {
        match component {
            Component::RootDir | Component::Normal(_) => {}
            Component::CurDir => bail!("{what} contains '.' component: {value}"),
            Component::ParentDir => bail!("{what} contains '..': {value}"),
            Component::Prefix(_) => bail!("{what} has a non-Unix prefix: {value}"),
        }
    }
    Ok(())
}

pub(crate) fn validate_restore_source(source: &str, inventory: &str, what: &str) -> Result<()> {
    validate_contract_path(source, what)?;
    reject_app_path(source, what)?;
    if !under(source, inventory) && !under(source, "/media") {
        bail!(
            "{what} {source} must live under the inventory ({inventory}) or /media; \
             the manager never searches for a restore source"
        );
    }
    Ok(())
}

fn validate_link_target(link: &OwnerLink, inventory: &str) -> Result<()> {
    if link.kind != "symlink" {
        bail!(
            "owner link {} must declare kind \"symlink\" (got {:?})",
            link.path,
            link.kind
        );
    }
    validate_destination(&link.path)?;
    reject_app_path(&link.path, "owner link")?;
    if !under(&link.path, inventory) {
        bail!("owner link {} is outside the inventory", link.path);
    }
    if link.path == inventory {
        bail!("owner link {} cannot be the inventory root", link.path);
    }
    if link.target.is_empty() {
        bail!("owner link {} has an empty target", link.path);
    }
    if link.target.starts_with('/') {
        bail!(
            "owner link {} target {:?} is absolute; only a relative in-inventory target is allowed",
            link.path,
            link.target
        );
    }
    reject_raw_path_components(&link.target, "owner link target", false)?;
    for component in Path::new(&link.target).components() {
        match component {
            Component::Normal(_) => {}
            Component::CurDir => bail!(
                "owner link {} target {:?} contains '.'",
                link.path,
                link.target
            ),
            Component::ParentDir => bail!(
                "owner link {} target {:?} escapes with '..'",
                link.path,
                link.target
            ),
            _ => bail!(
                "owner link {} target {:?} is not a relative path",
                link.path,
                link.target
            ),
        }
    }
    let parent = Path::new(&link.path)
        .parent()
        .ok_or_else(|| anyhow::anyhow!("owner link {} has no parent", link.path))?;
    let resolved = parent.join(&link.target).to_string_lossy().to_string();
    if !under(&resolved, inventory) {
        bail!(
            "owner link {} resolves outside the inventory ({})",
            link.path,
            resolved
        );
    }
    Ok(())
}

fn validate_xattrs(file: &LegacyFile) -> Result<()> {
    for (name, value) in &file.xattrs {
        if !name.starts_with("security.SMACK64") {
            bail!(
                "declared xattr {name} on {} is not a security.SMACK64* label; \
                 adoption keeps xattrs, it does not reimplement SMACK",
                file.path
            );
        }
        if name.contains('\0') || value.contains('\0') {
            bail!("declared xattr {name} on {} contains NUL", file.path);
        }
        if value.is_empty() {
            bail!("declared xattr {name} on {} is empty", file.path);
        }
    }
    Ok(())
}

fn validate_file(file: &LegacyFile, inventory: &str, external: bool) -> Result<()> {
    validate_destination(&file.path)?;
    reject_app_path(&file.path, if external { "external file" } else { "managed file" })?;
    if external {
        if under(&file.path, inventory) {
            bail!(
                "external file {} is inside the inventory; declare it in `files` instead",
                file.path
            );
        }
        // A1 adoption takes only the package's own systemd unit outside the
        // inventory. The generic managed allowlist (/usr, /var, /home, /opt)
        // is not an adoption surface.
        if Path::new(&file.path).parent() != Some(Path::new("/etc/systemd/system")) {
            bail!(
                "external file {} is not an exact /etc/systemd/system unit path; A1 adoption \
                 takes only the legacy package's own unit outside the inventory",
                file.path
            );
        }
    } else if !under(&file.path, inventory) {
        bail!(
            "managed file {} is outside the inventory; declare it in `external_files`",
            file.path
        );
    }
    if !is_sha256(&file.sha256) {
        bail!("managed file {} has an invalid sha256 pin", file.path);
    }
    if file.mode & !0o7777 != 0 {
        bail!(
            "managed file {} declares mode {:o} outside 0o7777",
            file.path,
            file.mode
        );
    }
    validate_xattrs(file)
}

fn validate_set(set: &LegacySet, inventory: &str, service: &str) -> Result<()> {
    if set.set_id.is_empty()
        || set.set_id.len() > 64
        || !set
            .set_id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
    {
        bail!("invalid set_id {:?}", set.set_id);
    }
    let source_hash = match set.set_source.split_once(':') {
        Some((kind, hash)) if kind == "legacy-installer" || kind == "owner-asset" => hash,
        _ => bail!(
            "set {} has set_source {:?}; expected `legacy-installer:<sha256>` or `owner-asset:<sha256>`",
            set.set_id,
            set.set_source
        ),
    };
    if !is_sha256(source_hash) {
        bail!("set {} set_source carries an invalid sha256", set.set_id);
    }
    if !matches!(set.capture_status.as_str(), "captured" | "capture-pending") {
        bail!(
            "set {} has capture_status {:?}; expected `captured` or `capture-pending`",
            set.set_id,
            set.capture_status
        );
    }
    if set.files.is_empty() {
        bail!(
            "set {} has no managed files; a complete captured set lists every file",
            set.set_id
        );
    }
    let mut paths = BTreeSet::new();
    for file in &set.files {
        validate_file(file, inventory, false)?;
        if !paths.insert(file.path.clone()) {
            bail!("set {} declares {} more than once", set.set_id, file.path);
        }
    }
    for file in &set.external_files {
        validate_file(file, inventory, true)?;
        if !paths.insert(file.path.clone()) {
            bail!("set {} declares {} more than once", set.set_id, file.path);
        }
        // The one external file A1 takes is the legacy package's own unit, so
        // a declared unit name and the adopted unit path have to agree; two
        // names would mean the catalog describes a different service than the
        // one it quiesces and restores.
        if !service.is_empty() {
            let unit = Path::new(&file.path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            if unit != service {
                bail!(
                    "set {} declares external unit {unit} but the package service is {service}; \
                     a legacy set adopts its own unit or none",
                    set.set_id
                );
            }
        }
    }
    for path in &set.owner_data {
        validate_destination(path)?;
        reject_app_path(path, "owner data")?;
        if !under(path, inventory) {
            bail!("owner data {path} is outside the inventory");
        }
        if paths.contains(path) {
            bail!(
                "set {} declares {path} as both a file and owner data",
                set.set_id
            );
        }
    }
    let mut links = BTreeSet::new();
    for link in &set.owner_links {
        validate_link_target(link, inventory)?;
        if !links.insert(link.path.clone()) {
            bail!(
                "set {} declares owner link {} more than once",
                set.set_id,
                link.path
            );
        }
        if paths.contains(&link.path) {
            bail!(
                "set {} declares {} as both a file and an owner link",
                set.set_id,
                link.path
            );
        }
    }
    for account in &set.accounts {
        validate_destination(&account.path)?;
        if account.line.is_empty() {
            bail!("account entry {} has an empty expected line", account.path);
        }
    }
    Ok(())
}

pub fn validate_catalog(catalog: &LegacyCatalog) -> Result<()> {
    if catalog.packages.is_empty() {
        bail!("legacy catalog declares no packages");
    }
    let mut ids = BTreeSet::new();
    let mut packages = BTreeSet::new();
    let mut pairs = BTreeSet::new();
    for package in &catalog.packages {
        validate_catalog_id(&package.legacy_id, "legacy id")?;
        validate_catalog_id(&package.package, "package id")?;
        if !ids.insert(package.legacy_id.clone()) {
            bail!("legacy id {} is declared more than once", package.legacy_id);
        }
        if !packages.insert(package.package.clone()) {
            bail!("package {} is declared more than once", package.package);
        }
        if !pairs.insert((package.legacy_id.clone(), package.package.clone())) {
            bail!(
                "legacy id {} / package {} pair is declared more than once",
                package.legacy_id,
                package.package
            );
        }
        validate_service_unit(&package.service)
            .with_context(|| format!("package {}", package.package))?;
        validate_destination(&package.inventory_path)
            .with_context(|| format!("package {} inventory_path", package.package))?;
        reject_app_path(&package.inventory_path, "inventory_path")?;
        if !package.inventory_path.starts_with(A1_INVENTORY_ROOT) {
            bail!(
                "package {} inventory_path {} must be a directory under /rw_data; A1 adoption \
                 never scans /app, /etc, /usr, /var, /home or /opt trees",
                package.package,
                package.inventory_path
            );
        }
        reject_raw_path_components(&package.inventory_path, "inventory_path", true)?;
        if package.sets.is_empty() {
            bail!("package {} declares no sets", package.package);
        }
        let mut set_ids = BTreeSet::new();
        for set in &package.sets {
            validate_set(set, &package.inventory_path, &package.service)
                .with_context(|| format!("package {} set {}", package.package, set.set_id))?;
            if !set_ids.insert(set.set_id.clone()) {
                bail!(
                    "package {} declares set {} more than once",
                    package.package,
                    set.set_id
                );
            }
        }
        if let Some(probe) = &package.service_probe {
            if probe.port.is_none() && probe.process.is_none() {
                bail!(
                    "package {} service_probe declares neither a port nor a process",
                    package.package
                );
            }
            if probe.port == Some(0) {
                bail!("package {} service_probe port 0 is invalid", package.package);
            }
            if let Some(process) = &probe.process {
                if process.is_empty()
                    || process.len() > 64
                    || !process
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
                {
                    bail!(
                        "package {} service_probe process {:?} is not a process name",
                        package.package,
                        process
                    );
                }
            }
        }
        validate_restore_source(
            &package.restore_source,
            &package.inventory_path,
            "restore_source",
        )
        .with_context(|| format!("package {}", package.package))?;
        let mut patched = BTreeSet::new();
        for variant in &package.host_variants {
            if !is_sha256(&variant.patched_sha256) || !is_sha256(&variant.restore_sha256) {
                bail!(
                    "package {} host variant carries an invalid sha256",
                    package.package
                );
            }
            if !patched.insert(variant.patched_sha256.clone()) {
                bail!(
                    "package {} maps patched_sha256 {} more than once; one patched host hash has \
                     exactly one restore variant",
                    package.package,
                    variant.patched_sha256
                );
            }
            if variant.mode & !0o7777 != 0 {
                bail!(
                    "package {} host variant mode {:o} is outside 0o7777",
                    package.package,
                    variant.mode
                );
            }
            validate_restore_source(
                &variant.restore_source,
                &package.inventory_path,
                "host variant restore_source",
            )
            .with_context(|| format!("package {}", package.package))?;
        }
        for provide in &package.provides {
            if !provide.is_string() && !provide.is_object() {
                bail!(
                    "package {} provides entry is neither a string nor an object",
                    package.package
                );
            }
        }
    }
    Ok(())
}

fn load_catalog(paths: &Paths) -> Result<LegacyCatalog> {
    let path = paths.legacy_catalog_path();
    if !path.exists() {
        bail!(
            "no legacy catalog at {}; capture the inventory with docs/23 and install the catalog first",
            path.display()
        );
    }
    let bytes = fs::read(&path).with_context(|| format!("cannot read {}", path.display()))?;
    LegacyCatalog::parse(&bytes).with_context(|| format!("invalid legacy catalog {}", path.display()))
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
///
/// A2 `migrate` stops the same unit, so it applies this refusal too: without
/// it a catalogued `service: "scourged.service"` would let the migration
/// stop and disable the manager that authorises it.
pub(crate) fn reject_reserved_service(service: &str) -> Result<()> {
    if service.is_empty() {
        return Ok(());
    }
    let unit = service.rsplit('/').next().unwrap_or(service);
    if is_reserved_unit(unit) {
        bail!("legacy service {service} is a reserved manager unit; refusing adoption");
    }
    Ok(())
}

pub(crate) fn service_active(unit: &str) -> Result<bool> {
    if unit.is_empty() || systemd_disabled() {
        return Ok(false);
    }
    let status = Command::new(systemctl())
        .args(["is-active", "--quiet", unit])
        .status()
        .with_context(|| format!("cannot probe service {unit}"))?;
    Ok(status.success())
}

fn service_enabled(unit: &str) -> Result<bool> {
    if unit.is_empty() || systemd_disabled() {
        return Ok(false);
    }
    let status = Command::new(systemctl())
        .args(["is-enabled", "--quiet", unit])
        .status()
        .with_context(|| format!("cannot probe service {unit} enablement"))?;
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

fn start_service(unit: &str) -> Result<()> {
    if unit.is_empty() || systemd_disabled() {
        return Ok(());
    }
    let status = Command::new(systemctl())
        .args(["start", unit])
        .status()
        .with_context(|| format!("cannot start service {unit}"))?;
    if !status.success() {
        bail!("systemctl start {unit} failed");
    }
    Ok(())
}

fn enable_service(unit: &str) -> Result<()> {
    if unit.is_empty() || systemd_disabled() {
        return Ok(());
    }
    let status = Command::new(systemctl())
        .args(["enable", unit])
        .status()
        .with_context(|| format!("cannot enable service {unit}"))?;
    if !status.success() {
        bail!("systemctl enable {unit} failed");
    }
    Ok(())
}

fn disable_service(unit: &str) -> Result<()> {
    if unit.is_empty() || systemd_disabled() {
        return Ok(());
    }
    let status = Command::new(systemctl())
        .args(["disable", unit])
        .status()
        .with_context(|| format!("cannot disable service {unit}"))?;
    if !status.success() {
        bail!("systemctl disable {unit} failed");
    }
    Ok(())
}

/// Restore the captured active/enabled state after an adopted receipt is
/// removed. `enabled` is `None` when the receipt never captured it: an unknown
/// boot-time state is left alone rather than replayed as a disable, while the
/// active state is still restored in both directions (a unit captured inactive
/// is stopped, not just left as the current state happens to be).
pub fn restore_service_state(unit: &str, active: bool, enabled: Option<bool>) -> Result<()> {
    // The unit name comes from a receipt, which may predate the catalog gates
    // or be edited on disk. Re-check it here so a removal can never probe or
    // control a reserved manager unit.
    validate_service_unit(unit)?;
    reject_reserved_service(unit)?;
    if unit.is_empty() || systemd_disabled() {
        return Ok(());
    }
    if let Some(enabled) = enabled {
        if enabled != service_enabled(unit)? {
            if enabled {
                enable_service(unit)?;
            } else {
                disable_service(unit)?;
            }
        }
        let now_enabled = service_enabled(unit)?;
        if now_enabled != enabled {
            bail!("legacy service {unit} did not return to enabled={enabled} after restore");
        }
    }
    if active != service_active(unit)? {
        if active {
            start_service(unit)?;
        } else {
            stop_service(unit)?;
        }
    }
    let now_active = service_active(unit)?;
    if now_active != active {
        bail!("legacy service {unit} did not return to active={active} after restore");
    }
    Ok(())
}

pub(crate) fn port_is_open(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok()
}

/// Find a running process by `/proc/<pid>/comm`. The kernel truncates `comm`
/// to 15 bytes, so a longer declared name is compared on that prefix.
pub(crate) fn find_process(name: &str) -> Result<Option<u32>> {
    let wanted = name.as_bytes();
    let wanted = &wanted[..wanted.len().min(15)];
    let self_pid = std::process::id();
    for entry in fs::read_dir("/proc").context("cannot scan /proc for the declared process")? {
        let entry = entry?;
        let text = entry.file_name().to_string_lossy().to_string();
        if !text.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let pid: u32 = match text.parse() {
            Ok(pid) => pid,
            Err(_) => continue,
        };
        if pid == self_pid {
            continue;
        }
        let comm = match fs::read(entry.path().join("comm")) {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        let comm = &comm[..comm.iter().position(|b| *b == b'\n').unwrap_or(comm.len())];
        if comm == wanted {
            return Ok(Some(pid));
        }
    }
    Ok(None)
}

pub(crate) fn verify_quiesced(package: &LegacyPackage) -> Result<()> {
    if !package.service.is_empty() && service_active(&package.service)? {
        bail!("legacy service {} is still active", package.service);
    }
    if let Some(probe) = &package.service_probe {
        if let Some(port) = probe.port {
            if port_is_open(port) {
                bail!(
                    "declared legacy port {port} still accepts connections; the prior daemon is not quiesced"
                );
            }
        }
        if let Some(process) = &probe.process {
            if let Some(pid) = find_process(process)? {
                bail!(
                    "declared legacy process {process} is still running (pid {pid}); \
                     the prior daemon is not quiesced"
                );
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
enum WalkEntry {
    File,
    Dir,
    Symlink,
}

/// Walk a tree without following symlinks. Symlinks are reported, never
/// descended into, so an owner link can never escape the inventory scan.
fn walk(root: &Path, out: &mut Vec<(PathBuf, WalkEntry)>) -> Result<()> {
    for entry in fs::read_dir(root).with_context(|| format!("cannot list {}", root.display()))? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            out.push((path, WalkEntry::Symlink));
        } else if meta.is_dir() {
            out.push((path.clone(), WalkEntry::Dir));
            walk(&path, out)?;
        } else if meta.is_file() {
            out.push((path, WalkEntry::File));
        } else {
            bail!("refusing to adopt special file {}", path.display());
        }
    }
    Ok(())
}

pub(crate) fn measure(path: &Path, need: &mut CapacityNeed) -> Result<()> {
    let meta =
        fs::symlink_metadata(path).with_context(|| format!("cannot stat {}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.is_dir() {
        need.add(0, 1);
        for entry in fs::read_dir(path)? {
            measure(&entry?.path(), need)?;
        }
    } else if meta.is_file() {
        need.add(meta.len(), 1);
    } else {
        bail!("refusing to snapshot special file {}", path.display());
    }
    Ok(())
}

fn verify_declared_xattrs(
    source: &Path,
    snapshot: Option<&Path>,
    display: &str,
    declared: &BTreeMap<String, String>,
) -> Result<()> {
    for (name, want) in declared {
        let got = read_xattr(source, name)?;
        let text = got.as_deref().and_then(|value| std::str::from_utf8(value).ok());
        if text != Some(want.as_str()) {
            bail!(
                "{display} does not carry the declared xattr {name}={want:?} (found {text:?}); \
                 a missing SMACK label is a stop, not a silent drop"
            );
        }
        if let Some(snapshot) = snapshot {
            let copied = read_xattr(snapshot, name)?;
            if copied.as_deref() != got.as_deref() {
                bail!(
                    "the adoption snapshot lost declared xattr {name} on {display}; \
                     the snapshot filesystem does not support it"
                );
            }
        }
    }
    Ok(())
}

/// Host path for a contract path whose components are already checked. The
/// managed destination allowlist does not cover intermediate directories such
/// as `/rw_data`, so this joins the fs root directly instead of `Paths::host`.
pub(crate) fn host_path(paths: &Paths, path: &str) -> PathBuf {
    let relative = path.trim_start_matches('/');
    if relative.is_empty() {
        paths.fs_root.clone()
    } else {
        paths.fs_root.join(relative)
    }
}

/// Resolve a contract path that must not be redirected through a link: the
/// inventory root, a managed file and an account file are all read or copied,
/// so neither the destination nor any of its ancestors may be a symlink.
fn checked_host(paths: &Paths, path: &str) -> Result<PathBuf> {
    let host = paths.host(path)?;
    reject_symlink_destination(&host)?;
    Ok(host)
}

/// Reject a path whose ancestors include a symlink. The final component is
/// checked by the caller: a managed or external file must be a regular file,
/// while a declared owner link is the symlink itself. Walking the parents with
/// `symlink_metadata` keeps a link from redirecting a declared file out of the
/// inventory.
fn reject_symlinked_parents(paths: &Paths, path: &str) -> Result<()> {
    let components: Vec<Component> = Path::new(path).components().skip(1).collect();
    let mut current = PathBuf::from("/");
    for component in components.iter().take(components.len().saturating_sub(1)) {
        current.push(component.as_os_str());
        let host = host_path(paths, &current.to_string_lossy());
        match fs::symlink_metadata(&host) {
            Ok(meta) if meta.file_type().is_symlink() => bail!(
                "the parent {} of {path} is a symlink; adoption never follows a link, so a \
                 managed path cannot sit under one",
                current.display()
            ),
            // A missing parent is reported by the file check itself.
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("cannot inspect {}", current.display()))
            }
        }
    }
    Ok(())
}

/// The inventory and manager-territory gate shared by A1 `adopt` and A2
/// `migrate`. It runs before a file is verified or a unit is probed, so a
/// catalog that names manager territory stops on the path alone.
///
/// Manager territory is never adoptable: a receipt that owns the daemon's
/// binary or unit could later "restore" it on removal. The catalog is
/// owner-installed and [`select_set`] hash-gates every declared file, so this
/// refusal only compares paths.
pub(crate) fn check_inventory(paths: &Paths, entry: &LegacyPackage) -> Result<PathBuf> {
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
    for set in &entry.sets {
        for file in set.files.iter().chain(set.external_files.iter()) {
            validate_destination(&file.path)?;
            if is_reserved_manager_path(&file.path) {
                bail!(
                    "managed file {} is manager territory; refusing adoption",
                    file.path
                );
            }
        }
        for path in &set.owner_data {
            validate_destination(path)?;
            if is_reserved_manager_path(path) {
                bail!("owner data {path} is manager territory; refusing adoption");
            }
        }
        for link in &set.owner_links {
            if is_reserved_manager_path(&link.path) {
                bail!(
                    "owner link {} is manager territory; refusing adoption",
                    link.path
                );
            }
        }
    }
    Ok(inventory)
}

/// Verify every declared owner link is a symlink with the exact relative
/// target the catalog records. The link object is captured, never followed.
pub(crate) fn verify_owner_links(paths: &Paths, set: &LegacySet) -> Result<Vec<OwnerLinkRecord>> {
    let mut owner_links = Vec::new();
    for link in &set.owner_links {
        reject_symlinked_parents(paths, &link.path)?;
        let host = paths.host(&link.path)?;
        let meta = fs::symlink_metadata(&host)
            .with_context(|| format!("declared owner link {} is missing", link.path))?;
        if !meta.file_type().is_symlink() {
            bail!(
                "declared owner link {} is not a symlink; refusing to adopt a regular file as a link",
                link.path
            );
        }
        let target = fs::read_link(&host)?;
        if target != Path::new(&link.target) {
            bail!(
                "declared owner link {} points at {:?} (catalog {}); refusing adoption",
                link.path,
                target,
                link.target
            );
        }
        owner_links.push(OwnerLinkRecord {
            path: link.path.clone(),
            target: link.target.clone(),
        });
    }
    Ok(owner_links)
}

fn verify_file(paths: &Paths, file: &LegacyFile) -> Result<()> {
    reject_symlinked_parents(paths, &file.path)?;
    let host = paths.host(&file.path)?;
    let meta = fs::symlink_metadata(&host)
        .with_context(|| format!("declared file {} is missing", file.path))?;
    if meta.file_type().is_symlink() {
        bail!(
            "declared file {} is a symlink, not a regular file",
            file.path
        );
    }
    if !meta.is_file() {
        bail!("declared file {} is not a regular file", file.path);
    }
    if meta.len() != file.size {
        bail!(
            "declared file {} has size {} (catalog {}); refusing a partial set",
            file.path,
            meta.len(),
            file.size
        );
    }
    let mode = meta.mode() & 0o7777;
    if mode != file.mode & 0o7777 {
        bail!(
            "declared file {} has mode {:o} (catalog {:o}); refusing a partial set",
            file.path,
            mode,
            file.mode
        );
    }
    let got = sha256_file(&host)?;
    if got != file.sha256 {
        bail!(
            "declared file {} has sha256 {got} (catalog {}); refusing a partial set",
            file.path,
            file.sha256
        );
    }
    verify_declared_xattrs(&host, None, &file.path, &file.xattrs)
}

/// Select exactly one complete captured set. Zero complete sets and two or
/// more complete sets are both stops; a mixture of files from different sets is
/// named explicitly.
pub(crate) fn select_set<'a>(paths: &Paths, package: &'a LegacyPackage) -> Result<&'a LegacySet> {
    let mut complete = Vec::new();
    let mut partial: Vec<&LegacySet> = Vec::new();
    let mut failures = Vec::new();
    for set in &package.sets {
        if set.capture_status != "captured" {
            failures.push(format!(
                "{}: {} (no complete captured file list)",
                set.set_id, set.capture_status
            ));
            continue;
        }
        let mut matched = 0usize;
        let mut problems = Vec::new();
        for file in set.files.iter().chain(set.external_files.iter()) {
            match verify_file(paths, file) {
                Ok(()) => matched += 1,
                Err(error) => problems.push(format!("{error:#}")),
            }
        }
        if problems.is_empty() {
            complete.push(set);
        } else {
            if matched > 0 {
                partial.push(set);
            }
            failures.push(format!("{}: {}", set.set_id, problems.join("; ")));
        }
    }
    match complete.len() {
        1 => {
            // External files are outside the inventory, so the inventory walk
            // cannot catch a file belonging to another set. A present external
            // file of any other captured set is a mixed inventory, not a match.
            let selected = complete[0];
            let mut strays = Vec::new();
            for set in &package.sets {
                if set.set_id == selected.set_id {
                    continue;
                }
                for file in &set.external_files {
                    if paths.host(&file.path)?.exists() {
                        strays.push(format!("{} (set {})", file.path, set.set_id));
                    }
                }
            }
            if !strays.is_empty() {
                bail!(
                    "legacy inventory for {} matches set {}, but another set's external files \
                     are present: {}; files from different sets never combine",
                    package.legacy_id,
                    selected.set_id,
                    strays.join(", ")
                );
            }
            Ok(selected)
        }
        0 if partial.len() > 1 => {
            let ids: Vec<&str> = partial.iter().map(|set| set.set_id.as_str()).collect();
            bail!(
                "legacy inventory {} partially matches sets {}; no single set is complete and \
                 adoption never combines sets",
                package.legacy_id,
                ids.join(", ")
            )
        }
        0 => bail!(
            "no complete captured set matches {}: {}",
            package.legacy_id,
            failures.join(" | ")
        ),
        _ => {
            let ids: Vec<&str> = complete.iter().map(|set| set.set_id.as_str()).collect();
            bail!(
                "ambiguous legacy inventory for {}: sets {} all match exactly; refusing adoption",
                package.legacy_id,
                ids.join(", ")
            )
        }
    }
}

pub(crate) fn check_capacity(
    need: CapacityNeed,
    limits: &crate::gates::Limits,
    log_headroom: u64,
    available: (u64, u64),
    what: &str,
) -> Result<()> {
    if need.bytes() > limits.max_total_backup_bytes {
        bail!(
            "{what} needs {} bytes, above max_total_backup_bytes {}",
            need.bytes(),
            limits.max_total_backup_bytes
        );
    }
    let required_bytes = need
        .bytes()
        .saturating_add(limits.free_space_margin_bytes)
        .saturating_add(log_headroom);
    if available.0 < required_bytes {
        bail!(
            "not enough free space for {what}: need {required_bytes} bytes \
             ({} snapshot + {} reserve + {} log headroom), {} available",
            need.bytes(),
            limits.free_space_margin_bytes,
            log_headroom,
            available.0
        );
    }
    let required_inodes = need.inodes.saturating_add(INODE_RESERVE);
    if available.1 < required_inodes {
        bail!(
            "not enough free inodes for {what}: need {required_inodes} inodes \
             ({} snapshot + {INODE_RESERVE} reserve), {} available",
            need.inodes,
            available.1
        );
    }
    Ok(())
}

fn snapshot_file(source: &Path, snapshot: &Path, rel: &str) -> Result<PathBuf> {
    let destination = snapshot.join("managed").join(rel.trim_start_matches('/'));
    copy_file_with_metadata(source, &destination)?;
    Ok(destination)
}

pub(crate) fn snapshot_owner(source: &Path, snapshot: &Path, rel: &str) -> Result<()> {
    let destination = snapshot.join("owner").join(rel.trim_start_matches('/'));
    let meta = fs::symlink_metadata(source)?;
    if meta.is_dir() {
        fs::create_dir_all(&destination)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let child = entry.file_name();
            let child = child.to_string_lossy();
            let child_rel = format!("{}/{child}", rel.trim_end_matches('/'));
            snapshot_owner(&entry.path(), snapshot, &child_rel)?;
        }
    } else if meta.file_type().is_symlink() {
        // A captured owner link is stored in the receipt, not as snapshot bytes.
    } else if meta.is_file() {
        copy_file_with_metadata(source, &destination)?;
    } else {
        bail!("refusing to snapshot special file {}", source.display());
    }
    Ok(())
}

/// Recreate the captured owner links and SMACK labels after `remove` restored
/// the snapshot bytes. The receipt stays in place when this fails: a dropped
/// label or link must never be reported as a clean removal.
pub fn restore_after_remove(paths: &Paths, installed: &Installed) -> Result<()> {
    if installed.legacy_id.is_empty() {
        return Ok(());
    }
    let Some(snapshot) = installed
        .adoption_backup
        .as_deref()
        .filter(|path| Path::new(path).is_dir())
    else {
        bail!(
            "adoption snapshot for {} is missing; refusing to drop captured links or SMACK labels",
            installed.id
        );
    };
    let snapshot = Path::new(snapshot);
    for file in &installed.files {
        let backup = file.backup.as_deref().ok_or_else(|| {
            anyhow::anyhow!(
                "adoption backup for {} is missing; refusing to drop a captured SMACK label",
                file.destination
            )
        })?;
        let backup = PathBuf::from(backup);
        if !backup.starts_with(snapshot) {
            bail!(
                "adoption backup for {} is outside the snapshot; refusing to drop a captured SMACK label",
                file.destination
            );
        }
        if !backup.is_file() {
            bail!(
                "adoption snapshot for {} is missing; refusing to drop a captured SMACK label",
                file.destination
            );
        }
        if sha256_file(&backup)? != file.sha256 {
            bail!(
                "adoption snapshot for {} was modified; refusing to drop a captured SMACK label",
                file.destination
            );
        }
        let host = paths.host(&file.destination)?;
        if !host.exists() {
            continue;
        }
        copy_smack_xattrs_strict(&backup, &host)
            .with_context(|| format!("cannot restore SMACK labels on {}", file.destination))?;
    }
    for link in &installed.owner_links {
        let host = paths.host(&link.path)?;
        match fs::symlink_metadata(&host) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let got = fs::read_link(&host)?;
                if got != Path::new(&link.target) {
                    bail!(
                        "captured owner link {} now points at {} (captured {}); refusing to replace it",
                        link.path,
                        got.display(),
                        link.target
                    );
                }
            }
            Ok(_) => bail!(
                "captured owner link {} is occupied by a non-symlink; refusing to replace it",
                link.path
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // Recreating the link writes through its parents, so a parent
                // that became a symlink after adoption would create the link
                // outside the inventory. Fail closed instead: the receipt stays
                // and nothing is written.
                reject_symlinked_parents(paths, &link.path)?;
                ensure_parent(&host)?;
                std::os::unix::fs::symlink(&link.target, &host)
                    .with_context(|| format!("cannot recreate owner link {}", link.path))?;
                fsync_dir(host.parent().unwrap_or(&host))
                    .with_context(|| format!("cannot sync owner link {}", link.path))?;
            }
            Err(error) => {
                return Err(error).with_context(|| format!("cannot inspect {}", link.path))
            }
        }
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
    let inventory = check_inventory(paths, entry)?;
    let set = select_set(paths, entry)?;
    let owner_links = verify_owner_links(paths, set)?;
    for account in &set.accounts {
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

    let mut entries = Vec::new();
    walk(&inventory, &mut entries)?;
    for (path, kind) in &entries {
        let relative = path
            .strip_prefix(&inventory)
            .with_context(|| format!("{} is outside the inventory", path.display()))?;
        let text = format!(
            "{}/{}",
            entry.inventory_path.trim_end_matches('/'),
            relative.to_string_lossy()
        );
        let owner = set.owner_data.iter().any(|prefix| under(&text, prefix));
        match kind {
            WalkEntry::Symlink => {
                // Every symlink has to be a declared owner link: the walk never
                // follows one, and an undeclared link could still redirect a
                // declared path out of the inventory.
                let declared = owner_links.iter().any(|link| link.path == text);
                if !declared {
                    bail!(
                        "unknown symlink {text} in the legacy inventory; every symlink must be \
                         declared in owner_links"
                    );
                }
            }
            // A directory holds no adopted bytes; nested files are checked
            // individually.
            WalkEntry::Dir => {}
            WalkEntry::File => {
                let managed = set.files.iter().any(|file| file.path == text);
                if !managed && !owner {
                    bail!("unknown file {text} in the legacy inventory; refusing adoption");
                }
            }
        }
    }

    let mut need = CapacityNeed::default();
    for file in set.files.iter().chain(set.external_files.iter()) {
        let host = checked_host(paths, &file.path)?;
        need.add(file.size, 1);
        if fs::symlink_metadata(&host)?.len() != file.size {
            bail!("declared file {} changed while it was verified", file.path);
        }
    }
    for path in &set.owner_data {
        let host = paths.host(path)?;
        if host.exists() {
            measure(&host, &mut need)?;
        }
    }

    let active = service_active(&entry.service)?;
    // An adoption that runs with the service seams off (or no unit) never
    // observed enablement: it is recorded as unknown, and `remove` then leaves
    // the boot-time state alone instead of disabling a unit it never saw.
    let enabled = if entry.service.is_empty() || systemd_disabled() {
        None
    } else {
        Some(service_enabled(&entry.service)?)
    };
    let result = |status: &str,
                  verified: bool,
                  snapshot: Option<String>,
                  service_active: bool,
                  service_stopped: bool| AdoptResult {
        status: status.to_string(),
        verified,
        legacy_id: entry.legacy_id.clone(),
        package: entry.package.clone(),
        inventory_path: entry.inventory_path.clone(),
        set_id: set.set_id.clone(),
        managed: set.files.iter().map(|file| file.path.clone()).collect(),
        external_files: set
            .external_files
            .iter()
            .map(|file| file.path.clone())
            .collect(),
        owner_data: set.owner_data.clone(),
        owner_links: owner_links.iter().map(|link| link.path.clone()).collect(),
        snapshot,
        service: entry.service.clone(),
        service_active,
        service_enabled: enabled.unwrap_or(false),
        service_stopped,
        snapshot_bytes: need.bytes,
        snapshot_inodes: need.inodes,
    };
    if !approve {
        return Ok(result("verified", true, None, active, false));
    }

    crate::vehicle::check_park(paths)?;
    let limits = crate::gates::Gates::embedded()
        .map(|gates| gates.limits)
        .unwrap_or(crate::gates::Limits {
            max_payload_file_bytes: 32 * 1024 * 1024,
            max_total_backup_bytes: 32 * 1024 * 1024,
            free_space_margin_bytes: 0,
        });
    let log_headroom = crate::state::Config::load(paths)?.log_total_max_bytes;
    let available = free_space(&paths.backups())?;
    check_capacity(need, &limits, log_headroom, available, "the adoption snapshot")?;

    // The pending record is written before the unit is stopped: once the
    // owner's service is down, recovery must either finish the adoption or put
    // the captured state back. It carries that state (both directions) and the
    // exact snapshot path, so a corrupt record can never point a delete at the
    // backups root or another package's restore point.
    let txn = format!("adopt-{}-{}", legacy_id, now_epoch());
    let txn_dir = paths.transactions().join(&txn);
    let snapshot = paths.backup_txn_dir(&entry.package, &txn)?;
    fs::create_dir_all(&txn_dir)?;
    atomic_write(
        &txn_dir.join("adoption.json"),
        &serde_json::to_vec_pretty(&AdoptionPending {
            package: entry.package.clone(),
            legacy_id: entry.legacy_id.clone(),
            snapshot: snapshot.to_string_lossy().to_string(),
            service: entry.service.clone(),
            active,
            enabled,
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
    // Stop and quiesce are one path: if any post-stop check fails the unit is
    // put back and verified before the error is returned. A restart that does
    // not bring the unit back keeps the pending record, so `recover` retries it
    // instead of leaving the owner without the service they had.
    if let Err(error) = verify_quiesced(entry) {
        if stopped {
            if let Err(restart) = restore_service_state(&entry.service, active, enabled) {
                return Err(anyhow::anyhow!(
                    "{error:#}; legacy service {} was not restored: {restart:#}",
                    entry.service
                ));
            }
        }
        abort_pending(&txn_dir);
        return Err(error);
    }

    let outcome = (|| -> Result<()> {
        fs::create_dir_all(&snapshot)?;
        let mut files = Vec::new();
        for file in set.files.iter().chain(set.external_files.iter()) {
            let host = checked_host(paths, &file.path)?;
            let backup = snapshot_file(&host, &snapshot, &file.path)?;
            let got = sha256_file(&backup)?;
            if got != file.sha256 {
                bail!(
                    "the adoption snapshot of {} does not match the catalog hash",
                    file.path
                );
            }
            verify_declared_xattrs(&host, Some(&backup), &file.path, &file.xattrs)?;
            files.push(FileRecord {
                destination: file.path.clone(),
                sha256: got,
                operation: "adopt".into(),
                prior_sha256: Some(file.sha256.clone()),
                backup: Some(backup.to_string_lossy().to_string()),
            });
        }
        for path in &set.owner_data {
            let host = paths.host(path)?;
            if host.exists() {
                snapshot_owner(&host, &snapshot, path)?;
            }
        }
        let receipt = Installed {
            id: entry.package.clone(),
            version: if entry.version.is_empty() {
                set.set_id.clone()
            } else {
                entry.version.clone()
            },
            display_name: if entry.display_name.is_empty() {
                entry.package.clone()
            } else {
                entry.display_name.clone()
            },
            manifest_sha256: String::new(),
            provenance: "legacy-adopted".into(),
            trust: crate::state::TRUST_MANAGER.into(),
            protected: false,
            removable: true,
            requires_reboot: false,
            installed_at: now_epoch(),
            files,
            operations: Vec::new(),
            services: Vec::new(),
            service_specs: Vec::new(),
            data: set.owner_data.clone(),
            micom: Vec::new(),
            lineage: entry.lineage.clone(),
            class: "app".into(),
            scope: "system".into(),
            provides: Vec::new(),
            requires: Vec::new(),
            conflicts: Vec::new(),
            replaces: Vec::new(),
            ui_tiles: Vec::new(),
            ui_contributions: Vec::new(),
            legacy_id: entry.legacy_id.clone(),
            adoption_backup: Some(snapshot.to_string_lossy().to_string()),
            replaced_receipts: Vec::new(),
            replaced_service_states: Vec::new(),
            owner_links: owner_links.clone(),
            legacy_service: if entry.service.is_empty() {
                None
            } else {
                Some(entry.service.clone())
            },
            legacy_service_active: active,
            legacy_service_enabled: enabled,
            migration: None,
            // An adopted legacy inventory has no source pin: it was not
            // installed from a repository by this manager.
            source: None,
        };
        crate::util::fsync_tree(&snapshot)?;
        // The snapshot's own directory entries are new; without their parents
        // a power loss can leave the tree unreachable behind the receipt.
        fsync_dir(snapshot.parent().unwrap_or(&snapshot))?;
        fsync_dir(&paths.backups())?;
        // The receipt write is the adoption commit point.
        crate::failpoint::crash_at("adopt-save");
        receipt.save(paths)?;
        crate::failpoint::crash_at("adopt-saved");
        let _ = atomic_write(&txn_dir.join("complete"), b"complete\n", 0o644, 0, 0, None);
        crate::guard::clear_pending(&txn_dir);
        Ok(())
    })();
    match outcome {
        Ok(()) => Ok(result(
            "adopted",
            true,
            Some(snapshot.to_string_lossy().to_string()),
            false,
            stopped,
        )),
        Err(error) => {
            let _ = fs::remove_dir_all(&snapshot);
            prune_empty_package_backups(&snapshot);
            if stopped {
                // A restart that does not bring the unit back leaves the owner
                // without the service they had. Keep the pending record so
                // `Engine::recover` retries it, and report both failures.
                if let Err(restart) = restore_service_state(&entry.service, active, enabled) {
                    return Err(anyhow::anyhow!(
                        "{error:#}; legacy service {} was not restored: {restart:#}",
                        entry.service
                    ));
                }
            }
            abort_pending(&txn_dir);
            Err(error)
        }
    }
}

/// Drop a pending record for an adoption this process finished without
/// adopting anything: the marker, the ownership record and the transaction
/// directory. The adoption never happened, so nothing is left for `recover`.
fn abort_pending(txn_dir: &Path) {
    crate::guard::clear_pending(txn_dir);
    let _ = fs::remove_dir_all(txn_dir);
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
/// else restores the captured service state and removes the partial snapshot.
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
    // delete at the backups root or another package's restore point. The
    // guarded construction also refuses a `.`/`..` package or transaction
    // component before any comparison happens.
    let expected = paths
        .backup_txn_dir(&record.package, &txn)
        .with_context(|| format!("pending adoption {txn}"))?;
    let snapshot = PathBuf::from(&record.snapshot);
    if snapshot != expected {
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
        restore_service_state(&record.service, record.active, record.enabled)?;
    }
    atomic_write(&dir.join("rolled-back"), b"rolled-back\n", 0o644, 0, 0, None)?;
    crate::guard::clear_pending(dir);
    Ok(format!("{txn}: adoption rolled back"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::sha256_bytes;

    /// `SCOURGE_SYSTEMCTL` and `SCOURGE_NO_SYSTEMD` are process-wide, so the
    /// lock is shared with every other module whose tests touch service
    /// handling, and the guard restores both seams when the test ends.
    fn env_lock() -> crate::test_env::Env {
        crate::test_env::Env::lock()
    }

    /// Scratch root that removes itself. A leaked adoption fixture leaves
    /// thousands of directories behind on a tmpfs with a shared inode budget.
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
            "scourge-adopt-{prefix}-{}-{}-{}",
            std::process::id(),
            now_epoch(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        TempRoot { path }
    }

    fn park(paths: &Paths) {
        fs::write(
            crate::vehicle::vehicle_path(paths),
            r#"{"gear":"P","known":true,"age_ms":0}"#,
        )
        .unwrap();
    }

    fn write_file(root: &Path, path: &str, data: &[u8], mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        let host = root.join(path.trim_start_matches('/'));
        fs::create_dir_all(host.parent().unwrap()).unwrap();
        fs::write(&host, data).unwrap();
        fs::set_permissions(&host, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn entry(root: &Path, path: &str) -> serde_json::Value {
        use std::os::unix::fs::PermissionsExt;
        let host = root.join(path.trim_start_matches('/'));
        let data = fs::read(&host).unwrap();
        serde_json::json!({
            "path": path,
            "sha256": sha256_bytes(&data),
            "size": data.len(),
            "mode": fs::metadata(&host).unwrap().permissions().mode() & 0o7777,
        })
    }

    fn set_json(_root: &Path, set_id: &str, files: Vec<serde_json::Value>) -> serde_json::Value {
        serde_json::json!({
            "set_id": set_id,
            "set_source": format!("legacy-installer:{}", "a".repeat(64)),
            "capture_status": "captured",
            "files": files,
            "external_files": [],
            "owner_links": [],
            "owner_data": ["/rw_data/legacy"],
            "accounts": []
        })
    }

    fn package_json(set: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "legacy_id": "legacy",
            "package": "legacy-app",
            "lineage": "scourge.legacy-app",
            "display_name": "Legacy",
            "inventory_path": "/rw_data/legacy",
            "service": "",
            "service_probe": serde_json::Value::Null,
            "sets": [set],
            "host_variants": [],
            "restore_source": "/rw_data/legacy/backup/latest",
            "migration": {},
            "provides": []
        })
    }

    fn catalog_json(package: serde_json::Value) -> serde_json::Value {
        serde_json::json!({"schema": 2, "packages": [package]})
    }

    fn write_catalog(paths: &Paths, value: &serde_json::Value) {
        fs::write(
            paths.legacy_catalog_path(),
            serde_json::to_vec_pretty(value).unwrap(),
        )
        .unwrap();
    }

    fn base_root(prefix: &str) -> (TempRoot, Paths) {
        let root = unique(prefix);
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        (root, paths)
    }

    fn parse_catalog(value: &serde_json::Value) -> Result<LegacyCatalog> {
        LegacyCatalog::parse(&serde_json::to_vec(value).unwrap())
    }

    #[test]
    fn catalog_ids_are_one_component_and_never_dotdot() {
        let (root, _paths) = base_root("ids");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let set = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        // `.` and `..` would make the adoption snapshot and its removal escape
        // the state root (`backups/..` is the root itself), so the parser
        // rejects them before any path is built.
        for (field, bad) in [
            ("package", "."),
            ("package", ".."),
            ("legacy_id", "."),
            ("legacy_id", ".."),
            ("package", "a..b"),
            ("legacy_id", "a..b"),
            ("legacy_id", "-x"),
            ("package", "x/../y"),
            ("package", "x."),
            ("package", "x/y"),
        ] {
            let mut package = package_json(set.clone());
            package[field] = serde_json::json!(bad);
            let error = parse_catalog(&catalog_json(package)).unwrap_err();
            assert!(
                format!("{error:#}").contains("invalid"),
                "{field} {bad:?}: {error:#}"
            );
        }
        // The shapes a real catalog uses still parse: a dotted legacy id and a
        // plain alphanumeric package id.
        for (field, good) in [
            ("legacy_id", "battery.legacy"),
            ("package", "battery.legacy"),
            ("legacy_id", "wifi1b"),
            ("package", "wifi1b"),
        ] {
            let mut package = package_json(set.clone());
            package[field] = serde_json::json!(good);
            parse_catalog(&catalog_json(package))
                .unwrap_or_else(|error| panic!("{field} {good:?}: {error:#}"));
        }
        // A repeated package entry is a duplicate id and a duplicate
        // (legacy_id, package) pair, and neither is accepted.
        let mut twice = catalog_json(package_json(set));
        let only = twice["packages"][0].clone();
        twice["packages"] = serde_json::json!([only.clone(), only]);
        let error = parse_catalog(&twice).unwrap_err();
        assert!(
            format!("{error:#}").contains("declared more than once"),
            "{error:#}"
        );
    }

    #[test]
    fn a_crafted_receipt_id_cannot_remove_outside_backups() {
        let _env = env_lock();
        let (root, paths) = base_root("crafted-id");
        let marker = paths.root.join("keep.txt");
        fs::write(&marker, b"keep").unwrap();
        // `id_is_safe` is the receipt filename rule and still accepts `..`;
        // the guarded backup path is what keeps a delete inside `backups/`.
        assert!(Paths::id_is_safe(".."));
        assert!(paths.backup_dir("..").is_err());
        assert!(paths.backup_dir(".").is_err());
        assert!(paths.backup_dir("a/b").is_err());
        assert!(paths.backup_txn_dir("..", "adopt-legacy-1").is_err());
        assert!(paths.backup_txn_dir("legacy-app", "..").is_err());

        let receipt = serde_json::json!({"id": "..", "version": "1.0.0", "removable": true});
        fs::write(
            paths.installed().join("...json"),
            serde_json::to_vec_pretty(&receipt).unwrap(),
        )
        .unwrap();
        let _ = crate::transaction::Engine::for_test(&paths).remove("..");
        assert!(
            paths.root.is_dir(),
            "the state root survives a crafted receipt id"
        );
        assert_eq!(fs::read(&marker).unwrap(), b"keep");
        assert!(!root.join("rw_data").join("keep.txt").exists());
    }

    #[test]
    fn schema2_exact_set_verifies_and_reports_the_dry_run() {
        let _env = env_lock();
        let (root, paths) = base_root("ok");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root, "/rw_data/legacy/config/keep", b"owner", 0o644);
        let set = set_json(&root, "s2-b16a", vec![entry(&root, "/rw_data/legacy/bin")]);
        write_catalog(&paths, &catalog_json(package_json(set)));

        let dry = adopt(&paths, "legacy", false).unwrap();
        assert_eq!(dry.status, "verified");
        assert!(dry.verified);
        assert_eq!(dry.set_id, "s2-b16a");
        // `bin` (6 bytes) is counted as a set file and again inside the
        // owner-data snapshot plus `config/keep` (5 bytes); inodes are one for
        // the file and four for the owner tree (`legacy`, `bin`, `config`,
        // `keep`).
        assert_eq!(dry.snapshot_bytes, 17, "{dry:?}");
        assert_eq!(dry.snapshot_inodes, 5, "{dry:?}");
        assert_eq!(dry.snapshot, None);
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
        assert!(!paths.backups().join("legacy-app").exists());

        park(&paths);
        let adopted = adopt(&paths, "legacy", true).unwrap();
        assert_eq!(adopted.status, "adopted");
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        assert_eq!(receipt.provenance, "legacy-adopted");
        assert_eq!(receipt.version, "s2-b16a");
        assert_eq!(receipt.owner_links, Vec::new());
        assert!(receipt.files[0].backup.as_deref().unwrap().contains("adopt-legacy"));
        assert_eq!(fs::read(root.join("rw_data/legacy/bin")).unwrap(), b"legacy");

        crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap();
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
        assert_eq!(fs::read(root.join("rw_data/legacy/bin")).unwrap(), b"legacy");
        assert_eq!(
            fs::read(root.join("rw_data/legacy/config/keep")).unwrap(),
            b"owner"
        );
    }

    #[test]
    fn schema1_and_unknown_schemas_are_rejected() {
        let err = LegacyCatalog::parse(br#"{"schema": 1, "packages": []}"#).unwrap_err();
        assert!(format!("{err:#}").contains("schema 2 is required"), "{err:#}");
        let err = LegacyCatalog::parse(br#"{"schema": 3, "packages": []}"#).unwrap_err();
        assert!(
            format!("{err:#}").contains("unsupported legacy catalog schema 3"),
            "{err:#}"
        );
    }

    #[test]
    fn schema2_missing_fields_and_unknown_fields_are_rejected() {
        let (root, _paths) = base_root("fields");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let mut set = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        set.as_object_mut().unwrap().remove("owner_links");
        let err = parse_catalog(&catalog_json(package_json(set))).unwrap_err();
        assert!(format!("{err:#}").contains("owner_links"), "{err:#}");

        let mut file = entry(&root, "/rw_data/legacy/bin");
        file.as_object_mut()
            .unwrap()
            .insert("any_of".into(), serde_json::json!(["deadbeef"]));
        let set = set_json(&root, "s2", vec![file]);
        let err = parse_catalog(&catalog_json(package_json(set))).unwrap_err();
        assert!(format!("{err:#}").contains("any_of"), "{err:#}");

        // `service_probe` is a required key whose value may be null: the
        // schema, this parser and docs/25 all say so, so an absent key is a
        // stop rather than an implicit "null".
        let mut package = package_json(set_json(
            &root,
            "s2",
            vec![entry(&root, "/rw_data/legacy/bin")],
        ));
        package.as_object_mut().unwrap().remove("service_probe");
        let err = parse_catalog(&catalog_json(package)).unwrap_err();
        assert!(format!("{err:#}").contains("service_probe"), "{err:#}");
    }

    #[test]
    fn duplicate_set_ids_and_duplicate_paths_are_rejected() {
        let (root, _paths) = base_root("dupes");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let first = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        let second = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        let mut package = package_json(first);
        let first_set = package["sets"][0].clone();
        package
            .as_object_mut()
            .unwrap()
            .insert("sets".into(), serde_json::json!([first_set, second]));
        let err = parse_catalog(&catalog_json(package)).unwrap_err();
        assert!(
            format!("{err:#}").contains("declares set s2 more than once"),
            "{err:#}"
        );

        let duplicate = set_json(
            &root,
            "s2",
            vec![
                entry(&root, "/rw_data/legacy/bin"),
                entry(&root, "/rw_data/legacy/bin"),
            ],
        );
        let err = parse_catalog(&catalog_json(package_json(duplicate))).unwrap_err();
        assert!(
            format!("{err:#}").contains("declares /rw_data/legacy/bin more than once"),
            "{err:#}"
        );
    }

    #[test]
    fn missing_wrong_hash_wrong_size_and_wrong_mode_stop_without_writes() {
        let _env = env_lock();
        let cases: [(&str, fn(&Path)); 4] = [
            ("missing", |root| {
                fs::remove_file(root.join("rw_data/legacy/bin")).unwrap()
            }),
            ("hash", |root| {
                fs::write(root.join("rw_data/legacy/bin"), b"changed").unwrap()
            }),
            ("size", |root| {
                fs::write(root.join("rw_data/legacy/bin"), b"legacy-plus").unwrap()
            }),
            ("mode", |root| {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(
                    root.join("rw_data/legacy/bin"),
                    fs::Permissions::from_mode(0o600),
                )
                .unwrap()
            }),
        ];
        for (name, mutate) in cases {
            let (root, paths) = base_root(&format!("set-{name}"));
            write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
            let set = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
            write_catalog(&paths, &catalog_json(package_json(set)));
            mutate(&root);
            park(&paths);
            let err = adopt(&paths, "legacy", true).unwrap_err();
            let text = format!("{err:#}");
            assert!(
                text.contains("no complete captured set matches"),
                "{name}: {text}"
            );
            assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
            assert!(!paths.backups().join("legacy-app").exists());
        }
    }

    #[test]
    fn files_from_two_sets_and_two_matching_sets_are_rejected() {
        let _env = env_lock();
        let (root, paths) = base_root("mixed");
        write_file(&root, "/rw_data/legacy/one", b"one", 0o755);
        write_file(&root, "/rw_data/legacy/two", b"two", 0o755);
        let set_a = set_json(&root, "s2-a", vec![entry(&root, "/rw_data/legacy/one")]);
        let set_b = set_json(&root, "s2-b", vec![entry(&root, "/rw_data/legacy/two")]);
        let mut package = package_json(set_a);
        let first_set = package["sets"][0].clone();
        package
            .as_object_mut()
            .unwrap()
            .insert("sets".into(), serde_json::json!([first_set, set_b]));
        write_catalog(&paths, &catalog_json(package.clone()));

        // A set with an empty file list is not a complete captured set.
        let mut empty = package.clone();
        let mut first = empty["sets"][0].clone();
        first["files"] = serde_json::json!([]);
        empty
            .as_object_mut()
            .unwrap()
            .insert("sets".into(), serde_json::json!([first]));
        let err = parse_catalog(&catalog_json(empty)).unwrap_err();
        assert!(format!("{err:#}").contains("no managed files"), "{err:#}");

        // Mixed inventory: one file from A and one from B, neither set complete.
        write_file(&root, "/rw_data/legacy/one", b"one", 0o755);
        write_file(&root, "/rw_data/legacy/two", b"two", 0o755);
        let mut mixed = package.clone();
        let mut a = mixed["sets"][0].clone();
        a["files"] = serde_json::json!([
            entry(&root, "/rw_data/legacy/one"),
            {"path": "/rw_data/legacy/three", "sha256": "b".repeat(64), "size": 4, "mode": 493}
        ]);
        let mut b = mixed["sets"][1].clone();
        b["files"] = serde_json::json!([
            entry(&root, "/rw_data/legacy/two"),
            {"path": "/rw_data/legacy/four", "sha256": "c".repeat(64), "size": 4, "mode": 493}
        ]);
        mixed
            .as_object_mut()
            .unwrap()
            .insert("sets".into(), serde_json::json!([a, b]));
        write_catalog(&paths, &catalog_json(mixed));
        let err = adopt(&paths, "legacy", true).unwrap_err();
        assert!(
            format!("{err:#}").contains("partially matches sets s2-a, s2-b"),
            "{err:#}"
        );
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());

        // Two complete sets that both match exactly are ambiguous.
        let mut ambiguous = package_json(set_json(
            &root,
            "s2-a",
            vec![entry(&root, "/rw_data/legacy/one")],
        ));
        let twin = set_json(&root, "s2-b", vec![entry(&root, "/rw_data/legacy/one")]);
        let first_set = ambiguous["sets"][0].clone();
        ambiguous
            .as_object_mut()
            .unwrap()
            .insert("sets".into(), serde_json::json!([first_set, twin]));
        write_catalog(&paths, &catalog_json(ambiguous));
        let err = adopt(&paths, "legacy", true).unwrap_err();
        assert!(
            format!("{err:#}").contains("ambiguous legacy inventory"),
            "{err:#}"
        );
    }

    #[test]
    fn external_files_are_exact_and_trees_are_not_scanned() {
        let _env = env_lock();
        let (root, paths) = base_root("external");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root, "/rw_data/legacy/config/keep", b"owner", 0o644);
        write_file(&root, "/etc/systemd/system/legacy.service", b"unit", 0o644);
        write_file(&root, "/app/qml/HomeScreen/Extra.qml", b"host", 0o644);
        let mut set = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        set["external_files"] =
            serde_json::json!([entry(&root, "/etc/systemd/system/legacy.service")]);
        write_catalog(&paths, &catalog_json(package_json(set)));

        park(&paths);
        let adopted = adopt(&paths, "legacy", true).unwrap();
        assert_eq!(
            adopted.external_files,
            vec!["/etc/systemd/system/legacy.service"]
        );
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        assert!(receipt
            .files
            .iter()
            .any(|file| file.destination == "/etc/systemd/system/legacy.service"));
        // The host /app QML tree is not adopted and not touched.
        assert_eq!(
            fs::read(root.join("app/qml/HomeScreen/Extra.qml")).unwrap(),
            b"host"
        );
        assert!(!receipt
            .files
            .iter()
            .any(|file| file.destination.starts_with("/app/")));

        // An undeclared inventory file fails.
        let (root2, paths2) = base_root("undeclared");
        write_file(&root2, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root2, "/rw_data/legacy/extra", b"extra", 0o644);
        let mut set2 = set_json(&root2, "s2", vec![entry(&root2, "/rw_data/legacy/bin")]);
        set2["owner_data"] = serde_json::json!([]);
        write_catalog(&paths2, &catalog_json(package_json(set2)));
        park(&paths2);
        let err = adopt(&paths2, "legacy", true).unwrap_err();
        assert!(format!("{err:#}").contains("unknown file"), "{err:#}");

        // An external path outside the allowlist is rejected at parse time.
        let mut bad = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        bad["external_files"] = serde_json::json!([{
            "path": "/srv/legacy.service",
            "sha256": "d".repeat(64),
            "size": 4,
            "mode": 420
        }]);
        let err = parse_catalog(&catalog_json(package_json(bad))).unwrap_err();
        assert!(format!("{err:#}").contains("allowlist"), "{err:#}");

        // A managed file outside the inventory belongs in external_files.
        let outside = set_json(
            &root,
            "s2",
            vec![entry(&root, "/etc/systemd/system/legacy.service")],
        );
        let err = parse_catalog(&catalog_json(package_json(outside))).unwrap_err();
        assert!(
            format!("{err:#}").contains("declare it in `external_files`"),
            "{err:#}"
        );

        // Host QML under /app is A2 migration, never A1 adoption.
        let mut qml = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        qml["external_files"] =
            serde_json::json!([entry(&root, "/app/qml/HomeScreen/Extra.qml")]);
        let err = parse_catalog(&catalog_json(package_json(qml))).unwrap_err();
        assert!(format!("{err:#}").contains("A2"), "{err:#}");
    }

    #[test]
    fn external_files_are_part_of_the_complete_set_match() {
        let _env = env_lock();
        let (root, paths) = base_root("external-match");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root, "/etc/systemd/system/one.service", b"one", 0o644);
        write_file(&root, "/etc/systemd/system/two.service", b"two", 0o644);
        let mut one = set_json(&root, "s2-one", vec![entry(&root, "/rw_data/legacy/bin")]);
        one["external_files"] =
            serde_json::json!([entry(&root, "/etc/systemd/system/one.service")]);
        let mut two = set_json(&root, "s2-two", vec![entry(&root, "/rw_data/legacy/bin")]);
        two["external_files"] =
            serde_json::json!([entry(&root, "/etc/systemd/system/two.service")]);
        let mut package = package_json(one);
        let first_set = package["sets"][0].clone();
        package
            .as_object_mut()
            .unwrap()
            .insert("sets".into(), serde_json::json!([first_set, two]));
        write_catalog(&paths, &catalog_json(package));

        // Same managed file, different external unit: with only `one.service`
        // present exactly one set matches, and both present is ambiguous.
        fs::remove_file(root.join("etc/systemd/system/two.service")).unwrap();
        let dry = adopt(&paths, "legacy", false).unwrap();
        assert_eq!(dry.set_id, "s2-one");

        // Remove the external unit and no complete set is left.
        fs::remove_file(root.join("etc/systemd/system/one.service")).unwrap();
        let err = adopt(&paths, "legacy", false).unwrap_err();
        assert!(
            format!("{err:#}").contains("partially matches sets s2-one, s2-two"),
            "{err:#}"
        );
    }

    // B1: /app is A2 `migrate`; an A1 inventory is always a directory under
    // /rw_data.
    #[test]
    fn app_host_qml_is_never_an_a1_inventory() {
        let _env = env_lock();
        let (root, paths) = base_root("app-inventory");
        write_file(&root, "/app/share/legacy/daemon", b"host", 0o755);
        let mut package = package_json(set_json(
            &root,
            "s2",
            vec![entry(&root, "/app/share/legacy/daemon")],
        ));
        package["inventory_path"] = serde_json::json!("/app/share/legacy");
        let err = parse_catalog(&catalog_json(package.clone())).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("/app"), "{text}");
        assert!(text.contains("A2"), "{text}");

        // Written straight to disk the same catalog still fails before writes.
        write_catalog(&paths, &catalog_json(package));
        park(&paths);
        let err = adopt(&paths, "legacy", true).unwrap_err();
        assert!(format!("{err:#}").contains("/app"), "{err:#}");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
        assert!(!paths.backups().join("legacy-app").exists());
        assert_eq!(
            fs::read(root.join("app/share/legacy/daemon")).unwrap(),
            b"host"
        );

        // No other tree is an inventory, and /rw_data itself is not one either.
        for (inventory, needle) in [
            ("/etc/legacy", "under /rw_data"),
            ("/usr/share/legacy", "under /rw_data"),
            ("/var/legacy", "under /rw_data"),
            ("/home/car/legacy", "under /rw_data"),
            ("/opt/legacy", "under /rw_data"),
            ("/rw_data/", "empty path component"),
            ("/rw_data//legacy", "empty path component"),
            ("/rw_data/legacy/", "empty path component"),
            ("/rw_data", "allowlist"),
        ] {
            let mut package = package_json(set_json(
                &root,
                "s2",
                vec![entry(&root, "/app/share/legacy/daemon")],
            ));
            package["inventory_path"] = serde_json::json!(inventory);
            let err = parse_catalog(&catalog_json(package)).unwrap_err();
            assert!(
                format!("{err:#}").contains(needle),
                "{inventory}: {err:#}"
            );
        }

        // /app is rejected on the other fields too, with an /rw_data inventory.
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root, "/app/legacy/daemon", b"host", 0o755);
        let base = || set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        let mut qml_file = base();
        qml_file["files"] = serde_json::json!([
            entry(&root, "/rw_data/legacy/bin"),
            entry(&root, "/app/legacy/daemon")
        ]);
        let mut qml_owner = base();
        qml_owner["owner_data"] = serde_json::json!(["/app/legacy"]);
        let mut qml_link = base();
        qml_link["owner_links"] = serde_json::json!([{
            "path": "/app/legacy/latest",
            "target": "daemon",
            "kind": "symlink"
        }]);
        let mut qml_source = package_json(base());
        qml_source["restore_source"] = serde_json::json!("/app/legacy/daemon");
        let mut qml_variant = package_json(base());
        qml_variant["host_variants"] = serde_json::json!([{
            "patched_sha256": "a".repeat(64),
            "restore_sha256": "b".repeat(64),
            "restore_source": "/app/legacy/daemon",
            "size": 4,
            "mode": 420
        }]);
        for (what, package) in [
            ("managed file", package_json(qml_file)),
            ("owner data", package_json(qml_owner)),
            ("owner link", package_json(qml_link)),
            ("restore_source", qml_source),
            ("host variant", qml_variant),
        ] {
            let err = parse_catalog(&catalog_json(package)).unwrap_err();
            let text = format!("{err:#}");
            assert!(text.contains("/app"), "{what}: {text}");
            assert!(text.contains("A2"), "{what}: {text}");
        }
    }

    // B1: the only external path A1 adoption takes is the package's own systemd
    // unit; the generic managed allowlist is not an adoption surface.
    #[test]
    fn external_units_are_exact_systemd_paths() {
        let _env = env_lock();
        let (root, _paths) = base_root("external-units");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root, "/etc/systemd/system/legacy.service", b"unit", 0o644);
        let mut ok = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        ok["external_files"] =
            serde_json::json!([entry(&root, "/etc/systemd/system/legacy.service")]);
        assert!(parse_catalog(&catalog_json(package_json(ok))).is_ok());

        for bad in [
            "/etc/systemd/system/nested/legacy.service",
            "/etc/legacy.service",
            "/usr/bin/legacy_daemon",
            "/var/lib/legacy/state",
            "/home/car/legacy",
            "/opt/legacy/bin",
        ] {
            let mut package = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
            package["external_files"] = serde_json::json!([{
                "path": bad,
                "sha256": "d".repeat(64),
                "size": 4,
                "mode": 420
            }]);
            let err = parse_catalog(&catalog_json(package_json(package))).unwrap_err();
            let text = format!("{err:#}");
            assert!(
                text.contains("exact /etc/systemd/system unit path"),
                "{bad}: {text}"
            );
        }
    }

    // B3: external files are outside the inventory walk, so a second set's unit
    // has to be checked explicitly.
    #[test]
    fn another_sets_external_file_is_a_mixed_inventory() {
        let _env = env_lock();
        let (root, paths) = base_root("mixed-external");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root, "/etc/systemd/system/legacy.service", b"unit", 0o644);
        write_file(&root, "/etc/systemd/system/other.service", b"other", 0o644);
        let mut package = package_json(set_json(
            &root,
            "s2-a",
            vec![entry(&root, "/rw_data/legacy/bin")],
        ));
        package["sets"][0]["external_files"] =
            serde_json::json!([entry(&root, "/etc/systemd/system/legacy.service")]);
        let other = serde_json::json!({
            "set_id": "s2-b",
            "set_source": format!("owner-asset:{}", "b".repeat(64)),
            "capture_status": "captured",
            "files": [{
                "path": "/rw_data/legacy/other",
                "sha256": "b".repeat(64),
                "size": 4,
                "mode": 493
            }],
            "external_files": [entry(&root, "/etc/systemd/system/other.service")],
            "owner_links": [],
            "owner_data": ["/rw_data/legacy"],
            "accounts": []
        });
        let first = package["sets"][0].clone();
        package["sets"] = serde_json::json!([first, other]);
        write_catalog(&paths, &catalog_json(package));
        park(&paths);
        let err = adopt(&paths, "legacy", true).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("another set's external files"), "{text}");
        assert!(text.contains("/etc/systemd/system/other.service"), "{text}");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
        assert!(!paths.backups().join("legacy-app").exists());
    }

    // H1: owner links are paths like any other; duplicates and file/link
    // collisions are ambiguous.
    #[test]
    fn duplicate_owner_links_are_rejected() {
        let _env = env_lock();
        let (root, _paths) = base_root("link-duplicate");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let link = serde_json::json!({
            "path": "/rw_data/legacy/backup/latest",
            "target": "2026-01",
            "kind": "symlink"
        });
        let mut set = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        set["owner_links"] = serde_json::json!([link.clone(), link]);
        let err = parse_catalog(&catalog_json(package_json(set))).unwrap_err();
        assert!(format!("{err:#}").contains("more than once"), "{err:#}");

        let mut overlap = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        overlap["owner_links"] = serde_json::json!([{
            "path": "/rw_data/legacy/bin",
            "target": "bin",
            "kind": "symlink"
        }]);
        let err = parse_catalog(&catalog_json(package_json(overlap))).unwrap_err();
        assert!(
            format!("{err:#}").contains("both a file and an owner link"),
            "{err:#}"
        );
    }

    // H2: a failed quiesce after the stop has to put the unit back.
    #[test]
    fn a_failed_quiesce_restarts_the_stopped_service() {
        let _env = env_lock();
        let (root, paths) = base_root("quiesce-restart");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let script = systemctl_script(&root, true, false, &[]);
        std::env::set_var("SCOURGE_SYSTEMCTL", &script);
        std::env::remove_var("SCOURGE_NO_SYSTEMD");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut package = package_json(set_json(
            &root,
            "s2",
            vec![entry(&root, "/rw_data/legacy/bin")],
        ));
        package["service"] = serde_json::json!("battery-daemon.service");
        package["service_probe"] = serde_json::json!({"port": port});
        write_catalog(&paths, &catalog_json(package));
        park(&paths);

        let err = adopt(&paths, "legacy", true).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("still accepts connections"), "{text}");
        let state = root.join("tools/state");
        assert!(
            state.join("active.battery-daemon.service").exists(),
            "the stopped unit was not restarted: {text}"
        );
        let log = fs::read_to_string(root.join("tools/systemctl.log")).unwrap_or_default();
        assert!(log.contains("stop battery-daemon.service"), "{log}");
        assert!(log.contains("start battery-daemon.service"), "{log}");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
        assert!(!paths.backups().join("legacy-app").exists());
        drop(listener);
        std::env::remove_var("SCOURGE_SYSTEMCTL");
    }

    // A restart that does not bring the unit back must keep the pending record:
    // the owner's service is down, so `recover` has to retry the restore.
    #[test]
    fn failed_legacy_service_restart_keeps_the_pending_record() {
        use std::os::unix::fs::PermissionsExt;
        let _env = env_lock();
        let (root, paths) = base_root("restart-fail");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let mut package = package_json(set_json(
            &root,
            "s2",
            vec![entry(&root, "/rw_data/legacy/bin")],
        ));
        package["service"] = serde_json::json!("legacy-daemon.service");
        write_catalog(&paths, &catalog_json(package));

        let active = root.join("legacy-active");
        let no_start = root.join("no-start");
        let script = root.join("restart-failing-systemctl");
        fs::write(&active, b"active\n").unwrap();
        fs::write(&no_start, b"fail\n").unwrap();
        fs::write(
            &script,
            format!(
                "#!/bin/sh\ncase \"$1\" in\n  is-active) [ -f \"{}\" ] && exit 0 || exit 1 ;;\n  is-enabled) exit 0 ;;\n  stop) rm -f \"{}\"; exit 0 ;;\n  start) [ -f \"{}\" ] && exit 1; touch \"{}\"; exit 0 ;;\n  *) exit 0 ;;\nesac\n",
                active.display(),
                active.display(),
                no_start.display(),
                active.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("SCOURGE_SYSTEMCTL", &script);
        std::env::remove_var("SCOURGE_NO_SYSTEMD");

        // Block the snapshot directory so adoption fails after the service was
        // stopped, which is the failure that must keep the record.
        fs::write(paths.backups().join("legacy-app"), b"not a directory").unwrap();
        park(&paths);
        let err = adopt(&paths, "legacy", true).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("was not restored"), "{text}");
        assert!(text.contains("systemctl start"), "{text}");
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
        assert!(
            out.iter().any(|line| line.contains("rolled back")),
            "{out:?}"
        );
        assert!(
            active.is_file(),
            "recovery did not restart the legacy service"
        );
        assert!(crate::transaction::pending_transaction(&paths)
            .unwrap()
            .is_none());
        std::env::remove_var("SCOURGE_SYSTEMCTL");
    }

    #[test]
    fn owner_links_round_trip_and_escape_rules() {
        let _env = env_lock();
        let (root, paths) = base_root("links");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root, "/rw_data/legacy/backup/2026-01", b"backup", 0o644);
        std::os::unix::fs::symlink("2026-01", root.join("rw_data/legacy/backup/latest")).unwrap();
        let mut set = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        set["owner_links"] = serde_json::json!([{
            "path": "/rw_data/legacy/backup/latest",
            "target": "2026-01",
            "kind": "symlink"
        }]);
        write_catalog(&paths, &catalog_json(package_json(set)));

        let dry = adopt(&paths, "legacy", false).unwrap();
        assert_eq!(dry.owner_links, vec!["/rw_data/legacy/backup/latest"]);
        park(&paths);
        adopt(&paths, "legacy", true).unwrap();
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        assert_eq!(
            receipt.owner_links,
            vec![OwnerLinkRecord {
                path: "/rw_data/legacy/backup/latest".into(),
                target: "2026-01".into()
            }]
        );
        assert!(!receipt
            .files
            .iter()
            .any(|file| file.destination.ends_with("latest")));

        fs::remove_file(root.join("rw_data/legacy/backup/latest")).unwrap();
        crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap();
        let restored = root.join("rw_data/legacy/backup/latest");
        assert!(fs::symlink_metadata(&restored)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_link(&restored).unwrap(), Path::new("2026-01"));

        // Absolute targets and '.'/'..' components are rejected at parse time.
        let bad_targets = [
            ("/etc/passwd", "absolute"),
            ("../../etc/passwd", "'..'"),
            (".", "'.'"),
            ("2026-01/../2026-02", "'..'"),
        ];
        for (target, needle) in bad_targets {
            let link = serde_json::json!({
                "path": "/rw_data/legacy/backup/latest",
                "target": target,
                "kind": "symlink"
            });
            let mut set = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
            set["owner_links"] = serde_json::json!([link]);
            let err = parse_catalog(&catalog_json(package_json(set))).unwrap_err();
            let text = format!("{err:#}");
            assert!(text.contains(needle), "{target}: {text}");
        }

        // A regular file in place of the declared link is a stop.
        let (root2, paths2) = base_root("link-regular");
        write_file(&root2, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root2, "/rw_data/legacy/backup/latest", b"not-a-link", 0o644);
        let mut set2 = set_json(&root2, "s2", vec![entry(&root2, "/rw_data/legacy/bin")]);
        set2["owner_links"] = serde_json::json!([{
            "path": "/rw_data/legacy/backup/latest",
            "target": "2026-01",
            "kind": "symlink"
        }]);
        write_catalog(&paths2, &catalog_json(package_json(set2)));
        park(&paths2);
        let err = adopt(&paths2, "legacy", true).unwrap_err();
        assert!(format!("{err:#}").contains("not a symlink"), "{err:#}");
    }

    #[test]
    fn nested_managed_files_do_not_need_owner_data_for_their_directories() {
        let _env = env_lock();
        let (root, paths) = base_root("nested");
        write_file(&root, "/rw_data/legacy/sub/bin", b"legacy", 0o755);
        write_file(&root, "/rw_data/legacy/keep", b"owner", 0o644);
        let mut set = set_json(
            &root,
            "s2",
            vec![entry(&root, "/rw_data/legacy/sub/bin")],
        );
        set["owner_data"] = serde_json::json!(["/rw_data/legacy/keep"]);
        write_catalog(&paths, &catalog_json(package_json(set)));
        park(&paths);
        adopt(&paths, "legacy", true).unwrap();
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        assert_eq!(receipt.files.len(), 1);
        assert_eq!(
            receipt.files[0].destination,
            "/rw_data/legacy/sub/bin"
        );
        assert!(Path::new(receipt.files[0].backup.as_deref().unwrap()).is_file());
    }

    #[test]
    fn an_undeclared_inventory_symlink_is_a_stop() {
        let _env = env_lock();
        let (root, paths) = base_root("link-undeclared");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root, "/rw_data/legacy/config/keep", b"owner", 0o644);
        std::os::unix::fs::symlink("bin", root.join("rw_data/legacy/latest")).unwrap();
        let mut set = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        set["owner_data"] = serde_json::json!(["/rw_data/legacy/config"]);
        write_catalog(&paths, &catalog_json(package_json(set)));
        park(&paths);
        let err = adopt(&paths, "legacy", true).unwrap_err();
        assert!(format!("{err:#}").contains("unknown symlink"), "{err:#}");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
    }

    // Every symlink in the inventory has to be a declared owner link, including
    // under owner_data: there is no tolerated link.
    #[test]
    fn undeclared_symlinks_are_rejected_even_under_owner_data() {
        let _env = env_lock();
        let (root, paths) = base_root("link-owner");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root, "/rw_data/legacy/config/keep", b"owner", 0o644);
        std::os::unix::fs::symlink("/etc", root.join("rw_data/legacy/config/escape")).unwrap();
        let mut set = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        set["owner_data"] = serde_json::json!(["/rw_data/legacy/config"]);
        write_catalog(&paths, &catalog_json(package_json(set)));
        park(&paths);
        let err = adopt(&paths, "legacy", true).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("unknown symlink"), "{text}");
        assert!(text.contains("declared in owner_links"), "{text}");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
        assert!(!paths.backups().join("legacy-app").exists());

        // A managed file whose parent component is that link fails the parent
        // walk even though the bytes are readable through the link.
        let (root2, paths2) = base_root("link-owner-child");
        write_file(&root2, "/etc/passwd", b"root:x", 0o644);
        write_file(&root2, "/rw_data/legacy/bin", b"legacy", 0o755);
        std::os::unix::fs::symlink("/etc", root2.join("rw_data/legacy/escape")).unwrap();
        let set = set_json(
            &root2,
            "s2",
            vec![
                entry(&root2, "/rw_data/legacy/bin"),
                entry(&root2, "/rw_data/legacy/escape/passwd"),
            ],
        );
        write_catalog(&paths2, &catalog_json(package_json(set)));
        park(&paths2);
        let err = adopt(&paths2, "legacy", true).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("is a symlink"), "{text}");
        assert!(text.contains("never follows"), "{text}");
        assert!(Installed::load(&paths2, "legacy-app").unwrap().is_none());

        // An external unit behind a symlinked parent is a stop too.
        let (root3, paths3) = base_root("link-external-parent");
        write_file(&root3, "/etc-real/systemd/system/legacy.service", b"unit", 0o644);
        std::os::unix::fs::symlink("etc-real", root3.join("etc")).unwrap();
        write_file(&root3, "/rw_data/legacy/bin", b"legacy", 0o755);
        let mut set = set_json(&root3, "s2", vec![entry(&root3, "/rw_data/legacy/bin")]);
        set["external_files"] = serde_json::json!([{
            "path": "/etc/systemd/system/legacy.service",
            "sha256": sha256_bytes(b"unit"),
            "size": 4,
            "mode": 420
        }]);
        write_catalog(&paths3, &catalog_json(package_json(set)));
        park(&paths3);
        let err = adopt(&paths3, "legacy", true).unwrap_err();
        assert!(format!("{err:#}").contains("parent /etc"), "{err:#}");
        assert!(Installed::load(&paths3, "legacy-app").unwrap().is_none());

        // A declared owner link under a symlinked parent is a stop: only the
        // final component may be the link itself.
        let (root4, paths4) = base_root("link-owner-parent");
        write_file(&root4, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root4, "/rw_data/legacy/real-backup/2026-01", b"backup", 0o644);
        std::os::unix::fs::symlink("real-backup", root4.join("rw_data/legacy/backup")).unwrap();
        std::os::unix::fs::symlink("2026-01", root4.join("rw_data/legacy/real-backup/latest"))
            .unwrap();
        let mut set = set_json(&root4, "s2", vec![entry(&root4, "/rw_data/legacy/bin")]);
        set["owner_links"] = serde_json::json!([{
            "path": "/rw_data/legacy/backup/latest",
            "target": "2026-01",
            "kind": "symlink"
        }]);
        write_catalog(&paths4, &catalog_json(package_json(set)));
        park(&paths4);
        let err = adopt(&paths4, "legacy", true).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("parent"), "{text}");
        assert!(text.contains("is a symlink"), "{text}");
        assert!(Installed::load(&paths4, "legacy-app").unwrap().is_none());
    }

    /// Write the fake systemctl so the named subcommands fail. The `state`
    /// markers are untouched, so a test can change the failure mode (or repair
    /// it) without disturbing the unit state.
    fn write_systemctl_script(root: &Path, failing: &[&str]) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let tools = root.join("tools");
        fs::create_dir_all(&tools).unwrap();
        let state = tools.join("state");
        fs::create_dir_all(&state).unwrap();
        let script = tools.join("systemctl");
        let log = tools.join("systemctl.log");
        let fail: String = failing
            .iter()
            .map(|cmd| format!("  {cmd}) exit 1 ;;\n"))
            .collect();
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nlog={log}\nstate={state}\nunit=\nfor arg in \"$@\"; do unit=$arg; done\ncmd=$1\necho \"$@\" >> \"$log\"\ncase \"$cmd\" in\n{fail}  is-active) [ -f \"$state/active.$unit\" ] && exit 0 || exit 1 ;;\n  is-enabled) [ -f \"$state/enabled.$unit\" ] && exit 0 || exit 1 ;;\n  stop) rm -f \"$state/active.$unit\"; exit 0 ;;\n  start|restart) : > \"$state/active.$unit\"; exit 0 ;;\n  enable) : > \"$state/enabled.$unit\"; exit 0 ;;\n  disable) rm -f \"$state/enabled.$unit\"; exit 0 ;;\nesac\nexit 1\n",
                log = log.display(),
                state = state.display(),
                fail = fail
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    fn systemctl_script(root: &Path, active: bool, enabled: bool, failing: &[&str]) -> PathBuf {
        let script = write_systemctl_script(root, failing);
        let state = root.join("tools/state");
        if active {
            fs::write(state.join("active.battery-daemon.service"), b"1").unwrap();
        }
        if enabled {
            fs::write(state.join("enabled.battery-daemon.service"), b"1").unwrap();
        }
        script
    }

    fn service_catalog(root: &Path) -> serde_json::Value {
        let mut package = package_json(set_json(
            root,
            "s2",
            vec![entry(root, "/rw_data/legacy/bin")],
        ));
        package["service"] = serde_json::json!("battery-daemon.service");
        package
    }

    /// A receipt's unit name is data, not authority: removal must refuse a
    /// reserved manager unit before probing or changing it.
    #[test]
    fn restore_service_state_refuses_a_reserved_manager_unit() {
        let _env = env_lock();
        let (root, _paths) = base_root("reserved-restore");
        let script = systemctl_script(&root, false, false, &[]);
        std::env::set_var("SCOURGE_SYSTEMCTL", &script);
        std::env::remove_var("SCOURGE_NO_SYSTEMD");
        let err = restore_service_state("scourged.service", true, Some(true)).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("reserved"), "{text}");
        assert!(
            !root.join("tools/systemctl.log").exists(),
            "a reserved unit must never be probed"
        );
        std::env::remove_var("SCOURGE_SYSTEMCTL");
    }

    #[test]
    fn service_state_is_captured_and_the_unit_is_quiesced() {
        let _env = env_lock();
        let (root, paths) = base_root("service");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let script = systemctl_script(&root, true, true, &[]);
        std::env::set_var("SCOURGE_SYSTEMCTL", &script);
        std::env::remove_var("SCOURGE_NO_SYSTEMD");
        write_catalog(&paths, &catalog_json(service_catalog(&root)));

        let dry = adopt(&paths, "legacy", false).unwrap();
        assert!(dry.service_active);
        assert!(dry.service_enabled);
        assert!(!dry.service_stopped);
        park(&paths);
        let adopted = adopt(&paths, "legacy", true).unwrap();
        assert!(adopted.service_stopped);
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        assert!(receipt.legacy_service_active);
        assert_eq!(receipt.legacy_service_enabled, Some(true));
        assert!(!root.join("tools/state/active.battery-daemon.service").exists());

        crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap();
        assert!(root.join("tools/state/active.battery-daemon.service").exists());
        let log = fs::read_to_string(root.join("tools/systemctl.log")).unwrap_or_default();
        assert!(log.contains("start battery-daemon.service"), "{log}");
        std::env::remove_var("SCOURGE_SYSTEMCTL");

        // Inactive/disabled is captured as false and neither stopped nor started.
        let (root2, paths2) = base_root("service-inactive");
        write_file(&root2, "/rw_data/legacy/bin", b"legacy", 0o755);
        let script2 = systemctl_script(&root2, false, false, &[]);
        std::env::set_var("SCOURGE_SYSTEMCTL", &script2);
        write_catalog(&paths2, &catalog_json(service_catalog(&root2)));
        let dry = adopt(&paths2, "legacy", false).unwrap();
        assert!(!dry.service_active);
        assert!(!dry.service_enabled);
        park(&paths2);
        let adopted = adopt(&paths2, "legacy", true).unwrap();
        assert!(!adopted.service_stopped);
        crate::transaction::Engine::for_test(&paths2)
            .remove("legacy-app")
            .unwrap();
        let log = fs::read_to_string(root2.join("tools/systemctl.log")).unwrap_or_default();
        // The service handling logs `try-restart scourge-micomd.service` too, so
        // the assertion names the legacy unit rather than the verb.
        assert!(!log.contains("start battery-daemon.service"), "{log}");
        assert!(!log.contains("stop battery-daemon.service"), "{log}");
        std::env::remove_var("SCOURGE_SYSTEMCTL");
    }

    #[test]
    fn service_restore_stops_and_disables_a_previously_inactive_disabled_unit() {
        let _env = env_lock();
        let (root, paths) = base_root("service-restore-off");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let script = systemctl_script(&root, false, false, &[]);
        std::env::set_var("SCOURGE_SYSTEMCTL", &script);
        std::env::remove_var("SCOURGE_NO_SYSTEMD");
        write_catalog(&paths, &catalog_json(service_catalog(&root)));
        park(&paths);
        adopt(&paths, "legacy", true).unwrap();
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        assert!(!receipt.legacy_service_active);
        assert_eq!(receipt.legacy_service_enabled, Some(false));

        // The unit changes after adoption: it is now active and enabled.
        let state = script.parent().unwrap().join("state");
        let unit = "battery-daemon.service";
        fs::write(state.join(format!("active.{unit}")), b"1").unwrap();
        fs::write(state.join(format!("enabled.{unit}")), b"1").unwrap();
        fs::write(script.parent().unwrap().join("systemctl.log"), b"").unwrap();

        crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap();
        assert!(!state.join(format!("active.{unit}")).exists());
        assert!(!state.join(format!("enabled.{unit}")).exists());
        let log = fs::read_to_string(script.parent().unwrap().join("systemctl.log"))
            .unwrap_or_default();
        assert!(log.contains("stop battery-daemon.service"), "{log}");
        assert!(log.contains("disable battery-daemon.service"), "{log}");
        std::env::remove_var("SCOURGE_SYSTEMCTL");
    }

    #[test]
    fn service_restore_starts_and_enables_a_previously_active_enabled_unit() {
        let _env = env_lock();
        let (root, paths) = base_root("service-restore-on");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let script = systemctl_script(&root, true, true, &[]);
        std::env::set_var("SCOURGE_SYSTEMCTL", &script);
        std::env::remove_var("SCOURGE_NO_SYSTEMD");
        write_catalog(&paths, &catalog_json(service_catalog(&root)));
        park(&paths);
        adopt(&paths, "legacy", true).unwrap();
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        assert!(receipt.legacy_service_active);
        assert_eq!(receipt.legacy_service_enabled, Some(true));

        // Adoption stopped the active unit; the unit is now also disabled.
        let state = script.parent().unwrap().join("state");
        let unit = "battery-daemon.service";
        assert!(!state.join(format!("active.{unit}")).exists());
        fs::remove_file(state.join(format!("enabled.{unit}"))).unwrap();
        fs::write(script.parent().unwrap().join("systemctl.log"), b"").unwrap();

        crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap();
        assert!(state.join(format!("active.{unit}")).exists());
        assert!(state.join(format!("enabled.{unit}")).exists());
        let log = fs::read_to_string(script.parent().unwrap().join("systemctl.log"))
            .unwrap_or_default();
        assert!(log.contains("enable battery-daemon.service"), "{log}");
        assert!(log.contains("start battery-daemon.service"), "{log}");
        std::env::remove_var("SCOURGE_SYSTEMCTL");
    }

    // A removal that cannot put the captured service state back must stop and
    // keep the receipt: the retry needs the captured flags and the snapshot.
    #[test]
    fn remove_keeps_the_adopted_receipt_when_the_service_restore_fails() {
        let _env = env_lock();
        let (root, paths) = base_root("service-restore-keep");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root, "/rw_data/legacy/backup/2026-01", b"backup", 0o644);
        std::os::unix::fs::symlink("2026-01", root.join("rw_data/legacy/backup/latest")).unwrap();
        let mut set = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        set["owner_links"] = serde_json::json!([{
            "path": "/rw_data/legacy/backup/latest",
            "target": "2026-01",
            "kind": "symlink"
        }]);
        let mut package = package_json(set);
        package["service"] = serde_json::json!("battery-daemon.service");
        write_catalog(&paths, &catalog_json(package));
        let script = systemctl_script(&root, true, true, &[]);
        std::env::set_var("SCOURGE_SYSTEMCTL", &script);
        std::env::remove_var("SCOURGE_NO_SYSTEMD");
        park(&paths);
        adopt(&paths, "legacy", true).unwrap();
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        assert!(receipt.legacy_service_active);
        assert_eq!(receipt.legacy_service_enabled, Some(true));
        assert_eq!(receipt.owner_links.len(), 1);

        // Adoption stopped the unit and switched it off; the fake systemctl
        // now refuses to start it again.
        let state = root.join("tools/state");
        let unit = "battery-daemon.service";
        assert!(!state.join(format!("active.{unit}")).exists());
        fs::remove_file(state.join(format!("enabled.{unit}"))).unwrap();
        write_systemctl_script(&root, &["start"]);

        let error = crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .expect_err("an unrestored legacy service must fail the removal");
        assert!(
            format!("{error:#}").contains("legacy service battery-daemon.service was not restored"),
            "{error:#}"
        );
        let kept = Installed::load(&paths, "legacy-app")
            .unwrap()
            .expect("the adopted receipt must survive a failed service restore");
        assert_eq!(kept.legacy_id, receipt.legacy_id);
        assert!(kept.legacy_service_active);
        assert_eq!(kept.legacy_service_enabled, Some(true));
        assert_eq!(kept.adoption_backup, receipt.adoption_backup);
        assert_eq!(kept.owner_links, receipt.owner_links);
        assert!(Path::new(kept.adoption_backup.as_deref().unwrap()).is_dir());
        assert!(!state.join(format!("active.{unit}")).exists());
        assert!(fs::symlink_metadata(root.join("rw_data/legacy/backup/latest"))
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(root.join("rw_data/legacy/bin").is_file());

        // Repairing the unit lets the retry finish the removal.
        write_systemctl_script(&root, &[]);
        crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap();
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
        assert!(state.join(format!("active.{unit}")).exists());
        assert!(state.join(format!("enabled.{unit}")).exists());
        assert!(fs::symlink_metadata(root.join("rw_data/legacy/backup/latest"))
            .unwrap()
            .file_type()
            .is_symlink());
        std::env::remove_var("SCOURGE_SYSTEMCTL");
    }

    // A receipt written before adoption captured enablement (field absent) must
    // not turn "unknown" into an active disable on removal. The active state is
    // still restored; the boot-time state is left alone.
    #[test]
    fn an_old_receipt_without_enablement_does_not_disable_the_unit() {
        let _env = env_lock();
        let (root, paths) = base_root("service-old-receipt");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let script = systemctl_script(&root, true, true, &[]);
        std::env::set_var("SCOURGE_SYSTEMCTL", &script);
        std::env::remove_var("SCOURGE_NO_SYSTEMD");
        write_catalog(&paths, &catalog_json(service_catalog(&root)));
        park(&paths);
        adopt(&paths, "legacy", true).unwrap();

        let path = paths.installed_path("legacy-app").unwrap();
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .remove("legacy_service_enabled")
            .expect("the captured field is present before the rewrite");
        fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        let old = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        assert_eq!(old.legacy_service_enabled, None);
        assert!(old.legacy_service_active);

        // The unit is active and enabled again; only the active state was
        // captured as known.
        let state = root.join("tools/state");
        let unit = "battery-daemon.service";
        fs::write(state.join(format!("active.{unit}")), b"1").unwrap();
        fs::write(state.join(format!("enabled.{unit}")), b"1").unwrap();
        fs::write(root.join("tools/systemctl.log"), b"").unwrap();

        crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap();
        assert!(
            state.join(format!("active.{unit}")).exists(),
            "the captured active state is still restored"
        );
        assert!(
            state.join(format!("enabled.{unit}")).exists(),
            "an unknown boot-time state is never disabled"
        );
        let log = fs::read_to_string(root.join("tools/systemctl.log")).unwrap_or_default();
        assert!(!log.contains("disable battery-daemon.service"), "{log}");
        assert!(!log.contains("enable battery-daemon.service"), "{log}");
        std::env::remove_var("SCOURGE_SYSTEMCTL");
    }

    #[test]
    fn service_units_are_validated_and_must_match_the_adopted_unit() {
        let (root, _paths) = base_root("service-unit");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let set = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        for bad in [
            "--now",
            "../../evil.service",
            "x.service/../y",
            ".service",
            "battery-daemon",
            "battery daemon.service",
            "-x.service",
            "/etc/systemd/system/x.service",
        ] {
            let mut package = package_json(set.clone());
            package["service"] = serde_json::json!(bad);
            let error = parse_catalog(&catalog_json(package)).unwrap_err();
            assert!(
                format!("{error:#}").contains("systemd unit name"),
                "service {bad:?}: {error:#}"
            );
        }
        // Empty is "no legacy unit", not a malformed name, and a plain unit
        // name is accepted.
        for good in ["", "battery-daemon.service", "wifi1b-daemon.service"] {
            let mut package = package_json(set.clone());
            package["service"] = serde_json::json!(good);
            parse_catalog(&catalog_json(package))
                .unwrap_or_else(|error| panic!("service {good:?}: {error:#}"));
        }

        // The one external file A1 adopts is the package's own unit, so a
        // different unit name in the set is a stop.
        let mut mismatch = package_json(set.clone());
        mismatch["service"] = serde_json::json!("battery-daemon.service");
        mismatch["sets"][0]["external_files"] = serde_json::json!([{
            "path": "/etc/systemd/system/other.service",
            "sha256": "a".repeat(64),
            "size": 1,
            "mode": 420
        }]);
        let error = parse_catalog(&catalog_json(mismatch)).unwrap_err();
        assert!(
            format!("{error:#}").contains("but the package service is"),
            "{error:#}"
        );

        let mut matching = package_json(set);
        matching["service"] = serde_json::json!("battery-daemon.service");
        matching["sets"][0]["external_files"] = serde_json::json!([{
            "path": "/etc/systemd/system/battery-daemon.service",
            "sha256": "a".repeat(64),
            "size": 1,
            "mode": 420
        }]);
        parse_catalog(&catalog_json(matching)).unwrap();
    }

    #[test]
    fn restore_after_remove_requires_every_captured_backup() {
        let _env = env_lock();
        let (root, paths) = base_root("restore-backup");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_catalog(
            &paths,
            &catalog_json(package_json(set_json(
                &root,
                "s2",
                vec![entry(&root, "/rw_data/legacy/bin")],
            ))),
        );
        park(&paths);
        adopt(&paths, "legacy", true).unwrap();
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        let snapshot = receipt.adoption_backup.clone().unwrap();

        let mut missing = receipt.clone();
        missing.files[0].backup = None;
        let err = restore_after_remove(&paths, &missing).unwrap_err();
        assert!(
            format!("{err:#}").contains("adoption backup for /rw_data/legacy/bin is missing"),
            "{err:#}"
        );

        let mut outside = receipt.clone();
        outside.files[0].backup = Some("/etc/passwd".into());
        let err = restore_after_remove(&paths, &outside).unwrap_err();
        assert!(
            format!("{err:#}").contains("outside the snapshot"),
            "{err:#}"
        );

        let tampered = receipt.clone();
        fs::write(tampered.files[0].backup.as_deref().unwrap(), b"tampered").unwrap();
        let err = restore_after_remove(&paths, &tampered).unwrap_err();
        assert!(format!("{err:#}").contains("was modified"), "{err:#}");

        let gone = receipt.clone();
        fs::remove_file(gone.files[0].backup.as_deref().unwrap()).unwrap();
        let err = restore_after_remove(&paths, &gone).unwrap_err();
        assert!(
            format!("{err:#}").contains("adoption snapshot for /rw_data/legacy/bin is missing"),
            "{err:#}"
        );
        assert!(Path::new(&snapshot).is_dir());
    }

    // A post-commit restore that cannot put the captured link back must fail
    // closed. The owner replaces the link's parent with a symlink to a tree
    // outside the inventory, which is exactly how a naive recreation would
    // write outside it.
    #[test]
    fn owner_link_restore_refuses_a_symlinked_parent() {
        let _env = env_lock();
        let (root, paths) = base_root("link-parent");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_file(&root, "/rw_data/legacy/backup/2026-01", b"backup", 0o644);
        std::os::unix::fs::symlink("2026-01", root.join("rw_data/legacy/backup/latest")).unwrap();
        let mut set = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        set["owner_links"] = serde_json::json!([{
            "path": "/rw_data/legacy/backup/latest",
            "target": "2026-01",
            "kind": "symlink"
        }]);
        write_catalog(&paths, &catalog_json(package_json(set)));
        park(&paths);
        adopt(&paths, "legacy", true).unwrap();
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        assert_eq!(receipt.owner_links.len(), 1);

        let outside = root.join("outside");
        fs::create_dir_all(&outside).unwrap();
        let backup = root.join("rw_data/legacy/backup");
        fs::remove_file(backup.join("latest")).unwrap();
        fs::remove_dir_all(&backup).unwrap();
        std::os::unix::fs::symlink(&outside, &backup).unwrap();

        let error = crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .expect_err("recreating a link through a symlinked parent must fail closed");
        let text = format!("{error:#}");
        assert!(text.contains("is a symlink"), "{text}");
        assert!(
            Installed::load(&paths, "legacy-app").unwrap().is_some(),
            "the receipt survives a failed post-commit restore"
        );
        assert!(
            !outside.join("latest").exists(),
            "nothing was created outside the inventory"
        );
        assert!(fs::symlink_metadata(&backup).unwrap().file_type().is_symlink());
    }

    #[test]
    fn stop_failure_and_a_live_port_abort_before_any_write() {
        let _env = env_lock();
        let (root, paths) = base_root("stop-fail");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let script = systemctl_script(&root, true, false, &["stop"]);
        std::env::set_var("SCOURGE_SYSTEMCTL", &script);
        std::env::remove_var("SCOURGE_NO_SYSTEMD");
        write_catalog(&paths, &catalog_json(service_catalog(&root)));
        park(&paths);
        let err = adopt(&paths, "legacy", true).unwrap_err();
        assert!(format!("{err:#}").contains("systemctl stop"), "{err:#}");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
        assert!(!paths.backups().join("legacy-app").exists());
        std::env::remove_var("SCOURGE_SYSTEMCTL");

        // A declared port that still accepts connections blocks approval.
        let (root2, paths2) = base_root("port");
        write_file(&root2, "/rw_data/legacy/bin", b"legacy", 0o755);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut package = package_json(set_json(
            &root2,
            "s2",
            vec![entry(&root2, "/rw_data/legacy/bin")],
        ));
        package["service_probe"] = serde_json::json!({"port": port});
        write_catalog(&paths2, &catalog_json(package));
        park(&paths2);
        let err = adopt(&paths2, "legacy", true).unwrap_err();
        assert!(
            format!("{err:#}").contains("still accepts connections"),
            "{err:#}"
        );
        assert!(Installed::load(&paths2, "legacy-app").unwrap().is_none());
        drop(listener);
    }

    #[test]
    fn capacity_shortfalls_fail_closed_with_the_required_amount() {
        let limits = crate::gates::Limits {
            max_payload_file_bytes: 1024,
            max_total_backup_bytes: 1024,
            free_space_margin_bytes: 100,
        };
        let need = CapacityNeed {
            bytes: 500,
            inodes: 4,
        };
        check_capacity(need, &limits, 200, (800, 1024), "the adoption snapshot").unwrap();
        let err = check_capacity(need, &limits, 200, (700, 1024), "the adoption snapshot").unwrap_err();
        assert!(format!("{err:#}").contains("need 800 bytes"), "{err:#}");
        let err = check_capacity(need, &limits, 200, (800, 10), "the adoption snapshot").unwrap_err();
        assert!(format!("{err:#}").contains("need 20 inodes"), "{err:#}");
        let big = CapacityNeed {
            bytes: 2048,
            inodes: 1,
        };
        let err = check_capacity(big, &limits, 0, (1 << 30, 1 << 20), "the adoption snapshot").unwrap_err();
        assert!(
            format!("{err:#}").contains("max_total_backup_bytes"),
            "{err:#}"
        );

        // The real approval path preflights the measured snapshot.
        let _env = env_lock();
        let (root, paths) = base_root("capacity-real");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_catalog(
            &paths,
            &catalog_json(package_json(set_json(
                &root,
                "s2",
                vec![entry(&root, "/rw_data/legacy/bin")],
            ))),
        );
        let big = root.join("rw_data/legacy/big");
        let file = fs::File::create(&big).unwrap();
        file.set_len(33 * 1024 * 1024).unwrap();
        drop(file);
        park(&paths);
        let err = adopt(&paths, "legacy", true).unwrap_err();
        assert!(
            format!("{err:#}").contains("max_total_backup_bytes"),
            "{err:#}"
        );
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
    }

    #[test]
    fn smack_xattrs_round_trip_or_fail_closed() {
        let _env = env_lock();
        let (root, paths) = base_root("xattr");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let host = root.join("rw_data/legacy/bin");
        let label = "System::Shared";
        let supported =
            crate::util::write_xattr(&host, "security.SMACK64", label.as_bytes()).is_ok();
        let mut file = entry(&root, "/rw_data/legacy/bin");
        file["xattrs"] = serde_json::json!({"security.SMACK64": label});
        let mut set = set_json(&root, "s2", vec![file.clone()]);
        set["files"] = serde_json::json!([file]);
        write_catalog(&paths, &catalog_json(package_json(set)));

        if !supported {
            // Unprivileged or xattr-less filesystem: a declared label must
            // stop the adoption instead of being dropped.
            let err = adopt(&paths, "legacy", false).unwrap_err();
            assert!(format!("{err:#}").contains("declared xattr"), "{err:#}");
            park(&paths);
            let err = adopt(&paths, "legacy", true).unwrap_err();
            assert!(format!("{err:#}").contains("declared xattr"), "{err:#}");
            assert!(Installed::load(&paths, "legacy-app").unwrap().is_none());
            assert!(!paths.backups().join("legacy-app").exists());
            eprintln!("SKIP: security.SMACK64 is not writable here; fail-closed path verified");
            return;
        }

        park(&paths);
        adopt(&paths, "legacy", true).unwrap();
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        let snapshot = PathBuf::from(receipt.files[0].backup.as_deref().unwrap());
        assert_eq!(
            crate::util::read_xattr(&snapshot, "security.SMACK64").unwrap(),
            Some(label.as_bytes().to_vec())
        );
        crate::util::write_xattr(&host, "security.SMACK64", b"System::Local").unwrap();
        crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap();
        assert_eq!(
            crate::util::read_xattr(&host, "security.SMACK64").unwrap(),
            Some(label.as_bytes().to_vec())
        );
    }

    #[test]
    fn adoption_approval_requires_a_fresh_parked_state() {
        let _env = env_lock();
        let (root, paths) = base_root("park");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_catalog(
            &paths,
            &catalog_json(package_json(set_json(
                &root,
                "s2",
                vec![entry(&root, "/rw_data/legacy/bin")],
            ))),
        );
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
    fn adoption_snapshot_removal_fails_closed_when_it_is_missing_or_modified() {
        let _env = env_lock();
        let (root, paths) = base_root("snapshot");
        write_file(&root, "/rw_data/legacy/config/keep", b"owner", 0o644);
        let mut set = set_json(
            &root,
            "s2",
            vec![entry(&root, "/rw_data/legacy/config/keep")],
        );
        set["owner_data"] = serde_json::json!(["/rw_data/legacy/config"]);
        write_catalog(&paths, &catalog_json(package_json(set)));
        park(&paths);
        let result = adopt(&paths, "legacy", true).unwrap();
        fs::remove_dir_all(result.snapshot.unwrap()).unwrap();
        let err = crate::transaction::Engine::for_test(&paths)
            .remove("legacy-app")
            .unwrap_err();
        assert!(format!("{err:#}").contains("adoption snapshot"), "{err:#}");
        assert!(Installed::load(&paths, "legacy-app").unwrap().is_some());

        let (root2, paths2) = base_root("modified");
        write_file(&root2, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_catalog(
            &paths2,
            &catalog_json(package_json(set_json(
                &root2,
                "s2",
                vec![entry(&root2, "/rw_data/legacy/bin")],
            ))),
        );
        park(&paths2);
        adopt(&paths2, "legacy", true).unwrap();
        let receipt = Installed::load(&paths2, "legacy-app").unwrap().unwrap();
        fs::write(receipt.files[0].backup.as_deref().unwrap(), b"tampered").unwrap();
        let err = crate::transaction::Engine::for_test(&paths2)
            .remove("legacy-app")
            .unwrap_err();
        assert!(format!("{err:#}").contains("modified"), "{err:#}");
        assert!(Installed::load(&paths2, "legacy-app").unwrap().is_some());
    }

    #[test]
    fn a_symlinked_inventory_root_is_rejected() {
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
        write_catalog(
            &paths,
            &catalog_json(package_json(set_json(
                &root,
                "s2",
                vec![serde_json::json!({
                    "path": "/rw_data/legacy/bin",
                    "sha256": "e".repeat(64),
                    "size": 1,
                    "mode": 493
                })],
            ))),
        );
        let err = adopt(&paths, "legacy", false).unwrap_err();
        let text = format!("{err:#}");
        assert!(
            text.contains("symlink") || text.contains("not a real directory"),
            "{text}"
        );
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
    fn pending_adoption_without_receipt_rolls_back_and_cleans_the_snapshot() {
        let _env = env_lock();
        let root = unique("pending-rollback");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let snapshot = paths.backups().join("legacy-app/adopt-legacy-1");
        fs::create_dir_all(&snapshot).unwrap();
        fs::write(snapshot.join("partial"), b"partial").unwrap();
        let txn = pending_adoption(
            &paths,
            "adopt-legacy-1",
            &AdoptionPending {
                package: "legacy-app".into(),
                legacy_id: "legacy".into(),
                snapshot: snapshot.to_string_lossy().to_string(),
                service: String::new(),
                active: false,
                enabled: Some(false),
            },
        );

        let out = crate::transaction::Engine::for_test(&paths)
            .recover()
            .unwrap();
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
        let (root, paths) = base_root("pending-commit");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_catalog(
            &paths,
            &catalog_json(package_json(set_json(
                &root,
                "s2",
                vec![entry(&root, "/rw_data/legacy/bin")],
            ))),
        );
        park(&paths);
        let adopted = adopt(&paths, "legacy", true).unwrap();
        let snapshot = PathBuf::from(adopted.snapshot.unwrap());
        let txn_name = snapshot.file_name().unwrap().to_string_lossy().to_string();
        let txn = paths.transactions().join(&txn_name);
        fs::create_dir_all(&txn).unwrap();
        let _ = fs::remove_file(txn.join("complete"));
        let receipt = Installed::load(&paths, "legacy-app").unwrap().unwrap();
        fs::write(
            txn.join("adoption.json"),
            serde_json::to_vec_pretty(&AdoptionPending {
                package: receipt.id.clone(),
                legacy_id: receipt.legacy_id.clone(),
                snapshot: snapshot.to_string_lossy().to_string(),
                service: String::new(),
                active: false,
                enabled: Some(false),
            })
            .unwrap(),
        )
        .unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();

        let out = crate::transaction::Engine::for_test(&paths)
            .recover()
            .unwrap();
        assert_eq!(out.len(), 1);
        assert!(out[0].contains("committed"), "{out:?}");
        assert!(snapshot.is_dir());
        assert!(!txn.join("pending").exists());
        assert!(txn.join("complete").exists());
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
                enabled: Some(false),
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

    fn contract_fixture(name: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../contract/fixtures")
            .join(name);
        fs::read(&path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
    }

    fn fixture_value(name: &str) -> serde_json::Value {
        serde_json::from_slice(&contract_fixture(name))
            .unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    fn parse_manifest_value(value: &serde_json::Value) -> Result<crate::manifest::Manifest> {
        crate::manifest::Manifest::from_json(&serde_json::to_vec(value).unwrap())
    }

    fn parse_catalog_value(value: &serde_json::Value) -> Result<LegacyCatalog> {
        LegacyCatalog::parse(&serde_json::to_vec(value).unwrap())
    }

    // The shared contract fixtures are the same files the Python schema test
    // validates, and the mutated cases below are the same ones its pattern
    // matrices assert: a schema and a parser that drift apart on one of them
    // fails the gate.
    #[test]
    fn contract_fixtures_agree_with_the_parser() {
        for name in [
            "manifest-valid.json",
            "manifest-valid-contribution.json",
            "manifest-valid-tile.json",
        ] {
            let manifest = crate::manifest::Manifest::from_json(&contract_fixture(name))
                .unwrap_or_else(|error| panic!("{name}: {error:#}"));
            assert_eq!(manifest.id, "fixture");
        }
        let contribution = crate::manifest::Manifest::from_json(&contract_fixture(
            "manifest-valid-contribution.json",
        ))
        .unwrap();
        assert_eq!(contribution.ui.contributions.len(), 1);
        assert_eq!(
            contribution.ui.contributions[0].contributions[0].path,
            "scourge-packages/fixture/Page.qml"
        );
        assert_eq!(
            contribution.ui.contributions[0].contributions[0].imports[0].path,
            "scourge-packages/fixture/Import.qml"
        );
        let tile = crate::manifest::Manifest::from_json(&contract_fixture(
            "manifest-valid-tile.json",
        ))
        .unwrap();
        assert_eq!(tile.ui.tiles.len(), 1);
        assert_eq!(
            tile.ui.tiles[0].tile_qml,
            "scourge-packages/fixture/a..b.qml"
        );
        for name in [
            "manifest-invalid-contribution.json",
            "manifest-invalid-tile.json",
            "manifest-invalid-prior.json",
            "manifest-invalid-payload.json",
            "manifest-invalid-payload-dot.json",
            "manifest-invalid-destination-dot.json",
            "manifest-invalid-id.json",
            "manifest-invalid-lineage.json",
            "manifest-invalid-data.json",
        ] {
            assert!(
                crate::manifest::Manifest::from_json(&contract_fixture(name)).is_err(),
                "{name} must be rejected by the parser"
            );
        }
        for name in [
            "adoption-valid.json",
            "adoption-valid-owner-link.json",
            "adoption-valid-id-dotted.json",
            "adoption-valid-id-alnum.json",
            "adoption-valid-service-unit.json",
        ] {
            LegacyCatalog::parse(&contract_fixture(name))
                .unwrap_or_else(|error| panic!("{name}: {error:#}"));
        }
        // The accepted ids are the shapes a real catalog uses, and they are
        // also checked field by field below.
        let dotted = fixture_value("adoption-valid-id-dotted.json");
        assert_eq!(dotted["packages"][0]["legacy_id"], "battery.legacy");
        let alnum = fixture_value("adoption-valid-id-alnum.json");
        assert_eq!(alnum["packages"][0]["package"], "wifi1b");
        for name in [
            "adoption-invalid-inventory.json",
            "adoption-invalid-inventory-empty.json",
            "adoption-invalid-inventory-trailing.json",
            "adoption-invalid-external.json",
            "adoption-invalid-external-dot.json",
            "adoption-invalid-external-dotdot.json",
            "adoption-invalid-account-srv.json",
            "adoption-invalid-account-media.json",
            "adoption-invalid-owner-link.json",
            "adoption-invalid-owner-link-trailing.json",
            "adoption-invalid-id-dot.json",
            "adoption-invalid-id-dotdot.json",
            "adoption-invalid-id-dotdot-substring.json",
            "adoption-invalid-id-leading-dash.json",
            "adoption-invalid-id-separator.json",
            "adoption-invalid-service-unit.json",
        ] {
            assert!(
                LegacyCatalog::parse(&contract_fixture(name)).is_err(),
                "{name} must be rejected by the parser"
            );
        }

        // Isolation check: the invalid fixtures must fail on the rule they
        // exist for, so a fixture cannot pass by tripping an unrelated gate.
        for (name, needle) in [
            ("manifest-invalid-payload.json", "payload path"),
            ("manifest-invalid-payload-dot.json", "payload path"),
            ("manifest-invalid-tile.json", "payload path"),
            (
                "adoption-invalid-inventory-empty.json",
                "empty path component",
            ),
            (
                "adoption-invalid-inventory-trailing.json",
                "empty path component",
            ),
            ("adoption-invalid-id-dot.json", "invalid package id"),
            ("adoption-invalid-id-dotdot.json", "invalid legacy id"),
            ("adoption-invalid-id-dotdot-substring.json", "invalid package id"),
            ("adoption-invalid-id-leading-dash.json", "invalid legacy id"),
            ("adoption-invalid-id-separator.json", "invalid package id"),
            ("adoption-invalid-service-unit.json", "not a systemd unit name"),
        ] {
            let error = if name.starts_with("manifest") {
                crate::manifest::Manifest::from_json(&contract_fixture(name)).unwrap_err()
            } else {
                LegacyCatalog::parse(&contract_fixture(name)).unwrap_err()
            };
            let text = format!("{error:#}");
            assert!(text.contains(needle), "{name} failed for {text}");
        }

        let manifest = fixture_value("manifest-valid.json");
        // id
        for bad in [".fixture", "a..b", "-fixture"] {
            let mut value = manifest.clone();
            value["id"] = serde_json::json!(bad);
            assert!(parse_manifest_value(&value).is_err(), "id {bad} must fail");
        }
        for good in ["battery", "a.b"] {
            let mut value = manifest.clone();
            value["id"] = serde_json::json!(good);
            assert!(parse_manifest_value(&value).is_ok(), "id {good} must parse");
        }
        // lineage
        for bad in ["", "-x", "a..b"] {
            let mut value = manifest.clone();
            value["lineage"] = serde_json::json!(bad);
            assert!(
                parse_manifest_value(&value).is_err(),
                "lineage {bad:?} must fail"
            );
        }
        for good in ["scourge.battery", "scourge.legacy.battery"] {
            let mut value = manifest.clone();
            value["lineage"] = serde_json::json!(good);
            assert!(
                parse_manifest_value(&value).is_ok(),
                "lineage {good} must parse"
            );
        }
        // data path
        for (path, ok) in [("/etc/x", false), ("/rw_data/battery", true), ("/home/car/data", true)] {
            let mut value = manifest.clone();
            value["data"] = serde_json::json!([{"path": path, "purge_on_remove": false}]);
            assert_eq!(
                parse_manifest_value(&value).is_ok(),
                ok,
                "data path {path} parsed as {ok}"
            );
        }
        // payload path. Both sides of the payload cross reference move
        // together so the payload rule, not a dangling reference, is what
        // rejects the document; the Python matrix asserts the same values.
        for bad in ["bin/./daemon", "bin//daemon", "bin/"] {
            let mut value = manifest.clone();
            value["payload"][0]["path"] = serde_json::json!(bad);
            for file in value["files"].as_array_mut().unwrap() {
                file["payload"] = serde_json::json!(bad);
            }
            assert!(
                parse_manifest_value(&value).is_err(),
                "payload {bad:?} must fail"
            );
        }
        // destination
        let mut value = manifest.clone();
        value["files"][0]["destination"] =
            serde_json::json!("/rw_data/fixture/./bin/daemon");
        assert!(
            parse_manifest_value(&value).is_err(),
            "a '.' destination must fail"
        );
        // prior hashes: 64 hex digits in either case, as schema 1 always allowed
        let mut value = manifest.clone();
        value["files"][0]["prior"] =
            serde_json::json!({"kind": "sha256", "value": "A".repeat(64)});
        assert!(
            parse_manifest_value(&value).is_ok(),
            "uppercase prior hex must parse"
        );
        let mut value = manifest.clone();
        value["files"][0]["prior"] =
            serde_json::json!({"kind": "sha256", "value": "g".repeat(64)});
        assert!(
            parse_manifest_value(&value).is_err(),
            "a non-hex prior must fail"
        );

        let catalog = fixture_value("adoption-valid.json");
        // owner-link targets
        for bad in ["a/.", "a/./b", "foo/bar/", "foo//bar"] {
            let mut value = catalog.clone();
            value["packages"][0]["sets"][0]["owner_links"][0]["target"] =
                serde_json::json!(bad);
            assert!(
                parse_catalog_value(&value).is_err(),
                "owner target {bad:?} must fail"
            );
        }
        for good in ["foo/bar", "2026-01"] {
            let mut value = catalog.clone();
            value["packages"][0]["sets"][0]["owner_links"][0]["target"] =
                serde_json::json!(good);
            assert!(
                parse_catalog_value(&value).is_ok(),
                "owner target {good:?} must parse"
            );
        }
        // inventory path. The declared file moves under the malformed root as
        // well, so the raw-component rule is what rejects it and not an
        // inventory/file mismatch; the Python matrix asserts the same values.
        for (bad, file) in [
            ("/rw_data//legacy", "/rw_data//legacy/bin"),
            ("/rw_data/legacy/", "/rw_data/legacy/bin/"),
        ] {
            let mut value = catalog.clone();
            value["packages"][0]["inventory_path"] = serde_json::json!(bad);
            value["packages"][0]["sets"][0]["files"][0]["path"] = serde_json::json!(file);
            assert!(
                parse_catalog_value(&value).is_err(),
                "inventory {bad:?} must fail"
            );
        }
        // catalog ids: one path component, no '..', no trailing '.'/'-'. The
        // Python matrix asserts the same values against the schema pattern, so
        // a schema and a parser that drift apart fail on one of them.
        for bad in [
            "", ".", "..", "a..b", "-x", "x/../y", "x.", "x-", "Battery",
            &"a".repeat(65).to_string(), ".hidden", "x/y",
        ] {
            for field in ["legacy_id", "package"] {
                let mut value = catalog.clone();
                value["packages"][0][field] = serde_json::json!(bad);
                assert!(
                    parse_catalog_value(&value).is_err(),
                    "{field} {bad:?} must fail"
                );
            }
        }
        for good in ["battery.legacy", "wifi1b", "battery", "a.b", "legacy-app"] {
            for field in ["legacy_id", "package"] {
                let mut value = catalog.clone();
                value["packages"][0][field] = serde_json::json!(good);
                assert!(
                    parse_catalog_value(&value).is_ok(),
                    "{field} {good:?} must parse"
                );
            }
        }
        // the declared legacy unit is a systemd unit name, and empty means
        // "no unit".
        for bad in [
            "--now",
            "../../evil.service",
            "x.service/../y",
            ".service",
            "battery-daemon",
            "battery daemon.service",
            "-x.service",
            "/etc/systemd/system/x.service",
        ] {
            let mut value = catalog.clone();
            value["packages"][0]["service"] = serde_json::json!(bad);
            assert!(
                parse_catalog_value(&value).is_err(),
                "service {bad:?} must fail"
            );
        }
        // This fixture adopts `/etc/systemd/system/legacy.service`, so only
        // that name (or no unit) survives the external-unit cross-check; the
        // `battery-daemon.service` acceptance case lives in
        // `service_units_are_validated_and_must_match_the_adopted_unit`.
        for good in ["", "legacy.service"] {
            let mut value = catalog.clone();
            value["packages"][0]["service"] = serde_json::json!(good);
            assert!(
                parse_catalog_value(&value).is_ok(),
                "service {good:?} must parse"
            );
        }
        // external unit paths: exact /etc/systemd/system/<name>, where the
        // name is neither "." nor ".." but may contain dots.
        for bad in ["/etc/systemd/system/.", "/etc/systemd/system/..", "/usr/bin/legacy"] {
            let mut value = catalog.clone();
            value["packages"][0]["sets"][0]["external_files"][0]["path"] =
                serde_json::json!(bad);
            assert!(
                parse_catalog_value(&value).is_err(),
                "external path {bad:?} must fail"
            );
        }
        for good in [
            "/etc/systemd/system/legacy.service",
            "/etc/systemd/system/a..b.service",
        ] {
            let mut value = catalog.clone();
            value["packages"][0]["sets"][0]["external_files"][0]["path"] =
                serde_json::json!(good);
            assert!(
                parse_catalog_value(&value).is_ok(),
                "external path {good:?} must parse"
            );
        }
        // account paths use the managed allowlist, as every destination does.
        for bad in ["/srv/x", "/media/x"] {
            let mut value = catalog.clone();
            value["packages"][0]["sets"][0]["accounts"] = serde_json::json!([
                {"path": bad, "line": "x"}
            ]);
            assert!(
                parse_catalog_value(&value).is_err(),
                "account path {bad:?} must fail"
            );
        }
        for good in ["/etc/passwd", "/rw_data/legacy/shadow"] {
            let mut value = catalog.clone();
            value["packages"][0]["sets"][0]["accounts"] = serde_json::json!([
                {"path": good, "line": "x"}
            ]);
            assert!(
                parse_catalog_value(&value).is_ok(),
                "account path {good:?} must parse"
            );
        }
        // A1 keeps every managed path under the /rw_data inventory and refuses
        // /app, so the schema and the parser agree on these fields too.
        for bad in [
            "/etc/legacy/bin",
            "/app/share/legacy/qml/Page.qml",
            "/usr/bin/legacy",
            "/srv/x",
            "/rw_data/legacy/./bin",
            "/rw_data/legacy/../bin",
            "/rw_data//legacy/bin",
            "/rw_data/legacy/bin/",
        ] {
            let mut value = catalog.clone();
            value["packages"][0]["sets"][0]["files"][0]["path"] = serde_json::json!(bad);
            assert!(
                parse_catalog_value(&value).is_err(),
                "managed file {bad:?} must fail"
            );
            let mut value = catalog.clone();
            value["packages"][0]["sets"][0]["owner_data"][0] = serde_json::json!(bad);
            assert!(
                parse_catalog_value(&value).is_err(),
                "owner data {bad:?} must fail"
            );
            let mut value = catalog.clone();
            value["packages"][0]["sets"][0]["owner_links"][0]["path"] = serde_json::json!(bad);
            assert!(
                parse_catalog_value(&value).is_err(),
                "owner link {bad:?} must fail"
            );
        }
        // A restore source lives under the inventory or on /media.
        for bad in ["/etc/legacy", "/app/share/legacy", "/srv/x", "/media/../x", "/media/./x"] {
            let mut value = catalog.clone();
            value["packages"][0]["restore_source"] = serde_json::json!(bad);
            assert!(
                parse_catalog_value(&value).is_err(),
                "restore source {bad:?} must fail"
            );
            let mut value = catalog.clone();
            value["packages"][0]["host_variants"] = serde_json::json!([{
                "patched_sha256": "1".repeat(64),
                "restore_sha256": "2".repeat(64),
                "restore_source": bad,
                "size": 1,
                "mode": 420
            }]);
            assert!(
                parse_catalog_value(&value).is_err(),
                "host variant restore source {bad:?} must fail"
            );
        }
        for good in [
            "/rw_data/legacy/backup/latest",
            "/media",
            "/media/legacy-backup",
        ] {
            let mut value = catalog.clone();
            value["packages"][0]["restore_source"] = serde_json::json!(good);
            assert!(
                parse_catalog_value(&value).is_ok(),
                "restore source {good:?} must parse"
            );
            let mut value = catalog.clone();
            value["packages"][0]["host_variants"] = serde_json::json!([{
                "patched_sha256": "1".repeat(64),
                "restore_sha256": "2".repeat(64),
                "restore_source": good,
                "size": 1,
                "mode": 420
            }]);
            assert!(
                parse_catalog_value(&value).is_ok(),
                "host variant restore source {good:?} must parse"
            );
        }
        // A relative tile path runs the payload rule, so a '..' substring in a
        // file name is legal while a raw '.'/'..' component is not.
        let tile_value = fixture_value("manifest-valid-tile.json");
        for (tile_path, ok) in [
            ("scourge-packages/fixture/a..b.qml", true),
            ("scourge-packages/fixture/Page.qml", true),
            ("scourge-packages/fixture/../x.qml", false),
            ("scourge-packages/fixture/./x.qml", false),
            ("scourge-packages/fixture/", false),
        ] {
            let mut value = tile_value.clone();
            value["ui"]["tiles"][0]["tile_qml"] = serde_json::json!(tile_path);
            assert_eq!(
                parse_manifest_value(&value).is_ok(),
                ok,
                "tile path {tile_path} parsed as {ok}"
            );
        }
        // contribution paths reject any '..' substring, not just a '..'
        // component, so `a..b.qml` fails exactly as the schema pattern does.
        let contribution = fixture_value("manifest-valid-contribution.json");
        for bad in ["scourge-packages/fixture/a..b.qml", "scourge-packages/fixture/a...qml"] {
            let mut value = contribution.clone();
            value["ui"]["contributions"][0]["contributions"][0]["imports"][0]["path"] =
                serde_json::json!(bad);
            assert!(
                parse_manifest_value(&value).is_err(),
                "contribution import {bad:?} must fail"
            );
        }
        let mut value = contribution.clone();
        value["ui"]["contributions"][0]["contributions"][0]["imports"][0]["path"] =
            serde_json::json!("scourge-packages/fixture/Import.qml");
        assert!(
            parse_manifest_value(&value).is_ok(),
            "a valid contribution import must parse"
        );
    }

    fn set_catalog_service(paths: &Paths, service: &str) {
        let mut catalog: serde_json::Value =
            serde_json::from_slice(&fs::read(paths.legacy_catalog_path()).unwrap()).unwrap();
        catalog["packages"][0]["service"] = serde_json::json!(service);
        write_catalog(paths, &catalog);
    }

    #[test]
    fn a_catalog_naming_a_manager_unit_is_refused_before_any_probe() {
        let (root, paths) = base_root("reserved-service");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        write_catalog(
            &paths,
            &catalog_json(package_json(set_json(
                &root,
                "s2",
                vec![entry(&root, "/rw_data/legacy/bin")],
            ))),
        );
        park(&paths);
        // A fake `systemctl` records every call, so "before any probe" is
        // observable and the host's unit manager is never asked.
        let script = systemctl_script(&root, true, true, &[]);
        let _env = crate::test_env::Env::with_systemctl(&script);
        let log = root.join("tools/systemctl.log");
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
            assert!(!log.exists(), "{service}: the reserved unit was probed");
        }
        set_catalog_service(&paths, "legacy-daemon.service");
        let verified = adopt(&paths, "legacy", false).unwrap();
        assert_eq!(verified.status, "verified");
    }

    // The same reservation covers the set's own paths, and it fires before a
    // declared file is even verified.
    #[test]
    fn a_catalog_declaring_a_manager_unit_file_is_refused() {
        let (root, paths) = base_root("reserved-file");
        write_file(&root, "/rw_data/legacy/bin", b"legacy", 0o755);
        let mut set = set_json(&root, "s2", vec![entry(&root, "/rw_data/legacy/bin")]);
        set["external_files"] = serde_json::json!([{
            "path": "/etc/systemd/system/scourge-manager-ctl.service",
            "sha256": "a".repeat(64),
            "size": 1,
            "mode": 420
        }]);
        write_catalog(&paths, &catalog_json(package_json(set)));
        park(&paths);
        // The declared unit does not exist; the reservation is reported first.
        let err = adopt(&paths, "legacy", false).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("manager territory"), "{text}");
        assert!(text.contains("scourge-manager-ctl.service"), "{text}");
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
            enabled: Some(true),
        };
        let dir = pending_adoption(&paths, txn, &record);
        let err = recover_pending(&paths, &dir).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("reserved manager unit"), "{text}");
        assert!(Path::new(&record.snapshot).starts_with(paths.backups()));
    }
}
