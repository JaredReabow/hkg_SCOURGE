// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! WS1a: contribution registry ownership, tombstones and transfer.
//!
//! These are registration-correctness tests, not authorization tests: every
//! package daemon runs as root on the unit, so nothing here claims a caller
//! identity. They pin that ownership comes from the installed receipt, that a
//! withdrawal leaves a tombstone for two generations, and that a transfer is
//! one transaction over both receipts.
//!
//! Offline only; nothing here is car-validated.

use scourge_core::manifest::ContributionDescriptor;
use scourge_core::registry::{self, Registration};
use scourge_core::state::{FileRecord, Installed, Paths};
use scourge_core::transaction::Engine;
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

fn unique(prefix: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "scourge-contrib-{prefix}-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

/// Fixture root, parked vehicle and a fixture boot id.
fn fixture(prefix: &str) -> (PathBuf, Paths) {
    let root = unique(prefix);
    let boot = root.join("proc/sys/kernel/random/boot_id");
    fs::create_dir_all(boot.parent().unwrap()).unwrap();
    fs::write(&boot, "fixture-boot\n").unwrap();
    let paths = Paths::for_test(&root);
    paths.ensure_dirs().unwrap();
    fs::write(
        scourge_core::vehicle::vehicle_path(&paths),
        br#"{"gear":"P","known":true,"age_ms":0}"#,
    )
    .unwrap();
    (root, paths)
}

/// `SCOURGE_NO_SYSTEMD` is process-wide and this binary runs its tests in
/// parallel: hold the lock for as long as the seam is set, and restore the
/// previous values on drop so a neighbouring test can never reach the host's
/// real `systemctl` and a later test never silently skips service work.
struct NoSystemd {
    systemctl: Option<std::ffi::OsString>,
    no_systemd: Option<std::ffi::OsString>,
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl NoSystemd {
    fn set() -> NoSystemd {
        use std::sync::Mutex;
        static LOCK: Mutex<()> = Mutex::new(());
        let guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let seam = NoSystemd {
            systemctl: std::env::var_os("SCOURGE_SYSTEMCTL"),
            no_systemd: std::env::var_os("SCOURGE_NO_SYSTEMD"),
            _guard: guard,
        };
        std::env::remove_var("SCOURGE_SYSTEMCTL");
        std::env::set_var("SCOURGE_NO_SYSTEMD", "1");
        seam
    }
}

impl Drop for NoSystemd {
    fn drop(&mut self) {
        match self.systemctl.take() {
            Some(value) => std::env::set_var("SCOURGE_SYSTEMCTL", value),
            None => std::env::remove_var("SCOURGE_SYSTEMCTL"),
        }
        match self.no_systemd.take() {
            Some(value) => std::env::set_var("SCOURGE_NO_SYSTEMD", value),
            None => std::env::remove_var("SCOURGE_NO_SYSTEMD"),
        }
    }
}

fn descriptor(package: &str, id: &str, order: u32) -> ContributionDescriptor {
    serde_json::from_value(json!({
        "contract": "ui.contributions@1",
        "schema": 1,
        "host": "tweaks",
        "host_abi": "ui.host.tweaks@1",
        "package": package,
        "type": "control",
        "controls": [{
            "id": id,
            "kind": "toggle",
            "title": id,
            "order": order,
            "default": true,
            "apply": {"kind": "http", "service": "tweaks-core"}
        }]
    }))
    .unwrap()
}

fn page_descriptor(package: &str, id: &str) -> ContributionDescriptor {
    serde_json::from_value(json!({
        "contract": "ui.contributions@1",
        "schema": 1,
        "host": "network",
        "host_abi": "ui.host.network@1",
        "package": package,
        "type": "page",
        "contributions": [{
            "id": id,
            "type": "page",
            "title": id,
            "order": 10,
            "path": format!("scourge-packages/{package}/Page.qml"),
            "sha256": "0".repeat(64),
            "generation": "gen-1",
            "imports": [{
                "path": format!("scourge-packages/{package}/component/Row.qml"),
                "sha256": "0".repeat(64)
            }]
        }]
    }))
    .unwrap()
}

const ADAPTER: &str = "/app/share/AppHomeScreen/qml_eco3.0/component/";

/// A receipt inventory entry for one adapter-relative file.
fn adapter_file(relative: &str, sha: &str) -> FileRecord {
    FileRecord {
        destination: format!("{ADAPTER}{relative}"),
        sha256: sha.to_string(),
        operation: "write".into(),
        prior_sha256: None,
        backup: None,
    }
}

fn install(paths: &Paths, id: &str, descriptors: Vec<ContributionDescriptor>) {
    install_with(paths, id, descriptors, Vec::new(), Vec::new());
}

fn install_with(
    paths: &Paths,
    id: &str,
    descriptors: Vec<ContributionDescriptor>,
    services: Vec<String>,
    files: Vec<FileRecord>,
) {
    let receipt = Installed {
        id: id.into(),
        version: "1.0.0".into(),
        display_name: id.into(),
        manifest_sha256: format!("manifest-{id}"),
        provenance: "manager".into(),
        trust: scourge_core::state::TRUST_MANAGER.into(),
        protected: false,
        removable: true,
        requires_reboot: false,
        installed_at: 0,
        files,
        operations: Vec::new(),
        services,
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
        ui_contributions: descriptors,
        legacy_id: String::new(),
        adoption_backup: None,
        replaced_receipts: Vec::new(),
        replaced_service_states: Vec::new(),
        owner_links: Vec::new(),
        source: None,
        legacy_service: None,
        legacy_service_active: false,
        legacy_service_enabled: None,
        migration: None,
    };
    receipt.save(paths).unwrap();
}

/// Commit one registry generation exactly as a mutation does.
fn publish_next(paths: &Paths) -> u64 {
    let revision = paths.bump_registry_rev().unwrap();
    registry::publish(paths, revision).unwrap();
    revision
}

fn document(paths: &Paths, host: &str) -> serde_json::Value {
    serde_json::from_slice(&fs::read(paths.registry_path(host)).unwrap()).unwrap()
}

fn declares(receipt: &Installed, host: &str, id: &str) -> bool {
    receipt.ui_contributions.iter().any(|descriptor| {
        descriptor.host == host
            && (descriptor.controls.iter().any(|control| control.id == id)
                || descriptor
                    .contributions
                    .iter()
                    .any(|page| page.id == id))
    })
}

fn ids(value: &serde_json::Value) -> Vec<String> {
    value["descriptors"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|descriptor| {
            ["controls", "contributions"]
                .into_iter()
                .flat_map(move |key| {
                    descriptor[key]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|entry| entry["id"].as_str().map(str::to_string))
                        .collect::<Vec<_>>()
                })
        })
        .collect()
}

fn error_text(error: &anyhow::Error) -> String {
    format!("{error:#}")
}

#[test]
fn removal_emits_a_tombstone_and_removes_the_live_entry() {
    let (_root, paths) = fixture("removal");
    install(&paths, "a", vec![descriptor("a", "x", 10)]);
    let first = publish_next(&paths);
    assert_eq!(ids(&document(&paths, "tweaks")), vec!["x".to_string()]);

    Engine::for_test(&paths).remove("a").unwrap();

    let value = document(&paths, "tweaks");
    assert!(ids(&value).is_empty(), "the live entry must be gone");
    let tombstone = &value["tombstones"][0];
    assert_eq!(tombstone["host"], "tweaks");
    assert_eq!(tombstone["id"], "x");
    assert_eq!(tombstone["prior_package"], "a");
    assert_eq!(tombstone["prior_generation"], first);
    assert_eq!(tombstone["reason"], "removed");
    assert!(Installed::load(&paths, "a").unwrap().is_none());
    assert_eq!(
        registry::resolve(&paths, "tweaks", "x").unwrap().deny_code(),
        Some("revoked")
    );
    // The entry/tombstone sets stay disjoint by construction.
    for id in ids(&value) {
        assert!(
            !value["tombstones"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tombstone| tombstone["id"] == id.as_str()),
            "{id} is both live and tombstoned"
        );
    }
}

#[test]
fn transfer_moves_the_descriptor_updates_both_receipts_and_tombstones_the_source() {
    let (_root, paths) = fixture("transfer");
    install(&paths, "a", vec![descriptor("a", "x", 10)]);
    install_with(
        &paths,
        "b",
        Vec::new(),
        vec!["tweaks-core.service".into()],
        Vec::new(),
    );
    let first = publish_next(&paths);

    let receipt = Engine::for_test(&paths)
        .transfer("tweaks", "x", "b", first)
        .unwrap();
    assert_eq!(receipt.action, "transfer");
    assert_eq!(receipt.status, "ok");

    let generation = paths.registry_rev().unwrap();
    assert_eq!(generation, first + 1);
    let value = document(&paths, "tweaks");
    assert_eq!(ids(&value), vec!["x".to_string()]);
    assert_eq!(value["descriptors"][0]["owner"]["package"], "b");
    assert_eq!(
        value["descriptors"][0]["owner"]["manifest_sha256"],
        "manifest-b"
    );
    assert_eq!(value["descriptors"][0]["owner"]["generation"], generation);
    assert_eq!(value["tombstones"][0]["id"], "x");
    assert_eq!(value["tombstones"][0]["prior_package"], "a");
    assert_eq!(value["tombstones"][0]["prior_generation"], first);
    assert_eq!(value["tombstones"][0]["reason"], "transferred");

    let source = Installed::load(&paths, "a").unwrap().unwrap();
    let target = Installed::load(&paths, "b").unwrap().unwrap();
    assert!(!declares(&source, "tweaks", "x"), "the source must lose the descriptor");
    assert!(declares(&target, "tweaks", "x"), "the target must gain it");
    assert_eq!(target.ui_contributions[0].package, "b");

    let last: serde_json::Value =
        serde_json::from_slice(&fs::read(paths.receipts().join("last.json")).unwrap()).unwrap();
    assert_eq!(last["action"], "transfer");
    assert_eq!(last["status"], "ok");
    assert_eq!(
        registry::resolve(&paths, "tweaks", "x").unwrap(),
        Registration::Live(registry::ContributionOwner {
            package: "b".into(),
            manifest_sha256: "manifest-b".into(),
            generation,
        })
    );
}

#[test]
fn transfer_refuses_a_colliding_target_and_a_missing_package() {
    let (_root, paths) = fixture("collision");
    install(&paths, "a", vec![descriptor("a", "x", 10)]);
    install(&paths, "b", Vec::new());
    let first = publish_next(&paths);
    // The committed generation cannot hold two owners of one id, so the
    // collision appears at the receipt level: a receipt that already declares
    // the id the registry still attributes to `a`.
    let mut target = Installed::load(&paths, "b").unwrap().unwrap();
    target.ui_contributions = vec![descriptor("b", "x", 20)];
    target.save(&paths).unwrap();

    let error = Engine::for_test(&paths)
        .transfer("tweaks", "x", "b", first)
        .unwrap_err();
    assert!(
        error_text(&error).contains("already declares tweaks contribution x"),
        "a colliding target must be refused"
    );

    let error = Engine::for_test(&paths)
        .transfer("tweaks", "x", "missing", first)
        .unwrap_err();
    assert!(
        error_text(&error).contains("target package missing is not installed"),
        "a missing target must be refused"
    );

    // Another installed package declaring the id is refused too, not silently
    // published as a duplicate.
    install(&paths, "c", Vec::new());
    let mut third = Installed::load(&paths, "c").unwrap().unwrap();
    third.ui_contributions = vec![descriptor("c", "x", 30)];
    third.save(&paths).unwrap();
    install(&paths, "d", Vec::new());
    let error = Engine::for_test(&paths)
        .transfer("tweaks", "x", "d", first)
        .unwrap_err();
    assert!(
        error_text(&error).contains("already declared by installed package"),
        "a third package claiming the id must be refused"
    );
    // Nothing moved: the registry still names `a`.
    assert_eq!(
        registry::resolve(&paths, "tweaks", "x").unwrap().deny_code(),
        None
    );
    assert!(declares(
        &Installed::load(&paths, "a").unwrap().unwrap(),
        "tweaks",
        "x"
    ));
}

#[test]
fn transfer_refuses_a_descriptor_the_source_does_not_hold() {
    let (_root, paths) = fixture("missing-descriptor");
    install(&paths, "a", vec![descriptor("a", "x", 10)]);
    install(&paths, "b", Vec::new());
    let first = publish_next(&paths);
    let mut source = Installed::load(&paths, "a").unwrap().unwrap();
    source.ui_contributions.clear();
    source.save(&paths).unwrap();
    let error = Engine::for_test(&paths)
        .transfer("tweaks", "x", "b", first)
        .unwrap_err();
    assert!(
        error_text(&error).contains("does not declare tweaks contribution x"),
        "a missing descriptor must be refused"
    );
}

#[test]
fn stale_and_future_generations_are_rejected_independently() {
    let (_root, paths) = fixture("generation");
    install(&paths, "a", vec![descriptor("a", "x", 10)]);
    install(&paths, "b", Vec::new());
    let first = publish_next(&paths);
    let transactions_before = fs::read_dir(paths.transactions()).unwrap().count();

    let stale = Engine::for_test(&paths)
        .transfer("tweaks", "x", "b", first - 1)
        .unwrap_err();
    assert!(
        error_text(&stale).contains("stale-generation"),
        "{}",
        error_text(&stale)
    );

    let future = Engine::for_test(&paths)
        .transfer("tweaks", "x", "b", first + 5)
        .unwrap_err();
    assert!(
        error_text(&future).contains("future-generation"),
        "{}",
        error_text(&future)
    );

    // Both refuse before any write: no transaction, no receipt change.
    assert_eq!(
        fs::read_dir(paths.transactions()).unwrap().count(),
        transactions_before
    );
    install(&paths, "b", Vec::new());
    let source = Installed::load(&paths, "a").unwrap().unwrap();
    assert!(declares(&source, "tweaks", "x"));
    assert_eq!(
        document(&paths, "tweaks")["descriptors"][0]["owner"]["package"],
        "a"
    );
}

#[test]
fn transfer_rewrites_a_network_page_to_the_target_receipt() {
    let (_root, paths) = fixture("page-transfer");
    let source_page = "1".repeat(64);
    let source_import = "2".repeat(64);
    install_with(
        &paths,
        "wifi",
        vec![page_descriptor("wifi", "wifi")],
        Vec::new(),
        vec![
            adapter_file("scourge-packages/wifi/Page.qml", &source_page),
            adapter_file("scourge-packages/wifi/component/Row.qml", &source_import),
        ],
    );
    let target_page = "3".repeat(64);
    let target_import = "4".repeat(64);
    install_with(
        &paths,
        "airplay",
        Vec::new(),
        Vec::new(),
        vec![
            adapter_file("scourge-packages/airplay/Page.qml", &target_page),
            adapter_file("scourge-packages/airplay/component/Row.qml", &target_import),
        ],
    );
    let first = publish_next(&paths);

    Engine::for_test(&paths)
        .transfer("network", "wifi", "airplay", first)
        .unwrap();

    let value = document(&paths, "network");
    let page = &value["descriptors"][0]["contributions"][0];
    assert_eq!(value["descriptors"][0]["package"], "airplay");
    assert_eq!(
        page["path"], "scourge-packages/airplay/Page.qml",
        "the source namespace must not survive a transfer"
    );
    assert_eq!(page["sha256"], target_page);
    assert_eq!(
        page["imports"][0]["path"],
        "scourge-packages/airplay/component/Row.qml"
    );
    assert_eq!(page["imports"][0]["sha256"], target_import);
    assert_eq!(value["tombstones"][0]["reason"], "transferred");
    assert_eq!(value["tombstones"][0]["prior_package"], "wifi");
}

#[test]
fn transfer_refuses_a_page_the_target_does_not_ship() {
    let (_root, paths) = fixture("page-missing");
    install_with(
        &paths,
        "wifi",
        vec![page_descriptor("wifi", "wifi")],
        Vec::new(),
        vec![adapter_file(
            "scourge-packages/wifi/Page.qml",
            &"1".repeat(64),
        )],
    );
    install(&paths, "airplay", Vec::new());
    let first = publish_next(&paths);
    let error = Engine::for_test(&paths)
        .transfer("network", "wifi", "airplay", first)
        .unwrap_err();
    assert!(
        error_text(&error).contains("does not ship scourge-packages/airplay/Page.qml"),
        "{}",
        error_text(&error)
    );
    assert_eq!(
        document(&paths, "network")["descriptors"][0]["package"],
        "wifi"
    );
}

#[test]
fn transfer_refuses_a_second_page_on_the_target() {
    let (_root, paths) = fixture("page-second");
    install_with(
        &paths,
        "wifi",
        vec![page_descriptor("wifi", "wifi")],
        Vec::new(),
        vec![adapter_file(
            "scourge-packages/wifi/Page.qml",
            &"1".repeat(64),
        )],
    );
    install_with(
        &paths,
        "airplay",
        vec![page_descriptor("airplay", "airplay")],
        Vec::new(),
        vec![adapter_file(
            "scourge-packages/airplay/Page.qml",
            &"3".repeat(64),
        )],
    );
    let first = publish_next(&paths);
    let error = Engine::for_test(&paths)
        .transfer("network", "wifi", "airplay", first)
        .unwrap_err();
    assert!(
        error_text(&error).contains("already contributes a network page"),
        "{}",
        error_text(&error)
    );
}

#[test]
fn transfer_requires_the_target_to_declare_the_apply_service() {
    let (_root, paths) = fixture("service-grant");
    install(&paths, "a", vec![descriptor("a", "x", 10)]);
    install(&paths, "b", Vec::new());
    let first = publish_next(&paths);
    let error = Engine::for_test(&paths)
        .transfer("tweaks", "x", "b", first)
        .unwrap_err();
    assert!(
        error_text(&error).contains("names apply service tweaks-core, which b does not declare"),
        "{}",
        error_text(&error)
    );
    // The grant is the receipt's own service declaration.
    install_with(
        &paths,
        "b",
        Vec::new(),
        vec!["tweaks-core.service".into()],
        Vec::new(),
    );
    Engine::for_test(&paths)
        .transfer("tweaks", "x", "b", first)
        .unwrap();
    assert_eq!(
        registry::resolve(&paths, "tweaks", "x").unwrap().deny_code(),
        None
    );
}

#[test]
fn a_failed_transfer_keeps_pending_when_the_registry_cannot_be_republished() {
    // The pending rollback reloads the broker; never let that reach the host.
    let _seam = NoSystemd::set();
    let (_root, paths) = fixture("failed-transfer");
    install(&paths, "a", vec![descriptor("a", "x", 10)]);
    install_with(
        &paths,
        "b",
        Vec::new(),
        vec!["tweaks-core.service".into()],
        Vec::new(),
    );
    let first = publish_next(&paths);
    // Force the second host's registry write to fail: a directory is not a
    // file, so reading it is "not published yet" but an atomic replace over it
    // fails. uid-independent, so the test does not need to be non-root.
    let host_document = paths.registry_path("network");
    fs::remove_file(&host_document).ok();
    fs::create_dir(&host_document).unwrap();

    let error = Engine::for_test(&paths)
        .transfer("tweaks", "x", "b", first)
        .unwrap_err();
    assert!(
        error_text(&error).contains("rollback incomplete, do not claim success"),
        "{}",
        error_text(&error)
    );
    let pending: Vec<_> = fs::read_dir(paths.transactions())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().join("pending").exists())
        .collect();
    assert_eq!(pending.len(), 1, "the pending marker must survive");
    assert!(!pending[0].path().join("rolled-back").exists());
    assert!(!pending[0].path().join("complete").exists());

    // Recovery is refused the mutation until it verifies, then clears it.
    fs::remove_dir(&host_document).unwrap();
    let recovered = Engine::for_test(&paths).recover().unwrap();
    assert_eq!(recovered.len(), 1, "{recovered:?}");
    assert!(fs::read_dir(paths.transactions())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .all(|entry| !entry.path().join("pending").exists()));
    assert_eq!(
        Installed::load(&paths, "a").unwrap().unwrap().ui_contributions.len(),
        1,
        "the receipt rollback must be retried by recovery"
    );
    assert_eq!(
        Installed::load(&paths, "b").unwrap().unwrap().ui_contributions.len(),
        0,
        "the target must not keep the moved descriptor either"
    );
    assert_eq!(
        document(&paths, "tweaks")["descriptors"][0]["owner"]["package"],
        "a",
        "the committed generation must name the restored owner"
    );
}

