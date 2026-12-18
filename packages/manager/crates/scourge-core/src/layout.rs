// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Manager-derived HomeScreen layout registry.
//!
//! Tiles are sorted only by `(order, package, tile_id)` and placed into the
//! first free cell across the captured OEM pages. Coordinates are never
//! persisted per package; removing a middle tile compacts the rest. A tile
//! that does not fit is listed in the explicit All Apps fallback lane.

use crate::state::{Installed, Paths};
use crate::util::atomic_write;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::fs;

/// OEM occupancy captured from the real Home model. All three fields are
/// required: a partial capture must never be read as "no OEM tiles".
#[derive(Debug, Clone, Deserialize)]
struct OemLayout {
    pages: u32,
    cells_per_page: u32,
    occupied: Vec<OemCell>,
    all_apps: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct OemCell {
    page: u32,
    cell: u32,
}



#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct PlacedTile {
    pub tile_id: String,
    pub package: String,
    pub order: u32,
    pub page: u32,
    pub cell: u32,
    #[serde(default)]
    pub tile_qml: String,
    #[serde(default)]
    pub page_qml: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub allow_driving: bool,
}

#[derive(Debug, Serialize)]
pub struct LayoutDocument {
    pub schema: u32,
    pub revision: u64,
    pub pages: u32,
    pub cells_per_page: u32,
    pub fallback_available: bool,
    pub tiles: Vec<PlacedTile>,
    pub all_apps: Vec<serde_json::Value>,
}

fn oem_layout(paths: &Paths) -> Result<OemLayout> {
    let path = paths.root.join("ui").join("oem_layout.json");
    if !path.exists() {
        bail!(
            "OEM layout capture is missing at {}; refusing to place custom tiles without the real occupied cells",
            path.display()
        );
    }
    let value: OemLayout = serde_json::from_slice(
        &fs::read(&path).with_context(|| format!("cannot read {}", path.display()))?,
    )
    .with_context(|| format!("invalid OEM layout {}", path.display()))?;
    if value.pages == 0 || value.cells_per_page == 0 {
        anyhow::bail!("OEM layout pages and cells_per_page must be non-zero");
    }
    Ok(value)
}

/// Reject a plan whose tiles would overflow while the captured OEM layout
/// says All Apps is unavailable. A missing capture is activation-pending at
/// apply time, not a reason to guess OEM cells.
pub fn preflight(
    paths: &Paths,
    receipts: &[Installed],
    new_tiles: &[(u32, String, String)],
) -> Result<()> {
    let path = paths.root.join("ui").join("oem_layout.json");
    if !path.exists() {
        return Ok(());
    }
    let oem = oem_layout(paths)?;
    let mut occupied: HashSet<(u32, u32)> = oem
        .occupied
        .iter()
        .map(|cell| (cell.page, cell.cell))
        .collect();
    let mut tiles: Vec<(u32, String, String)> = receipts
        .iter()
        .flat_map(|receipt| {
            receipt
                .ui_tiles
                .iter()
                .map(move |tile| (tile.order, receipt.id.clone(), tile.tile_id.clone()))
        })
        .chain(new_tiles.iter().cloned())
        .collect();
    tiles.sort();
    for (_, _, tile_id) in tiles {
        let mut slot = None;
        'pages: for page in 1..=oem.pages {
            for cell in 0..oem.cells_per_page {
                if occupied.insert((page, cell)) {
                    slot = Some((page, cell));
                    break 'pages;
                }
            }
        }
        if slot.is_none() && !oem.all_apps {
            bail!(
                "tile {} overflows and the OEM All Apps host is unavailable",
                tile_id
            );
        }
    }
    Ok(())
}

pub fn document(paths: &Paths, revision: u64) -> Result<LayoutDocument> {
    let oem = oem_layout(paths)?;
    let mut occupied: HashSet<(u32, u32)> = oem
        .occupied
        .iter()
        .map(|cell| (cell.page, cell.cell))
        .collect();
    let mut receipts = Installed::all(paths)?;
    let mut tiles: Vec<(u32, String, String, String, String, String, bool)> = receipts
        .drain(..)
        .flat_map(|receipt| {
            receipt.ui_tiles.into_iter().map(move |tile| {
                (
                    tile.order,
                    receipt.id.clone(),
                    tile.tile_id,
                    tile.tile_qml,
                    tile.page_qml,
                    tile.icon,
                    tile.allow_driving,
                )
            })
        })
        .collect();
    tiles.sort();
    let mut placed = Vec::new();
    let mut all_apps = Vec::new();
    for (order, package, tile_id, tile_qml, page_qml, icon, allow_driving) in tiles {
        let mut slot = None;
        'pages: for page in 1..=oem.pages {
            for cell in 0..oem.cells_per_page {
                if occupied.insert((page, cell)) {
                    slot = Some((page, cell));
                    break 'pages;
                }
            }
        }
        match slot {
            Some((page, cell)) => placed.push(PlacedTile {
                tile_id,
                package,
                order,
                page,
                cell,
                tile_qml,
                page_qml,
                icon,
                allow_driving,
            }),
            None => {
                if !oem.all_apps {
                    bail!(
                        "tile {} overflows and the OEM All Apps host is unavailable",
                        tile_id
                    );
                }
                all_apps.push(json!({
                    "tile_id": tile_id,
                    "package": package,
                    "order": order,
                    "tile_qml": tile_qml,
                    "page_qml": page_qml,
                    "icon": icon,
                    "allow_driving": allow_driving,
                    "reason": "no free cell",
                }));
            }
        }
    }
    Ok(LayoutDocument {
        schema: 1,
        revision,
        pages: oem.pages,
        cells_per_page: oem.cells_per_page,
        fallback_available: oem.all_apps,
        tiles: placed,
        all_apps,
    })
}

