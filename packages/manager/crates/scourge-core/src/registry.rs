// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Manager-derived `ui.contributions@1` registry.
//!
//! The registry is published from installed receipts only. Each descriptor is
//! split into one registry entry per control/page so the serialized document
//! is in the canonical `(order, package, id)` order the host contract checks.

use crate::manifest::ContributionDescriptor;
use crate::state::{Installed, Paths};
use crate::util::atomic_write;
use anyhow::{bail, Context, Result};
use serde_json::json;
use std::collections::HashSet;

/// One supported contribution host and its exact capability ABI.
pub const HOSTS: &[(&str, &str)] = &[
    ("tweaks", "ui.host.tweaks@1"),
    ("network", "ui.host.network@1"),
];

/// Publish both host registry generations atomically from the installed
/// receipts. `state_revision` is the manager registry generation.
pub fn publish(paths: &Paths, revision: u64) -> Result<()> {
    let installed = Installed::all(paths)?;
    for (host, abi) in HOSTS {
        publish_host(paths, &installed, host, abi, revision)?;
    }
    Ok(())
}

fn publish_host(
    paths: &Paths,
    installed: &[Installed],
    host: &str,
    abi: &str,
    revision: u64,
) -> Result<()> {
    let mut entries: Vec<(u32, String, String, ContributionDescriptor)> = Vec::new();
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
                entries.push((
                    control.order,
                    descriptor.package.clone(),
                    control.id.clone(),
                    single,
                ));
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
                entries.push((
                    page.order,
                    descriptor.package.clone(),
                    page.id.clone(),
                    single,
                ));
            }
        }
    }

    entries.sort_by(|a, b| {
        (a.0, &a.1, &a.2).cmp(&(b.0, &b.1, &b.2))
    });
    let descriptors: Vec<serde_json::Value> = entries
        .into_iter()
        .map(|(_, _, _, descriptor)| serde_json::to_value(descriptor))
        .collect::<std::result::Result<_, _>>()
        .context("cannot serialize contribution descriptor")?;
    let document = json!({
        "contract": "ui.contributions@1",
        "schema": 1,
        "host": host,
        "state_revision": revision.to_string(),
        "descriptors": descriptors,
    });
    let bytes = serde_json::to_vec_pretty(&document)?;
    atomic_write(&paths.registry_path(host), &bytes, 0o644, 0, 0, None)
        .with_context(|| format!("cannot publish the {host} registry"))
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
            manifest_sha256: String::new(),
            provenance: "manager".into(),
            protected: false,
            removable: true,
            requires_reboot: false,
            installed_at: 0,
            files: Vec::new(),
            operations: Vec::new(),
            services: Vec::new(),
            data: Vec::new(),
            micom: Vec::new(),
            lineage: format!("scourge.{id}"),
            class: "mod".into(),
            scope: "package".into(),
            provides: Vec::new(),
            conflicts: Vec::new(),
            replaces: Vec::new(),
            ui_tiles: Vec::new(),
            ui_contributions: vec![desc],
            legacy_id: String::new(),
            adoption_backup: None,
            replaced_receipts: Vec::new(),
            replaced_service_states: Vec::new(),
            legacy_service: None,
            legacy_service_active: false,
        };
        receipt.save(&paths).unwrap();
        receipt
    }

    #[test]
    fn publishes_sorted_single_entry_descriptors() {
        let root = unique("sort");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        receipt(&root, "b", descriptor("b", "b-late", 30));
        receipt(&root, "a", descriptor("a", "a-early", 10));
        publish(&paths, 7).unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(paths.registry_path("tweaks")).unwrap()).unwrap();
        assert_eq!(value["state_revision"], "7");
        assert_eq!(value["descriptors"][0]["controls"][0]["id"], "a-early");
        assert_eq!(value["descriptors"][1]["controls"][0]["id"], "b-late");
        assert_eq!(value["descriptors"][0]["controls"].as_array().unwrap().len(), 1);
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
        let root = unique("owner");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        receipt(&root, "a", descriptor("other", "x", 10));
        let err = publish(&paths, 1).unwrap_err();
        assert!(format!("{err:#}").contains("claiming package other"), "{err:#}");
    }
}
