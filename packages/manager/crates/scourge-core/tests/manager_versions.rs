// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! WS1a: the manager version tree, the one selector and its factory fallback.
//!
//! These are offline acceptance tests for the first lifecycle slice: a
//! generation installs only from a hash-pinned candidate, `current` is the one
//! selector and never leaves `state/versions/`, rollback returns to the
//! previous verified generation, and neither command rewrites a unit file.
//! Restarts, health polling, boot counters and signing are deliberately out of
//! scope and are not tested here.

use scourge_core::manager::{self, ManagerRecord, Selection, SIGNATURE_NONE};
use scourge_core::state::Paths;
use scourge_core::util;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    root: PathBuf,
    paths: Paths,
}

fn unique(prefix: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "scourge-manager-{prefix}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

/// A test root with a fixture boot id, an empty state tree and a factory
/// directory holding `scourged`, so a fallback has something to exec.
fn fixture(prefix: &str) -> Fixture {
    let root = unique(prefix);
    let bootfile = root.join("proc/sys/kernel/random/boot_id");
    fs::create_dir_all(bootfile.parent().unwrap()).unwrap();
    fs::write(&bootfile, "test-boot-ws1a\n").unwrap();
    let paths = Paths::for_test(&root);
    paths.ensure_dirs().unwrap();
    let factory = manager::factory_root(&paths);
    fs::create_dir_all(factory.join("bin")).unwrap();
    for role in manager::MANAGER_ROLES {
        write_exec(&factory.join("bin").join(role), role.as_bytes());
    }
    Fixture { root, paths }
}

fn write_exec(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn units() -> Vec<String> {
    manager::FIXED_UNITS
        .iter()
        .map(|unit| unit.to_string())
        .collect()
}

/// Build a candidate generation tree the way a build would ship it: pinned
/// binaries, the fixed units, and a `manager.json` that names both.
fn candidate(dir: &Path, version: &str, build: &str, salt: &str) -> ManagerRecord {
    fs::create_dir_all(dir.join("bin")).unwrap();
    fs::create_dir_all(dir.join("systemd")).unwrap();
    let mut bins = BTreeMap::new();
    for role in manager::MANAGER_ROLES {
        let bytes = format!("{role} {version}+{build} {salt}").into_bytes();
        write_exec(&dir.join("bin").join(role), &bytes);
        bins.insert(role.to_string(), util::sha256_bytes(&bytes));
    }
    for unit in units() {
        fs::write(
            dir.join("systemd").join(&unit),
            format!("[Unit]\nDescription={unit} {version}\n"),
        )
        .unwrap();
    }
    let record = ManagerRecord {
        schema: 1,
        version: version.to_string(),
        commit: "dd82aa5".to_string(),
        build_id: build.to_string(),
        bins,
        units: units(),
        signature: SIGNATURE_NONE.to_string(),
    };
    write_record(dir, &record);
    record
}

fn write_record(dir: &Path, record: &ManagerRecord) {
    fs::write(
        dir.join(manager::MANAGER_JSON),
        serde_json::to_vec_pretty(record).unwrap(),
    )
    .unwrap();
}

fn code(error: &anyhow::Error) -> &'static str {
    manager::refusal_of(error).map(|refusal| refusal.code).unwrap_or("<none>")
}

fn tree_digest(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                let key = path.strip_prefix(root).unwrap().display().to_string();
                out.insert(key, util::sha256_file(&path).unwrap());
            }
        }
    }
    out
}

#[test]
fn missing_selector_resolves_to_the_factory_tree() {
    let fixture = fixture("missing-current");
    assert_eq!(manager::read_current(&fixture.paths).unwrap(), None);
    let resolution = manager::resolve(&fixture.paths).unwrap();
    assert!(matches!(resolution.selection, Selection::Factory { .. }));
    assert!(resolution
        .fallback_reason
        .as_deref()
        .unwrap_or_default()
        .contains("no current selector"));
    let target = manager::exec_target(&resolution, "scourged").unwrap();
    assert_eq!(target, resolution.factory.join("bin/scourged"));
    assert_eq!(
        manager::status(&fixture.paths).selection,
        "factory",
        "an empty state tree reports the factory baseline"
    );
}