fn adapter_path(path: &str, kind: &str) -> String {
    const ROOT: &str = "/app/share/AppHomeScreen/qml_eco3.0/";
    if path.starts_with(ROOT) {
        return path.to_string();
    }
    if let Some(rest) = path.strip_prefix("scourge-packages/") {
        let lane = if kind == "tile" { "component" } else { "HomeScreen" };
        return format!("{ROOT}{lane}/scourge-packages/{rest}");
    }
    path.to_string()
}

fn adapter_registry(paths: &Paths, revision: u64) -> Result<serde_json::Value> {
    let mut entries: Vec<(u32, String, String, serde_json::Value)> = Vec::new();
    for receipt in Installed::all(paths)? {
        for tile in receipt.ui_tiles {
            if tile.tile_qml.is_empty() || tile.page_qml.is_empty() {
                continue;
            }
            let tile_qml = adapter_path(&tile.tile_qml, "tile");
            let page_qml = adapter_path(&tile.page_qml, "page");
            let icon = adapter_path(&tile.icon, "tile");
            entries.push((
                tile.order,
                receipt.id.clone(),
                tile.tile_id.clone(),
                json!({
                    "id": receipt.id,
                    "tile_id": tile.tile_id,
                    "order": tile.order,
                    "display_name": tile.display_name,
                    "tile_qml": tile_qml,
                    "page_qml": page_qml,
                    "icon": icon,
                    "qml_generation": tile.qml_generation,
                    "allow_driving": tile.allow_driving,
                }),
            ));
        }
    }
    entries.sort_by(|a, b| (a.0, &a.1, &a.2).cmp(&(b.0, &b.1, &b.2)));
    Ok(json!({
        "schema": 1,
        "revision": revision.max(1),
        "manifests": entries.into_iter().map(|(_, _, _, value)| value).collect::<Vec<_>>(),
    }))
}

