// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Manager-derived `ui.contributions@1` registry.
//!
//! The registry is published from installed receipts only. Each descriptor is
//! split into one registry entry per control/page so the serialized document
//! is in the canonical `(order, package, id)` order the host contract checks.
//!
//! Ownership is derived here, never taken from the request or echoed from a
//! manifest: an entry's `owner` block is the receipt's package id and manifest
//! hash at the committed generation. Every generation also carries the
//! tombstones of entries that disappeared from the previous committed
//! generation, so a host can tell a withdrawn id from one it never saw. Two
//! generations are retained; after that the id is simply unknown again and a
//! host denies it.
//!
//! This is registration correctness, not authorization: every package daemon
//! runs as root on the unit, so no token or file mode here stops one package
//! from writing another package's state. See docs/26 §3.

use crate::manifest::ContributionDescriptor;
use crate::state::{Installed, Paths};
use crate::util::atomic_write;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use std::fs;

/// One supported contribution host and its exact capability ABI.
pub const HOSTS: &[(&str, &str)] = &[
    ("tweaks", "ui.host.tweaks@1"),
    ("network", "ui.host.network@1"),
];

/// Registry generations a tombstone is retained for. A descriptor retired at
/// generation `G` was last live at `G - 1`; its tombstone is part of
/// generations `G` and `G + 1` and expires at `G + 2`.
pub const TOMBSTONE_GENERATIONS: u64 = 2;

/// Owner of one committed registry entry, derived from the installed receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContributionOwner {
    /// Package id from the receipt — never the descriptor's own `package`.
    pub package: String,
    /// Manifest hash recorded by the receipt at install time.
    #[serde(default)]
    pub manifest_sha256: String,
    /// Committed registry generation the entry was published in.
    pub generation: u64,
}

/// A retired ownership of a `(host, id)`: the id either disappeared from the
/// committed generation, or it stayed live under a different package. The
/// `prior_package` is the key, so an id that moved owners is live for the new
/// package and tombstoned for the old one without the two sets overlapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tombstone {
    pub host: String,
    pub id: String,
    pub prior_package: String,
    pub prior_generation: u64,
    /// `removed` or `transferred`.
    pub reason: String,
}

/// One committed registry entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveEntry {
    pub host: String,
    pub id: String,
    pub owner: ContributionOwner,
}

/// What the committed generation says about one `(host, id)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Registration {
    Live(ContributionOwner),
    /// Known to have been withdrawn; the descriptor is gone.
    Tombstoned(Tombstone),
    /// Never registered, or the tombstone has expired.
    Unknown,
}

impl Registration {
    /// Stable reason code for a refused write, or `None` when the route may
    /// proceed to its own checks. A stale/future generation is refused
    /// separately by the caller.
    pub fn deny_code(&self) -> Option<&'static str> {
        match self {
            Registration::Live(_) => None,
            Registration::Tombstoned(_) => Some("revoked"),
            Registration::Unknown => Some("unregistered"),
        }
    }
}

/// Publish both host registry generations atomically from the installed
/// receipts. `state_revision` is the manager registry generation.
pub fn publish(paths: &Paths, revision: u64) -> Result<()> {
    publish_with(paths, revision, &PublishContext::default())
}

/// Which retired entries were transferred rather than removed. The transfer
/// transaction names itself so its tombstone reason is accurate; every other
/// disappearance is a removal.
#[derive(Debug, Clone, Default)]
pub struct PublishContext {
    transferred: Vec<(String, String)>,
}

impl PublishContext {
    pub fn transferred(host: &str, id: &str) -> PublishContext {
        PublishContext {
            transferred: vec![(host.to_string(), id.to_string())],
        }
    }

    fn is_transfer(&self, host: &str, id: &str) -> bool {
        self.transferred
            .iter()
            .any(|(h, i)| h == host && i == id)
    }
}