#[test]
fn corrupt_current_falls_back_to_the_factory_tree() {
    let fixture = fixture("corrupt-current");
    let candidate_dir = fixture.root.join("candidate-a");
    let record = candidate(&candidate_dir, "0.7.0", "build-a", "one");
    let outcome = manager::install(&fixture.paths, &candidate_dir).unwrap();
    assert_eq!(outcome.generation, record.generation_id());
    assert_eq!(manager::resolve(&fixture.paths).unwrap().selection.kind(), "generation");

    // Corrupt one installed byte: the generation no longer matches its pins.
    write_exec(
        &fixture
            .paths
            .manager_generation(&record.generation_id())
            .join("bin/scourged"),
        b"tampered",
    );
    let resolution = manager::resolve(&fixture.paths).unwrap();
    assert_eq!(resolution.selection.kind(), "factory");
    assert!(resolution
        .fallback_reason
        .as_deref()
        .unwrap_or_default()
        .contains("hash-mismatch"));
    let status = manager::status(&fixture.paths);
    assert_eq!(status.selection, "factory");
    assert!(!status.current.as_ref().unwrap().verified);
    assert!(!status.ok);
}

#[test]
fn install_publishes_a_hash_pinned_generation_and_switches_the_selector() {
    let fixture = fixture("install");
    let candidate_dir = fixture.root.join("candidate-a");
    let record = candidate(&candidate_dir, "0.7.0", "build-a", "one");
    let id = record.generation_id();
    let outcome = manager::install(&fixture.paths, &candidate_dir).unwrap();
    assert_eq!(outcome.generation, id);
    assert_eq!(outcome.previous, None);
    assert_eq!(outcome.bins, manager::MANAGER_ROLES.len());

    let installed = fixture.paths.manager_generation(&id);
    let verified = manager::require_generation(&fixture.paths, &id).unwrap();
    assert_eq!(verified, record);
    for (role, pinned) in &verified.bins {
        assert_eq!(&util::sha256_file(&installed.join("bin").join(role)).unwrap(), pinned);
    }
    assert_eq!(
        fs::read_link(fixture.paths.manager_current()).unwrap(),
        PathBuf::from(&id),
        "the selector names exactly one generation, as a bare component"
    );
    let resolution = manager::resolve(&fixture.paths).unwrap();
    assert_eq!(resolution.selection.kind(), "generation");
    assert_eq!(resolution.selection.generation_id(), Some(id.as_str()));
    assert_eq!(
        manager::exec_target(&resolution, "scourged").unwrap(),
        installed.join("bin/scourged")
    );
    assert_eq!(
        manager::status(&fixture.paths).history,
        vec![id.clone()],
        "the switch is recorded for rollback"
    );
    // The factory tree is not what got installed.
    assert_ne!(resolution.selection.dir(), resolution.factory.as_path());
}

#[test]
fn a_candidate_with_a_wrong_pin_is_refused() {
    let fixture = fixture("bad-hash");
    let candidate_dir = fixture.root.join("candidate-bad");
    let mut record = candidate(&candidate_dir, "0.7.0", "build-bad", "one");
    record
        .bins
        .insert("scourged".to_string(), "0".repeat(64));
    write_record(&candidate_dir, &record);
    let error = manager::install(&fixture.paths, &candidate_dir).unwrap_err();
    assert_eq!(code(&error), "hash-mismatch");
    assert_eq!(manager::refusal_of(&error).unwrap().exit, 18);
    assert_eq!(manager::read_current(&fixture.paths).unwrap(), None);
    assert!(manager::status(&fixture.paths).generations.is_empty());
    assert!(!fixture.paths.manager_generation(&record.generation_id()).exists());
}

#[test]
fn a_candidate_missing_a_pinned_binary_is_refused() {
    let fixture = fixture("missing-bin");
    let candidate_dir = fixture.root.join("candidate");
    candidate(&candidate_dir, "0.7.0", "build-m", "one");
    fs::remove_file(candidate_dir.join("bin/scourged")).unwrap();
    let error = manager::install(&fixture.paths, &candidate_dir).unwrap_err();
    assert_eq!(code(&error), "binary-missing");
    assert!(manager::status(&fixture.paths).generations.is_empty());
}