#[test]
fn legacy_receipt_without_owner_fields_derives_the_owner_on_load() {
    let (_root, paths) = fixture("legacy");
    // A receipt as written before WS1a: no owner record anywhere, and the
    // descriptor's own `package` is all the ownership data there is.
    let legacy = json!({
        "id": "a",
        "version": "0.9.0",
        "display_name": "a",
        "manifest_sha256": "legacy-hash",
        "provenance": "manager",
        "protected": false,
        "removable": true,
        "requires_reboot": false,
        "installed_at": 0,
        "files": [],
        "operations": [],
        "services": [],
        "data": [],
        "micom": [],
        "lineage": "scourge.a",
        "class": "mod",
        "scope": "package",
        "provides": [],
        "conflicts": [],
        "replaces": [],
        "ui_tiles": [],
        "ui_contributions": [{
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
    fs::write(
        paths.installed_path("a").unwrap(),
        serde_json::to_vec_pretty(&legacy).unwrap(),
    )
    .unwrap();

    let loaded = Installed::load(&paths, "a").unwrap().unwrap();
    assert_eq!(loaded.ui_contributions.len(), 1);
    let revision = publish_next(&paths);
    let value = document(&paths, "tweaks");
    assert_eq!(value["descriptors"][0]["owner"]["package"], "a");
    assert_eq!(
        value["descriptors"][0]["owner"]["manifest_sha256"],
        "legacy-hash"
    );
    assert_eq!(value["descriptors"][0]["owner"]["generation"], revision);

    // A receipt with no manifest hash at all still derives a package and a
    // generation; the hash stays empty rather than being invented.
    let mut oldest = loaded.clone();
    oldest.manifest_sha256 = String::new();
    oldest.save(&paths).unwrap();
    let revision = publish_next(&paths);
    let value = document(&paths, "tweaks");
    assert_eq!(value["descriptors"][0]["owner"]["package"], "a");
    assert_eq!(value["descriptors"][0]["owner"]["manifest_sha256"], "");
    assert_eq!(value["descriptors"][0]["owner"]["generation"], revision);
}

#[test]
fn an_expired_tombstone_leaves_the_id_unknown_and_denied() {
    let (_root, paths) = fixture("expiry");
    install(&paths, "a", vec![descriptor("a", "x", 10)]);
    let first = publish_next(&paths);
    Installed::remove_file(&paths, "a").unwrap();
    let second = publish_next(&paths);

    assert!(matches!(
        registry::resolve(&paths, "tweaks", "x").unwrap(),
        Registration::Tombstoned(_)
    ));
    // Retained for one more generation...
    let third = publish_next(&paths);
    assert_eq!(third, second + 1);
    assert_eq!(
        registry::resolve(&paths, "tweaks", "x").unwrap().deny_code(),
        Some("revoked")
    );
    // ...and gone at the next one, so the id is unknown and a host denies it.
    let _fourth = publish_next(&paths);
    assert_eq!(
        registry::resolve(&paths, "tweaks", "x").unwrap(),
        Registration::Unknown
    );
    assert_eq!(
        registry::resolve(&paths, "tweaks", "x").unwrap().deny_code(),
        Some("unregistered")
    );
    assert_eq!(
        document(&paths, "tweaks")["tombstones"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    // The tombstone state file is still a valid committed generation.
    let state: serde_json::Value = serde_json::from_slice(
        &fs::read(paths.registry_tombstones_path()).unwrap(),
    )
    .unwrap();
    assert!(state["generation"].as_u64().unwrap() > first);
}