pub fn publish(paths: &Paths, revision: u64) -> Result<()> {
    let document = document(paths, revision)?;
    let bytes = serde_json::to_vec_pretty(&document)?;
    atomic_write(&paths.root.join("ui").join("layout.json"), &bytes, 0o644, 0, 0, None)
        .context("cannot publish the layout registry")?;
    let registry = adapter_registry(paths, revision)?;
    let bytes = serde_json::to_vec_pretty(&registry)?;
    atomic_write(&paths.root.join("ui").join("registry.json"), &bytes, 0o644, 0, 0, None)
        .context("cannot publish the adapter registry")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::InstalledTile;

    fn unique(prefix: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "scourge-layout-{prefix}-{}-{}-{}",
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

    fn write_oem(paths: &Paths) {
        let mut occupied = Vec::new();
        for page in 1..=2 {
            for cell in 0..7 {
                occupied.push(json!({"page": page, "cell": cell}));
            }
        }
        for cell in 0..4 {
            occupied.push(json!({"page": 3, "cell": cell}));
        }
        let value = json!({
            "pages": 3,
            "cells_per_page": 12,
            "occupied": occupied,
            "all_apps": true
        });
        let path = paths.root.join("ui").join("oem_layout.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    }

    fn add_tile(paths: &Paths, id: &str, tile: &str, order: u32) {
        add_tile_policy(paths, id, tile, order, false)
    }

    fn add_tile_policy(paths: &Paths, id: &str, tile: &str, order: u32,
                       allow_driving: bool) {
        let receipt = Installed {
            id: id.into(),
            version: "1.0.0".into(),
            display_name: id.into(),
            manifest_sha256: String::new(),
            provenance: "test".into(),
            trust: crate::state::TRUST_UNKNOWN.into(),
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
            class: "app".into(),
            scope: "package".into(),
            provides: Vec::new(),
            requires: Vec::new(),
            conflicts: Vec::new(),
            replaces: Vec::new(),
            ui_tiles: vec![InstalledTile {
                tile_id: tile.into(),
                order,
                display_name: tile.into(),
                tile_qml: format!("scourge-packages/{id}/Tile.qml"),
                page_qml: format!("scourge-packages/{id}/Page.qml"),
                icon: format!("scourge-packages/{id}/icon.png"),
                allow_driving,
                qml_generation: 1,
            }],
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
        };
        receipt.save(paths).unwrap();
    }

    #[test]
    fn overflow_without_all_apps_fails_closed() {
        let root = unique("no-allapps");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        write_oem(&paths);
        let path = paths.root.join("ui").join("oem_layout.json");
        let mut value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        value["all_apps"] = serde_json::json!(false);
        std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        for index in 0..55 {
            add_tile(&paths, &format!("p{index:02}"), &format!("t{index:02}"), index);
        }
        let err = document(&paths, 1).unwrap_err();
        assert!(format!("{err:#}").contains("All Apps host is unavailable"), "{err:#}");
    }

    #[test]
    fn publishes_adapter_registry_with_qml_and_driving() {
        let root = unique("registry");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        write_oem(&paths);
        add_tile(&paths, "demo", "tile-a", 10);
        publish(&paths, 4).unwrap();
        let doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(paths.root.join("ui/registry.json")).unwrap())
                .unwrap();
        assert_eq!(doc["schema"], 1);
        assert_eq!(doc["revision"], 4);
        let manifest = &doc["manifests"][0];
        assert_eq!(
            manifest["tile_qml"],
            "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/demo/Tile.qml"
        );
        assert_eq!(
            manifest["page_qml"],
            "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/demo/Page.qml"
        );
        assert_eq!(manifest["qml_generation"], 1);
        assert_eq!(
            manifest["icon"],
            "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/demo/icon.png"
        );
        assert_eq!(manifest["allow_driving"], false);
    }

    #[test]
    fn registry_publishes_the_receipt_generation_not_a_constant() {
        let root = unique("generation");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        write_oem(&paths);
        add_tile(&paths, "demo", "tile-a", 10);
        publish(&paths, 4).unwrap();
        let registry = |paths: &Paths| -> serde_json::Value {
            serde_json::from_slice(
                &std::fs::read(paths.root.join("ui/registry.json")).unwrap(),
            )
            .unwrap()
        };
        assert_eq!(registry(&paths)["manifests"][0]["qml_generation"], 1);

        let mut receipt = Installed::load(&paths, "demo").unwrap().unwrap();
        receipt.ui_tiles[0].qml_generation = 2;
        receipt.save(&paths).unwrap();
        publish(&paths, 5).unwrap();
        assert_eq!(registry(&paths)["manifests"][0]["qml_generation"], 2);
    }

    #[test]
    fn partial_oem_capture_is_rejected() {
        let root = unique("partial");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let path = paths.root.join("ui").join("oem_layout.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            br#"{"pages":3,"cells_per_page":12,"all_apps":true}"#,
        )
        .unwrap();
        let err = document(&paths, 1).unwrap_err();
        assert!(format!("{err:#}").contains("occupied"), "{err:#}");
        std::fs::write(&path, br#"{"cells_per_page":12,"occupied":[]}"#).unwrap();
        let err = document(&paths, 1).unwrap_err();
        assert!(format!("{err:#}").contains("pages"), "{err:#}");
    }

    #[test]
    fn sorts_and_places_in_first_free_cell() {
        let root = unique("place");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        write_oem(&paths);
        add_tile(&paths, "b", "b", 20);
        add_tile_policy(&paths, "a", "a", 10, true);
        let doc = document(&paths, 3).unwrap();
        assert_eq!(doc.tiles[0].tile_id, "a");
        assert_eq!((doc.tiles[0].page, doc.tiles[0].cell), (1, 7));
        assert!(doc.tiles[0].allow_driving);
        assert_eq!((doc.tiles[1].page, doc.tiles[1].cell), (1, 8));
        assert!(!doc.tiles[1].allow_driving);
    }

    #[test]
    fn remove_middle_compacts_without_persisted_coordinates() {
        let root = unique("compact");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        write_oem(&paths);
        add_tile(&paths, "a", "a", 10);
        add_tile(&paths, "b", "b", 20);
        add_tile(&paths, "c", "c", 30);
        let before = document(&paths, 1).unwrap();
        assert_eq!(before.tiles[2].cell, 9);
        Installed::remove_file(&paths, "b").unwrap();
        let after = document(&paths, 2).unwrap();
        assert_eq!(after.tiles.len(), 2);
        assert_eq!(after.tiles[1].tile_id, "c");
        assert_eq!(after.tiles[1].cell, 8);
    }

    #[test]
    fn no_free_cell_routes_to_all_apps() {
        let root = unique("allapps");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        write_oem(&paths);
        for index in 0..55 {
            add_tile(&paths, &format!("p{index:02}"), &format!("t{index:02}"), index);
        }
        let doc = document(&paths, 1).unwrap();
        assert_eq!(doc.tiles.len(), 18);
        assert_eq!(doc.all_apps.len(), 37);
        assert_eq!(doc.all_apps[0]["reason"], "no free cell");
        assert_eq!(doc.all_apps[0]["allow_driving"], false);
        assert!(doc.fallback_available);
    }
}