#[test]
fn a_candidate_that_changes_units_is_refused() {
    let fixture = fixture("units");
    let first = fixture.root.join("candidate-a");
    candidate(&first, "0.7.0", "build-a", "one");
    manager::install(&fixture.paths, &first).unwrap();

    let second = fixture.root.join("candidate-b");
    let mut record = candidate(&second, "0.7.0", "build-b", "two");
    record.units.retain(|unit| unit != "scourge-term.service");
    write_record(&second, &record);
    let error = manager::install(&fixture.paths, &second).unwrap_err();
    assert_eq!(code(&error), "units-changed");
    assert!(!fixture.paths.manager_generation(&record.generation_id()).exists());
    assert_eq!(
        fs::read_link(fixture.paths.manager_current()).unwrap(),
        PathBuf::from("0.7.0+build-a"),
        "a refused candidate never moves the selector"
    );
}

#[test]
fn a_candidate_naming_an_unreserved_unit_is_refused() {
    let fixture = fixture("unreserved-unit");
    let candidate_dir = fixture.root.join("candidate");
    let mut record = candidate(&candidate_dir, "0.7.0", "build-u", "one");
    record.units.push("scourged.service.d/override.conf".to_string());
    write_record(&candidate_dir, &record);
    let error = manager::install(&fixture.paths, &candidate_dir).unwrap_err();
    assert_eq!(code(&error), "unit-unreserved");
}

#[test]
fn signature_other_than_none_is_refused() {
    let fixture = fixture("signature");
    let candidate_dir = fixture.root.join("candidate");
    let mut record = candidate(&candidate_dir, "0.7.0", "build-s", "one");
    record.signature = "ed25519:test".to_string();
    write_record(&candidate_dir, &record);
    let error = manager::install(&fixture.paths, &candidate_dir).unwrap_err();
    assert_eq!(code(&error), "signature-unsupported");
}

#[test]
fn a_newer_schema_is_a_stop() {
    let fixture = fixture("schema");
    let candidate_dir = fixture.root.join("candidate");
    let mut record = candidate(&candidate_dir, "0.7.0", "build-n", "one");
    record.schema = manager::SCHEMA + 1;
    write_record(&candidate_dir, &record);
    let error = manager::install(&fixture.paths, &candidate_dir).unwrap_err();
    assert_eq!(code(&error), "schema-too-new");
}

#[test]
fn a_current_pointer_outside_the_versions_tree_is_refused() {
    let fixture = fixture("outside");
    let candidate_dir = fixture.root.join("candidate-a");
    candidate(&candidate_dir, "0.7.0", "build-a", "one");
    manager::install(&fixture.paths, &candidate_dir).unwrap();
    let link = fixture.paths.manager_current();
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink("/etc", &link).unwrap();

    let error = manager::read_current(&fixture.paths).unwrap_err();
    assert_eq!(code(&error), "current-outside-versions");

    let second = fixture.root.join("candidate-b");
    candidate(&second, "0.7.0", "build-b", "two");
    let error = manager::install(&fixture.paths, &second).unwrap_err();
    assert_eq!(
        code(&error),
        "current-outside-versions",
        "install refuses to install over an escaped selector"
    );

    // The launcher still has a safe tree to run: the factory.
    let resolution = manager::resolve(&fixture.paths).unwrap();
    assert_eq!(resolution.selection.kind(), "factory");
}

#[test]
fn a_current_that_is_not_a_symlink_is_refused() {
    let fixture = fixture("not-a-link");
    fs::write(fixture.paths.manager_current(), b"0.7.0+build-a\n").unwrap();
    let error = manager::read_current(&fixture.paths).unwrap_err();
    assert_eq!(code(&error), "current-not-symlink");
}

#[test]
fn rollback_returns_to_the_previous_verified_generation() {
    let fixture = fixture("rollback");
    let first = fixture.root.join("candidate-a");
    let second = fixture.root.join("candidate-b");
    candidate(&first, "0.7.0", "build-a", "one");
    candidate(&second, "0.7.0", "build-b", "two");
    manager::install(&fixture.paths, &first).unwrap();
    manager::install(&fixture.paths, &second).unwrap();
    assert_eq!(
        fs::read_link(fixture.paths.manager_current()).unwrap(),
        PathBuf::from("0.7.0+build-b")
    );

    let outcome = manager::rollback(&fixture.paths).unwrap();
    assert_eq!(outcome.from, "0.7.0+build-b");
    assert_eq!(outcome.to, "0.7.0+build-a");
    assert_eq!(
        fs::read_link(fixture.paths.manager_current()).unwrap(),
        PathBuf::from("0.7.0+build-a")
    );
    assert_eq!(
        manager::status(&fixture.paths).history,
        vec![
            "0.7.0+build-a".to_string(),
            "0.7.0+build-b".to_string(),
            "0.7.0+build-a".to_string()
        ]
    );

    // A second rollback returns to the generation it just left.
    let outcome = manager::rollback(&fixture.paths).unwrap();
    assert_eq!(outcome.to, "0.7.0+build-b");
    assert_eq!(
        fs::read_link(fixture.paths.manager_current()).unwrap(),
        PathBuf::from("0.7.0+build-b")
    );
}