pub fn publish_with(paths: &Paths, revision: u64, context: &PublishContext) -> Result<()> {
    let installed = Installed::all(paths)?;
    let previous_live = previous_entries(paths)?;
    let previous_state = TombstoneState::load(paths)?;

    let mut documents = Vec::new();
    let mut live: BTreeMap<(String, String), String> = BTreeMap::new();
    for (host, abi) in HOSTS {
        let entries = collect(&installed, host, abi, revision)?;
        for entry in &entries {
            if live
                .insert((host.to_string(), entry.id.clone()), entry.package.clone())
                .is_some()
            {
                bail!("duplicate {host} contribution id {}", entry.id);
            }
        }
        documents.push((*host, entries));
    }

    // A tombstone retires one *ownership* of a `(host, id)`: the id either
    // disappeared, or it moved to another package. An id that stays live
    // under the same owner keeps its entry and no tombstone.
    let mut tombstones: Vec<Tombstone> = Vec::new();
    for ((host, id), (package, generation)) in &previous_live {
        if live.get(&(host.clone(), id.clone())) == Some(package) {
            continue;
        }
        tombstones.push(Tombstone {
            host: host.clone(),
            id: id.clone(),
            prior_package: package.clone(),
            prior_generation: *generation,
            reason: if context.is_transfer(host, id) {
                "transferred".to_string()
            } else {
                "removed".to_string()
            },
        });
    }
    for old in previous_state.tombstones {
        if live.get(&(old.host.clone(), old.id.clone())) == Some(&old.prior_package) {
            // The same package registered the id again: its own tombstone is
            // superseded.
            continue;
        }
        if tombstones
            .iter()
            .any(|t| t.host == old.host && t.id == old.id && t.prior_package == old.prior_package)
        {
            continue;
        }
        if old.prior_generation + TOMBSTONE_GENERATIONS < revision {
            continue;
        }
        tombstones.push(old);
    }
    tombstones.sort_by(|a, b| {
        (&a.host, &a.id, &a.prior_package).cmp(&(&b.host, &b.id, &b.prior_package))
    });
    let mut seen_tombstones: HashSet<(String, String, String)> = HashSet::new();
    for tombstone in &tombstones {
        if !seen_tombstones.insert((
            tombstone.host.clone(),
            tombstone.id.clone(),
            tombstone.prior_package.clone(),
        )) {
            bail!(
                "duplicate {} tombstone for {} of {}",
                tombstone.host,
                tombstone.id,
                tombstone.prior_package
            );
        }
        // The entry and tombstone sets stay disjoint: a live entry is never
        // tombstoned for its current owner.
        if live.get(&(tombstone.host.clone(), tombstone.id.clone()))
            == Some(&tombstone.prior_package)
        {
            bail!(
                "{} entry {} is both live and tombstoned for {}; refusing to publish",
                tombstone.host,
                tombstone.id,
                tombstone.prior_package
            );
        }
    }

    for (host, entries) in documents {
        let descriptors: Vec<serde_json::Value> =
            entries.iter().map(|entry| entry.value.clone()).collect();
        let host_tombstones: Vec<&Tombstone> =
            tombstones.iter().filter(|t| t.host == host).collect();
        let document = json!({
            "contract": "ui.contributions@1",
            "schema": 1,
            "host": host,
            "state_revision": revision.to_string(),
            "descriptors": descriptors,
            "tombstones": host_tombstones,
        });
        let bytes = serde_json::to_vec_pretty(&document)?;
        atomic_write(&paths.registry_path(host), &bytes, 0o644, 0, 0, None)
            .with_context(|| format!("cannot publish the {host} registry"))?;
    }

    let state = TombstoneState {
        schema: 1,
        generation: revision,
        tombstones,
    };
    atomic_write(
        &paths.registry_tombstones_path(),
        &serde_json::to_vec_pretty(&state)?,
        0o644,
        0,
        0,
        None,
    )
    .context("cannot persist registry tombstones")
}

/// One published registry entry, before serialization.
struct Entry {
    order: u32,
    package: String,
    id: String,
    value: serde_json::Value,
}

fn collect(
    installed: &[Installed],
    host: &str,
    abi: &str,
    revision: u64,
) -> Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for receipt in installed {
        for descriptor in &receipt.ui_contributions {
            if descriptor.host != host {
                continue;
            }
            if descriptor.host_abi != abi {
                bail!(
                    "installed package {} has a {} descriptor with ABI {}, expected {}",
                    receipt.id,
                    host,
                    descriptor.host_abi,
                    abi
                );
            }
            if descriptor.package != receipt.id {
                bail!(
                    "installed package {} owns a descriptor claiming package {}",
                    receipt.id,
                    descriptor.package
                );
            }
            let owner = owner_of(receipt, revision);
            for control in &descriptor.controls {
                if !seen.insert(control.id.clone()) {
                    bail!(
                        "duplicate {host} contribution id {} from installed package {}",
                        control.id,
                        receipt.id
                    );
                }
                let mut single = descriptor.clone();
                single.controls = vec![control.clone()];
                single.contributions = Vec::new();
                entries.push(Entry {
                    order: control.order,
                    package: descriptor.package.clone(),
                    id: control.id.clone(),
                    value: entry_value(&single, &owner)?,
                });
            }
            for page in &descriptor.contributions {
                if !seen.insert(page.id.clone()) {
                    bail!(
                        "duplicate {host} contribution id {} from installed package {}",
                        page.id,
                        receipt.id
                    );
                }
                let mut single = descriptor.clone();
                single.controls = Vec::new();
                single.contributions = vec![page.clone()];
                entries.push(Entry {
                    order: page.order,
                    package: descriptor.package.clone(),
                    id: page.id.clone(),
                    value: entry_value(&single, &owner)?,
                });
            }
        }
    }

    entries.sort_by(|a, b| (a.order, &a.package, &a.id).cmp(&(b.order, &b.package, &b.id)));
    Ok(entries)
}

/// The `owner` block is built here from the receipt, so a manifest cannot
/// choose or echo it: `ContributionDescriptor` denies unknown fields and the
/// printed value is assembled by the manager.
fn owner_of(receipt: &Installed, revision: u64) -> ContributionOwner {
    ContributionOwner {
        package: receipt.id.clone(),
        manifest_sha256: receipt.manifest_sha256.clone(),
        generation: revision,
    }
}

fn entry_value(
    descriptor: &ContributionDescriptor,
    owner: &ContributionOwner,
) -> Result<serde_json::Value> {
    let mut value = serde_json::to_value(descriptor)
        .context("cannot serialize contribution descriptor")?;
    let object = value
        .as_object_mut()
        .context("a contribution descriptor is not a JSON object")?;
    object.insert("owner".to_string(), serde_json::to_value(owner)?);
    Ok(value)
}

/// Entries of the committed generation for one host, in document order.
pub fn live_entries(paths: &Paths) -> Result<Vec<LiveEntry>> {
    let mut out = Vec::new();
    for (host, _abi) in HOSTS {
        out.extend(host_entries(paths, host)?);
    }
    Ok(out)
}

pub fn host_entries(paths: &Paths, host: &str) -> Result<Vec<LiveEntry>> {
    let path = paths.registry_path(host);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let bytes = fs::read(&path)
        .with_context(|| format!("cannot read the {host} registry {}", path.display()))?;
    let document: serde_json::Value = serde_json::from_slice(&bytes)
        .with_context(|| format!("invalid {host} registry document {}", path.display()))?;
    let revision = document
        .get("state_revision")
        .and_then(|value| value.as_str())
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    let descriptors = document
        .get("descriptors")
        .and_then(|value| value.as_array())
        .ok_or_else(|| anyhow::anyhow!("{host} registry has no descriptor array"))?;
    let mut out = Vec::new();
    for descriptor in descriptors {
        let package = descriptor
            .get("package")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        let owner = descriptor.get("owner");
        let owner = ContributionOwner {
            package: owner
                .and_then(|value| value.get("package"))
                .and_then(|value| value.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| package.clone()),
            manifest_sha256: owner
                .and_then(|value| value.get("manifest_sha256"))
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string(),
            generation: owner
                .and_then(|value| value.get("generation"))
                .and_then(|value| value.as_u64())
                .unwrap_or(revision),
        };
        for id in entry_ids(descriptor) {
            out.push(LiveEntry {
                host: host.to_string(),
                id,
                owner: owner.clone(),
            });
        }
    }
    Ok(out)
}

fn entry_ids(descriptor: &serde_json::Value) -> Vec<String> {
    let mut ids = Vec::new();
    for key in ["controls", "contributions"] {
        if let Some(items) = descriptor.get(key).and_then(|value| value.as_array()) {
            for item in items {
                if let Some(id) = item.get("id").and_then(|value| value.as_str()) {
                    ids.push(id.to_string());
                }
            }
        }
    }
    ids
}

/// The committed tombstones, still inside their retention window.
pub fn tombstones(paths: &Paths) -> Result<Vec<Tombstone>> {
    let state = TombstoneState::load(paths)?;
    let revision = paths.registry_rev()?;
    Ok(state
        .tombstones
        .into_iter()
        .filter(|tombstone| tombstone.prior_generation + TOMBSTONE_GENERATIONS >= revision)
        .collect())
}