#[test]
fn rollback_skips_a_generation_that_no_longer_verifies() {
    let fixture = fixture("rollback-skip");
    let first = fixture.root.join("candidate-a");
    let second = fixture.root.join("candidate-b");
    candidate(&first, "0.7.0", "build-a", "one");
    candidate(&second, "0.7.0", "build-b", "two");
    manager::install(&fixture.paths, &first).unwrap();
    manager::install(&fixture.paths, &second).unwrap();
    write_exec(
        &fixture.paths.manager_generation("0.7.0+build-a").join("bin/scourged"),
        b"damaged",
    );
    let error = manager::rollback(&fixture.paths).unwrap_err();
    assert_eq!(code(&error), "no-previous-generation");
    assert!(format!("{error:#}").contains("hash-mismatch"));
    assert_eq!(
        fs::read_link(fixture.paths.manager_current()).unwrap(),
        PathBuf::from("0.7.0+build-b"),
        "a failed rollback leaves the selector alone"
    );
}

#[test]
fn rollback_from_factory_is_refused() {
    let fixture = fixture("rollback-factory");
    let error = manager::rollback(&fixture.paths).unwrap_err();
    assert_eq!(code(&error), "already-factory");
}

#[test]
fn installing_and_rolling_back_never_touch_a_unit_or_the_factory_tree() {
    let fixture = fixture("no-unit-rewrite");
    let first = fixture.root.join("candidate-a");
    let second = fixture.root.join("candidate-b");
    let first_record = candidate(&first, "0.7.0", "build-a", "one");
    let second_record = candidate(&second, "0.7.0", "build-b", "two");
    let factory_before = tree_digest(&manager::factory_root(&fixture.paths));

    manager::install(&fixture.paths, &first).unwrap();
    manager::install(&fixture.paths, &second).unwrap();
    manager::rollback(&fixture.paths).unwrap();

    assert_eq!(
        tree_digest(&manager::factory_root(&fixture.paths)),
        factory_before,
        "the factory tree is written once by the image build"
    );
    for (record, source) in [(&first_record, &first), (&second_record, &second)] {
        let installed = fixture
            .paths
            .manager_generation(&record.generation_id())
            .join("systemd");
        assert_eq!(
            tree_digest(&installed),
            tree_digest(&source.join("systemd")),
            "a generation ships its units byte-for-byte"
        );
    }
    assert!(
        !fixture.root.join("etc").exists(),
        "no switch writes a unit under /etc/systemd/system"
    );
    assert_eq!(
        fs::read_dir(fixture.paths.manager_versions())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".stage-")
            })
            .count(),
        0,
        "no staging directory is left behind"
    );
}

#[test]
fn a_generation_is_never_selected_twice() {
    let fixture = fixture("repeat");
    let candidate_dir = fixture.root.join("candidate-a");
    let record = candidate(&candidate_dir, "0.7.0", "build-a", "one");
    manager::install(&fixture.paths, &candidate_dir).unwrap();
    let error = manager::install(&fixture.paths, &candidate_dir).unwrap_err();
    assert_eq!(code(&error), "generation-exists");
    assert_eq!(
        fs::read_link(fixture.paths.manager_current()).unwrap(),
        PathBuf::from(record.generation_id())
    );
}

fn factory_record(dir: &Path, pinned: &[&str], units: &[&str]) -> ManagerRecord {
    let mut bins = BTreeMap::new();
    for role in pinned {
        bins.insert(
            role.to_string(),
            util::sha256_file(&dir.join("bin").join(role)).unwrap(),
        );
    }
    let record = ManagerRecord {
        schema: 1,
        version: "0.7.0".to_string(),
        commit: "dd82aa5".to_string(),
        build_id: "factory".to_string(),
        bins,
        units: units.iter().map(|unit| unit.to_string()).collect(),
        signature: SIGNATURE_NONE.to_string(),
    };
    write_record(dir, &record);
    record
}