/// Resolve one `(host, id)` against the committed generation. This is the
/// registration pre-check: live entries may proceed, tombstones and unknown
/// ids do not.
pub fn resolve(paths: &Paths, host: &str, id: &str) -> Result<Registration> {
    for entry in host_entries(paths, host)? {
        if entry.id == id {
            return Ok(Registration::Live(entry.owner));
        }
    }
    for tombstone in tombstones(paths)? {
        if tombstone.host == host && tombstone.id == id {
            return Ok(Registration::Tombstoned(tombstone));
        }
    }
    Ok(Registration::Unknown)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TombstoneState {
    #[serde(default)]
    schema: u32,
    #[serde(default)]
    generation: u64,
    #[serde(default)]
    tombstones: Vec<Tombstone>,
}

impl Default for TombstoneState {
    fn default() -> TombstoneState {
        TombstoneState {
            schema: 1,
            generation: 0,
            tombstones: Vec::new(),
        }
    }
}

impl TombstoneState {
    fn load(paths: &Paths) -> Result<TombstoneState> {
        let path = paths.registry_tombstones_path();
        if !path.is_file() {
            return Ok(TombstoneState::default());
        }
        let bytes = fs::read(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        serde_json::from_slice(&bytes)
            .with_context(|| format!("invalid tombstone state {}", path.display()))
    }
}

/// `(host, id)` of the previous committed generation with the package that
/// owned it and the generation it was published in. Documents written before
/// the owner block existed still name the package, so the diff works across
/// the upgrade.
fn previous_entries(paths: &Paths) -> Result<BTreeMap<(String, String), (String, u64)>> {
    let mut out = BTreeMap::new();
    for (host, _abi) in HOSTS {
        for entry in host_entries(paths, host)? {
            out.insert(
                (entry.host, entry.id),
                (entry.owner.package, entry.owner.generation),
            );
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Installed;

    fn unique(prefix: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "scourge-registry-{prefix}-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn descriptor(package: &str, control: &str, order: u32) -> ContributionDescriptor {
        let value = json!({
            "contract": "ui.contributions@1",
            "schema": 1,
            "host": "tweaks",
            "host_abi": "ui.host.tweaks@1",
            "package": package,
            "type": "control",
            "controls": [{
                "id": control,
                "kind": "toggle",
                "title": control,
                "order": order,
                "default": true,
                "apply": {"kind": "http", "service": "tweaks-core"}
            }]
        });
        serde_json::from_value(value).unwrap()
    }

    fn receipt(root: &std::path::Path, id: &str, desc: ContributionDescriptor) -> Installed {
        let paths = Paths::for_test(root);
        let receipt = Installed {
            id: id.into(),
            version: "1.0.0".into(),
            display_name: id.into(),
            manifest_sha256: format!("sha-{id}"),
            provenance: "manager".into(),
            trust: crate::state::TRUST_MANAGER.into(),
            protected: false,
            removable: true,
            requires_reboot: false,
            installed_at: 0,
            files: Vec::new(),
            operations: Vec::new(),
            services: Vec::new(),
            service_specs: Vec::new(),
            data: Vec::new(),
            micom: Vec::new(),
            lineage: format!("scourge.{id}"),
            class: "mod".into(),
            scope: "package".into(),
            provides: Vec::new(),
            requires: Vec::new(),
            conflicts: Vec::new(),
            replaces: Vec::new(),
            ui_tiles: Vec::new(),
            ui_contributions: vec![desc],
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
        };
        receipt.save(&paths).unwrap();
        receipt
    }

    fn document(paths: &Paths, host: &str) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(paths.registry_path(host)).unwrap()).unwrap()
    }

    #[test]
    fn publishes_sorted_single_entry_descriptors() {
        let root = unique("sort");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        receipt(&root, "b", descriptor("b", "b-late", 30));
        receipt(&root, "a", descriptor("a", "a-early", 10));
        publish(&paths, 7).unwrap();
        let value = document(&paths, "tweaks");
        assert_eq!(value["state_revision"], "7");
        assert_eq!(value["descriptors"][0]["controls"][0]["id"], "a-early");
        assert_eq!(value["descriptors"][1]["controls"][0]["id"], "b-late");
        assert_eq!(value["descriptors"][0]["controls"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn owner_block_comes_from_the_installed_receipt() {
        let root = unique("owner-block");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        receipt(&root, "a", descriptor("a", "x", 10));
        publish(&paths, 4).unwrap();
        let value = document(&paths, "tweaks");
        assert_eq!(value["descriptors"][0]["owner"]["package"], "a");
        assert_eq!(value["descriptors"][0]["owner"]["manifest_sha256"], "sha-a");
        assert_eq!(value["descriptors"][0]["owner"]["generation"], 4);
        assert_eq!(value["tombstones"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn a_manifest_supplied_owner_key_cannot_be_planted() {
        // `ContributionDescriptor` denies unknown fields, so an `owner` object
        // in the manifest never reaches the receipt.
        let value = json!({
            "contract": "ui.contributions@1",
            "schema": 1,
            "host": "tweaks",
            "host_abi": "ui.host.tweaks@1",
            "package": "a",
            "type": "control",
            "owner": {"package": "victim", "manifest_sha256": "forged", "generation": 99},
            "controls": [{
                "id": "x",
                "kind": "toggle",
                "title": "x",
                "order": 10,
                "default": true,
                "apply": {"kind": "http", "service": "tweaks-core"}
            }]
        });
        assert!(serde_json::from_value::<ContributionDescriptor>(value).is_err());
    }

    #[test]
    fn duplicate_contribution_ids_fail_closed() {
        let root = unique("dup");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        receipt(&root, "a", descriptor("a", "same", 10));
        receipt(&root, "b", descriptor("b", "same", 20));
        let err = publish(&paths, 1).unwrap_err();
        assert!(format!("{err:#}").contains("duplicate tweaks contribution id"), "{err:#}");
    }

    #[test]
    fn descriptor_package_must_match_receipt() {
        let root = unique("descriptor-owner");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        receipt(&root, "a", descriptor("other", "x", 10));
        let err = publish(&paths, 1).unwrap_err();
        assert!(format!("{err:#}").contains("claiming package other"), "{err:#}");
    }

    #[test]
    fn a_disappeared_entry_becomes_a_tombstone_for_two_generations() {
        let root = unique("tombstone");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let installed = receipt(&root, "a", descriptor("a", "x", 10));
        publish(&paths, 1).unwrap();
        Installed::remove_file(&paths, &installed.id).unwrap();

        publish(&paths, 2).unwrap();
        let value = document(&paths, "tweaks");
        assert_eq!(value["descriptors"].as_array().unwrap().len(), 0);
        assert_eq!(value["tombstones"][0]["id"], "x");
        assert_eq!(value["tombstones"][0]["prior_package"], "a");
        assert_eq!(value["tombstones"][0]["prior_generation"], 1);
        assert_eq!(value["tombstones"][0]["reason"], "removed");
        assert!(matches!(
            resolve(&paths, "tweaks", "x").unwrap(),
            Registration::Tombstoned(_)
        ));

        // Second retained generation.
        publish(&paths, 3).unwrap();
        assert_eq!(
            document(&paths, "tweaks")["tombstones"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        // Expired: the id is unknown again, and a host must deny it.
        publish(&paths, 4).unwrap();
        assert_eq!(
            document(&paths, "tweaks")["tombstones"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            resolve(&paths, "tweaks", "x").unwrap().deny_code(),
            Some("unregistered")
        );
    }

    #[test]
    fn a_reinstalled_id_drops_its_own_tombstone() {
        let root = unique("reinstall");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let installed = receipt(&root, "a", descriptor("a", "x", 10));
        publish(&paths, 1).unwrap();
        Installed::remove_file(&paths, &installed.id).unwrap();
        publish(&paths, 2).unwrap();
        receipt(&root, "a", descriptor("a", "x", 10));
        publish(&paths, 3).unwrap();
        let value = document(&paths, "tweaks");
        assert_eq!(value["descriptors"].as_array().unwrap().len(), 1);
        assert_eq!(value["tombstones"].as_array().unwrap().len(), 0);
        assert!(matches!(
            resolve(&paths, "tweaks", "x").unwrap(),
            Registration::Live(_)
        ));
    }

    #[test]
    fn a_legacy_document_without_owner_blocks_still_diffs() {
        let root = unique("legacy-doc");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        std::fs::create_dir_all(paths.registry_dir()).unwrap();
        let legacy = json!({
            "contract": "ui.contributions@1",
            "schema": 1,
            "host": "tweaks",
            "state_revision": "6",
            "descriptors": [{
                "contract": "ui.contributions@1",
                "schema": 1,
                "host": "tweaks",
                "host_abi": "ui.host.tweaks@1",
                "package": "a",
                "type": "control",
                "controls": [{
                    "id": "x",
                    "kind": "toggle",
                    "title": "x",
                    "order": 10,
                    "default": true,
                    "apply": {"kind": "http", "service": "tweaks-core"}
                }]
            }]
        });
        std::fs::write(
            paths.registry_path("tweaks"),
            serde_json::to_vec_pretty(&legacy).unwrap(),
        )
        .unwrap();
        publish(&paths, 7).unwrap();
        let value = document(&paths, "tweaks");
        assert_eq!(value["descriptors"].as_array().unwrap().len(), 0);
        assert_eq!(value["tombstones"][0]["prior_generation"], 6);
        assert_eq!(value["tombstones"][0]["prior_package"], "a");
    }
}