#[test]
fn a_candidate_that_does_not_pin_a_fixed_unit_role_is_refused() {
    let fixture = fixture("required-role");
    let candidate_dir = fixture.root.join("candidate-pkg-only");
    fs::create_dir_all(candidate_dir.join("bin")).unwrap();
    let bytes = b"#!/bin/sh\necho pkg\n";
    write_exec(&candidate_dir.join("bin/scourge-pkg"), bytes);
    let mut bins = BTreeMap::new();
    bins.insert("scourge-pkg".to_string(), util::sha256_bytes(bytes));
    let record = ManagerRecord {
        schema: 1,
        version: "0.7.0".to_string(),
        commit: "dd82aa5".to_string(),
        build_id: "pkg-only".to_string(),
        bins,
        units: units(),
        signature: SIGNATURE_NONE.to_string(),
    };
    write_record(&candidate_dir, &record);
    let error = manager::install(&fixture.paths, &candidate_dir).unwrap_err();
    assert_eq!(code(&error), "role-not-pinned");
    assert_eq!(manager::refusal_of(&error).unwrap().exit, 18);
    assert!(format!("{error:#}").contains("scourged"));
    assert_eq!(manager::read_current(&fixture.paths).unwrap(), None);
    assert!(manager::status(&fixture.paths).generations.is_empty());
}

#[test]
fn a_generation_with_an_unpinned_binary_is_refused() {
    let fixture = fixture("extra-bin");
    let candidate_dir = fixture.root.join("candidate");
    candidate(&candidate_dir, "0.7.0", "build-x", "one");
    write_exec(&candidate_dir.join("bin/scourge-extra"), b"#!/bin/sh\n");
    let error = manager::install(&fixture.paths, &candidate_dir).unwrap_err();
    assert_eq!(code(&error), "binary-not-pinned");
}

#[test]
fn a_realistic_factory_tree_verifies_and_resolves() {
    let fixture = fixture("factory-layout");
    let dir = manager::factory_root(&fixture.paths);
    // The tooling a release stages beside the manager, plus a candidate tree.
    fs::create_dir_all(dir.join("scripts")).unwrap();
    fs::write(dir.join("scripts/netpolicy_probe.sh"), b"#!/bin/sh\n").unwrap();
    fs::create_dir_all(dir.join("netpolicy")).unwrap();
    fs::write(dir.join("netpolicy/netpolicy.conf.example"), b"[Service]\n").unwrap();
    fs::write(dir.join("update_gates.json"), b"{\"schema\":1}\n").unwrap();
    fs::write(dir.join("manifest.sha256"), b"deadbeef  bin/scourged\n").unwrap();
    fs::create_dir_all(dir.join("generation/bin")).unwrap();
    write_exec(&dir.join("bin/scourge-launch"), b"#!/bin/sh\necho launcher\n");
    factory_record(
        &dir,
        &["scourged", "scourge-pkg", "scourge-term", "scourge-launch"],
        &["scourged.service", "scourge-term.service"],
    );

    let status = manager::status(&fixture.paths);
    assert_eq!(status.selection, "factory");
    assert!(
        status.factory.pinned,
        "the factory record must verify: {:?}",
        status.factory.error
    );
    let resolution = manager::resolve(&fixture.paths).unwrap();
    assert_eq!(resolution.selection.kind(), "factory");
    for role in manager::REQUIRED_ROLES {
        let target = manager::exec_target(&resolution, role)
            .unwrap_or_else(|error| panic!("{role} must resolve: {error:#}"));
        assert_eq!(target, dir.join("bin").join(role));
    }
    // The record pins a subset: the other roles the factory carries are not a
    // reason to refuse an image-baked tree, and a role the record omits still
    // resolves to its own binary.
    assert_eq!(
        manager::exec_target(&resolution, "scourge-logd").unwrap(),
        dir.join("bin/scourge-logd")
    );
}

#[test]
fn a_factory_record_that_disagrees_with_the_tree_is_a_stop() {
    let fixture = fixture("factory-corrupt");
    let dir = manager::factory_root(&fixture.paths);
    write_exec(&dir.join("bin/scourge-launch"), b"launcher");
    factory_record(&dir, &["scourged", "scourge-term"], &["scourged.service"]);
    write_exec(&dir.join("bin/scourged"), b"replaced-after-the-build");
    let error = manager::resolve(&fixture.paths).unwrap_err();
    assert_eq!(code(&error), "hash-mismatch");
    assert_eq!(manager::refusal_of(&error).unwrap().exit, 18);
}
